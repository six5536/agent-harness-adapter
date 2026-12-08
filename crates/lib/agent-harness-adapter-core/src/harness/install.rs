//! `<tool> harness install` over a set of harnesses, generic over a
//! [`Tool`], and the run that it shares with `status`, `edits`, and
//! `keep_instructions`.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    Error, Result,
    fs::{read_text, shown},
    harness::{
        Context, Harness, Markers, Part, Profile, Reads, Scope, State, Tool,
        file::render_files,
        meaning::Unusable,
        merge::render_merge,
        part::Kind,
        record::{Record, Recorded, read_record, render_record},
        result::{Action, HarnessResult, InstallResult, MissingSource, PartResult},
        shared::{Candidate, Role, choose},
        state::{Observed, expected, hash, observe, state},
        write::{Plan, apply_plan},
    },
    integration::{Hook, Integration, Item},
};

// sokf:begin install-options
/// The parts written by `install` whatever their state (`--force`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Force {
    /// No part: an edited part is left as found.
    #[default]
    None,
    /// Every part that isn't declined (`--force all`).
    All,
    /// The parts listed (`--force <part>`).
    Parts(Vec<String>),
}

impl Force {
    /// Whether the part `name` is forced.
    pub fn covers(&self, name: &str) -> bool {
        match self {
            Force::None => false,
            Force::All => true,
            Force::Parts(parts) => parts.iter().any(|p| p == name),
        }
    }
}

/// The options of [`install`], built with [`InstallOptions::new`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct InstallOptions {
    /// The harness ids, such as `claude`.
    pub harnesses: Vec<String>,
    /// The scope (`--scope`).
    pub scope: Scope,
    /// The parts written whatever their state (`--force`).
    pub force: Force,
}

impl InstallOptions {
    /// The options to install `harnesses` at `scope`, with the declined
    /// parts from the store and no forced part.
    pub fn new<I: IntoIterator<Item = S>, S: Into<String>>(harnesses: I, scope: Scope) -> Self {
        InstallOptions {
            harnesses: harnesses.into_iter().map(Into::into).collect(),
            scope,
            force: Force::None,
        }
    }

    /// `--force` with no part: when `force` is `true`, every part that isn't
    /// declined, else none.
    #[must_use]
    pub fn force(mut self, force: bool) -> Self {
        self.force = if force { Force::All } else { Force::None };
        self
    }

    /// `--force <part>`: forces `parts`. An `all` among them forces every
    /// part that isn't declined, and an empty list forces none.
    #[must_use]
    pub fn force_parts<I: IntoIterator<Item = S>, S: Into<String>>(mut self, parts: I) -> Self {
        let parts: Vec<String> = parts.into_iter().map(Into::into).collect();
        self.force = if parts.iter().any(|p| p == "all") {
            Force::All
        } else if parts.is_empty() {
            Force::None
        } else {
            Force::Parts(parts)
        };
        self
    }
}
// sokf:end install-options

/// One harness of the set: its profile, where it loads each item, and what
/// it declined.
pub(super) struct Member {
    pub(super) harness: Arc<dyn Harness>,
    pub(super) named: bool,
    pub(super) profile: Profile,
    pub(super) reads: BTreeMap<Item, Reads>,
    pub(super) unsupported: Vec<Item>,
    pub(super) declined: Vec<String>,
    /// The hook events of the integration that the harness doesn't run.
    pub(super) missed: Vec<crate::hook::Event>,
    /// The notes about the companion files created by an install or found
    /// absent by `status`.
    pub(super) created: Vec<String>,
    /// The absent companion files found by `status`, which an install would
    /// create.
    pub(super) pending: Vec<String>,
}

/// A part's role, its state, and what the files under the root contained,
/// computed before any write.
pub(super) struct Examined<'a> {
    pub(super) member: usize,
    pub(super) part: &'a Part,
    pub(super) path: String,
    pub(super) state: State,
    pub(super) existed: bool,
    pub(super) by: Option<String>,
    pub(super) in_place: bool,
    /// Why the record couldn't vouch for an edited part.
    pub(super) unusable: Option<Unusable>,
}

/// Where the content of a shared part is: at `location`, written by the
/// harness `by`, or, when `by` is `None`, in the item's source, which the
/// harness loads in place.
#[derive(Debug, Clone)]
pub(super) struct Covered {
    pub(super) location: String,
    pub(super) by: Option<String>,
}

/// Everything that `install`, `status`, `edits`, and `keep_instructions`
/// read.
pub(super) struct Run {
    pub(super) cx: Context,
    pub(super) markers: Markers,
    pub(super) record_path: PathBuf,
    pub(super) record: Record,
    pub(super) members: Vec<Member>,
    pub(super) warnings: Vec<String>,
    /// The location of the source of each item read from a source under
    /// the root.
    pub(super) sources: BTreeMap<Item, String>,
    pub(super) missing: Vec<MissingSource>,
    /// The instructions handed over by the tool itself, not read from a
    /// source.
    pub(super) handed: Option<String>,
}

/// The profile rendered by `harness` for `integration`, followed by the raw
/// parts, and the integration's items that have no part in the profile.
/// Returns an internal error for a rendered part not named after an item,
/// for an item rendered twice, and for a raw part with another part's name.
// sokf-implements: KIT-17_AC-3
// sokf-implements: KIT-17_AC-4
fn profile(
    harness: &dyn Harness,
    integration: &Integration,
    cx: &Context,
) -> Result<(Profile, Vec<Item>)> {
    let mut parts = harness.render(integration, cx)?;
    let mut rendered = Vec::new();
    for p in &parts {
        let item = p.name().parse::<Item>().map_err(|()| {
            Error::Internal(format!(
                "harness `{}` rendered a part named `{}`, not an item",
                harness.id(),
                p.name()
            ))
        })?;
        if rendered.contains(&item) {
            return Err(Error::Internal(format!(
                "harness `{}` rendered `{item}` twice",
                harness.id()
            )));
        }
        rendered.push(item);
    }
    // A raw part can have an item's name when the harness renders nothing
    // for that item, such as a tool's own way to install its MCP server in
    // that harness.
    for raw in integration.parts_for(harness.id()) {
        if parts.iter().any(|p| p.name() == raw.name()) {
            return Err(Error::Internal(format!(
                "the part `{}` of `{}` clashes with another part's name",
                raw.name(),
                harness.id()
            )));
        }
        if let Ok(item) = raw.name().parse::<Item>() {
            rendered.push(item);
        }
        parts.push(raw.clone());
    }
    let unsupported = integration
        .items()
        .into_iter()
        .filter(|i| !rendered.contains(i))
        .collect();
    Ok((Profile::new(parts), unsupported))
}

/// Resolves the set of harnesses, renders each profile, and reads the
/// declined parts. Refuses a named harness that is unknown or has no files
/// at `scope`, and a forced part that no named harness has or that a named
/// harness declined.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the set, whose steps share the run's state"
)]
// sokf-implements: KIT-1_AC-1
// sokf-implements: KIT-1_AC-2
// sokf-implements: KIT-19_AC-1
// sokf-implements: KIT-8_AC-1
// sokf-implements: KIT-6_AC-1
pub(super) fn run<T: Tool + ?Sized>(
    tool: &T,
    named: &[String],
    scope: Scope,
    force: &Force,
) -> Result<Run> {
    let supported = tool.harnesses();
    for id in named {
        let h = supported
            .iter()
            .find(|h| h.id() == id)
            .ok_or_else(|| Error::UnknownHarness {
                harness: id.clone(),
            })?;
        if !h.scopes().contains(&scope) {
            return Err(Error::UnsupportedScope {
                harness: id.clone(),
                scope,
            });
        }
    }
    let root = tool.root(scope)?;
    let record_path = tool.record_path(scope)?;
    let record = read_record(&record_path, &shown(&root, &record_path))?;
    let user_root = match scope {
        Scope::User => Some(root.clone()),
        _ => tool.root(Scope::User).ok(),
    };
    let cx = Context::new(tool.name(), scope, root, user_root);
    let declared = tool.integration(scope);
    let integration = declared.resolve(&cx);
    let sources: BTreeMap<Item, String> = Item::ALL
        .into_iter()
        .filter_map(|i| Some((i, cx.relative(&declared.source(i)?.path)?)))
        .collect();
    let missing = declared
        .missing()
        .iter()
        .map(|m| MissingSource {
            item: m.item,
            path: cx
                .relative(&m.path)
                .unwrap_or_else(|| m.path.display().to_string()),
        })
        .collect();
    let store = tool.declined_store(scope)?;
    let set: Vec<(&Arc<dyn Harness>, bool)> = supported
        .iter()
        .filter(|h| h.scopes().contains(&scope))
        .map(|h| (h, named.iter().any(|n| n == h.id())))
        .filter(|(h, is_named)| *is_named || record.harnesses.contains_key(h.id()))
        .collect();
    // A first render gives the location of each part that a harness doesn't
    // decline. Each harness then renders again with the other harnesses'
    // locations, so that a choice made from the files present sees a file
    // that the same run writes. A harness sees only the locations of the
    // first render, and so never sees a location that another harness chose
    // from them.
    // sokf-implements: KIT-19_AC-9
    let mut first: Vec<Vec<String>> = Vec::with_capacity(set.len());
    for (h, _) in &set {
        // A store that can't be read causes a refusal here, before any write.
        let declined = store.declined(h.id())?;
        first.push(
            profile(h.as_ref(), &integration, &cx)?
                .0
                .parts()
                .iter()
                .filter(|p| !declined.iter().any(|d| d == p.name()))
                .map(Part::location)
                .collect(),
        );
    }
    let mut members = Vec::new();
    for (i, (h, is_named)) in set.into_iter().enumerate() {
        let mut cx = cx.clone();
        cx.rendered = first
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .flat_map(|(_, l)| l.iter().cloned())
            .collect();
        let (profile, unsupported) = profile(h.as_ref(), &integration, &cx)?;
        let mut missed: Vec<crate::hook::Event> = Vec::new();
        if profile.part(Item::Hooks.as_str()).is_some() {
            for e in integration.hooks().iter().map(Hook::event) {
                if !h.hook_events().contains(&e) && !missed.contains(&e) {
                    missed.push(e);
                }
            }
        }
        let declined: Vec<String> = store
            .declined(h.id())?
            .into_iter()
            .filter(|p| profile.part(p).is_some())
            .collect();
        let mut reads = BTreeMap::new();
        for p in profile.parts() {
            if let Ok(item) = p.name().parse::<Item>() {
                reads.insert(item, h.reads(item, &cx)?);
            }
        }
        members.push(Member {
            harness: Arc::clone(h),
            named: is_named,
            profile,
            reads,
            unsupported,
            declined,
            missed,
            created: Vec::new(),
            pending: Vec::new(),
        });
    }
    if let Force::Parts(parts) = force {
        for part in parts {
            if !members
                .iter()
                .any(|m| m.named && m.profile.part(part).is_some())
            {
                return Err(Error::UnknownPart {
                    harness: named.join(", "),
                    part: part.clone(),
                });
            }
            if let Some(m) = members
                .iter()
                .find(|m| m.named && m.declined.contains(part))
            {
                return Err(Error::DeclinedPart {
                    harness: m.harness.id().to_string(),
                    part: part.clone(),
                    store: store.location(),
                });
            }
        }
    }
    Ok(Run {
        markers: Markers::new(tool.name()).order(declared.block_order_value()),
        cx,
        record_path,
        record,
        members,
        warnings: integration.warnings().to_vec(),
        sources,
        missing,
        handed: declared
            .source(Item::Instructions)
            .is_none()
            .then(|| declared.instructions_block().map(str::to_string))
            .flatten(),
    })
}

impl Run {
    /// The recorded value of the `part` of `member`. If the record has none,
    /// and the part is named after an item, the recorded value of another
    /// harness whose part for that item has the same location.
    fn recorded(&self, member: usize, part: &Part) -> Option<&Recorded> {
        let own = |m: &Member| {
            self.record
                .harnesses
                .get(m.harness.id())
                .and_then(|t| t.get(part.name()))
        };
        own(&self.members[member]).or_else(|| {
            part.name().parse::<Item>().ok()?;
            self.members.iter().find_map(|m| {
                let p = m.profile.part(part.name())?;
                (p.location() == part.location()).then(|| own(m)).flatten()
            })
        })
    }

    /// The shared parts, by member and item: each part covered by another
    /// harness's part or by the item's source, as the rules for shared
    /// locations choose (`KIT-19`).
    // sokf-implements: KIT-19_AC-6
    pub(super) fn share(&mut self) -> Result<BTreeMap<(usize, String), Covered>> {
        let mut shared = BTreeMap::new();
        for item in Item::ALL {
            let mut idx = Vec::new();
            let mut cands = Vec::new();
            for (i, m) in self.members.iter().enumerate() {
                let Some(part) = m.profile.part(item.as_str()) else {
                    continue;
                };
                if m.declined.iter().any(|d| d == item.as_str()) {
                    continue;
                }
                idx.push(i);
                cands.push(Candidate {
                    harness: m.harness.id(),
                    named: m.named,
                    part,
                    reads: &m.reads[&item],
                });
            }
            let choice = choose(
                item.as_str(),
                &cands,
                self.sources.get(&item).map(String::as_str),
            )?;
            self.warnings.extend(choice.warnings);
            for (k, role) in choice.roles.into_iter().enumerate() {
                if let Role::InPlace { location } = role {
                    shared.insert(
                        (idx[k], item.as_str().to_string()),
                        Covered { location, by: None },
                    );
                } else if let Role::Shared { location, by } = role {
                    let m = &self.members[idx[k]];
                    let own = cands[k].part.location();
                    let has_hash = self
                        .record
                        .harnesses
                        .get(m.harness.id())
                        .is_some_and(|t| t.contains_key(item.as_str()));
                    if has_hash && own != location {
                        self.warnings.push(format!(
                            "{}: the {item} now come from {location} ({by}); the earlier copy in {own} is left in place",
                            m.harness.id()
                        ));
                    }
                    shared.insert(
                        (idx[k], item.as_str().to_string()),
                        Covered {
                            location,
                            by: Some(by),
                        },
                    );
                }
            }
        }
        Ok(shared)
    }

    /// Examines every part of every member and gives it a state: skipped
    /// for a declined part, shared for a part covered by another harness's
    /// part or by a source, and otherwise the state found from its files.
    // sokf-implements: KIT-8_AC-2
    pub(super) fn examine(
        &self,
        shared: &BTreeMap<(usize, String), Covered>,
    ) -> Result<Vec<Examined<'_>>> {
        let mut out = Vec::new();
        for (i, m) in self.members.iter().enumerate() {
            for part in m.profile.parts() {
                let path = part.location();
                // The library never reads a declined part, so that a broken
                // file into which the part would merge doesn't block the
                // other parts.
                if m.declined.iter().any(|d| d == part.name()) {
                    out.push(Examined {
                        member: i,
                        part,
                        path,
                        state: State::Skipped,
                        existed: false,
                        by: None,
                        in_place: false,
                        unusable: None,
                    });
                    continue;
                }
                if let Some(c) = shared.get(&(i, part.name().to_string())) {
                    out.push(Examined {
                        member: i,
                        part,
                        path: c.location.clone(),
                        state: State::Shared,
                        existed: false,
                        by: c.by.clone(),
                        in_place: c.by.is_none(),
                        unusable: None,
                    });
                    continue;
                }
                // A copy of a source differs from its recorded hash after the
                // source changes, and so is stale.
                // sokf-implements: KIT-23_AC-4
                let observed = observe(&self.cx.root, part, &path, &self.markers)?;
                let (st, unusable) =
                    state(&observed, &expected(part), self.recorded(i, part), false);
                let present = matches!(observed, Observed::Present(_));
                // A file part existed when any of its files existed, because
                // its directory can contain the files of other parts. A
                // region or a merge existed when its file existed.
                let existed = present
                    || match &part.kind {
                        Kind::Files { files, .. } => files
                            .iter()
                            .any(|(rel, _)| self.cx.path(&path).join(rel).exists()),
                        Kind::Region { .. } | Kind::Merge { .. } => self.cx.path(&path).exists(),
                        Kind::External(_) => false,
                    };
                out.push(Examined {
                    member: i,
                    part,
                    path,
                    state: st,
                    existed,
                    by: None,
                    in_place: false,
                    unusable,
                });
            }
        }
        Ok(out)
    }

    /// The result of the named members, from their parts' results.
    pub(super) fn result(&self, parts: &[(usize, PartResult)]) -> InstallResult {
        let harnesses = self
            .members
            .iter()
            .enumerate()
            .filter(|(_, m)| m.named)
            .map(|(i, m)| {
                let parts: Vec<PartResult> = parts
                    .iter()
                    .filter(|(j, _)| *j == i)
                    .map(|(_, p)| p.clone())
                    .collect();
                HarnessResult {
                    harness: m.harness.id().to_string(),
                    notes: missed_note(m)
                        .into_iter()
                        .chain(m.created.iter().cloned())
                        .chain(m.harness.notes(&self.cx, &parts))
                        .collect(),
                    parts,
                    unsupported: m.unsupported.clone(),
                    pending: m.pending.clone(),
                }
            })
            .collect();
        InstallResult {
            scope: self.cx.scope,
            root: self.cx.root.clone(),
            harnesses,
            warnings: self.warnings.clone(),
            missing: self.missing.clone(),
        }
    }
}

/// The note about the hooks whose event the harness doesn't run.
// sokf-implements: KIT-20_AC-2
fn missed_note(m: &Member) -> Option<String> {
    if m.missed.is_empty() {
        return None;
    }
    let events: Vec<&str> = m.missed.iter().map(|e| e.as_str()).collect();
    Some(format!(
        "{} runs no {} hooks: they are left out of its files",
        m.harness.id(),
        events.join(", ")
    ))
}

/// The text of `path`: the text already planned for it, or `None` for a
/// planned deletion, else the text on disk.
pub(super) fn existing_text(plan: &Plan, path: &Path) -> Result<Option<String>> {
    if let Some(planned) = plan.pending(path) {
        return Ok(planned.map(str::to_string));
    }
    read_text(path)
}

/// Plans the write of one part, from the text pending in the plan or else
/// the text on disk.
// sokf-implements: KIT-7_AC-1
fn plan_part(cx: &Context, markers: &Markers, plan: &mut Plan, e: &Examined<'_>) -> Result<()> {
    let fs_path = cx.path(&e.path);
    match &e.part.kind {
        Kind::Files { .. } => {
            for (rel, text) in render_files(e.part) {
                plan.set(fs_path.join(rel), text);
            }
        }
        Kind::Region { block, .. } => {
            let existing = existing_text(plan, &fs_path)?;
            if let Some(text) = markers.render(existing.as_deref(), block) {
                plan.set(fs_path, text);
            }
        }
        Kind::Merge { ops, .. } => {
            let existing = existing_text(plan, &fs_path)?;
            if let Some(text) = render_merge(&e.path, existing.as_deref(), ops)? {
                plan.set(fs_path, text);
            }
        }
        Kind::External(ext) => plan.externals.push(ext.clone()),
    }
    Ok(())
}

/// Whether `e` is a region found current, the kind of part that
/// `KIT-26_AC-4` puts in place. An edited region stays where it is.
// sokf-implements: KIT-26_AC-5
pub(super) fn is_current_region(e: &Examined<'_>) -> bool {
    e.state == State::Current && matches!(e.part.kind, Kind::Region { .. })
}

/// For a current region ([`is_current_region`]) in the file's `text`, which
/// install puts in place (`KIT-26_AC-4`): the file's new text, and whether
/// the blocks move, or else only the opening marker changes. Both install
/// and status call this function.
// sokf-implements: KIT-26_AC-4
pub(super) fn placing(markers: &Markers, text: Option<&str>) -> Option<(String, bool)> {
    let text = text?;
    let placed = markers.place(text)?;
    Some((placed, markers.out_of_order(text)))
}

/// Makes the files under the root match the profile of each named harness.
/// It skips a declined part, leaves a shared part to its writer, creates an
/// absent part, and rewrites a stale part. It leaves an edited part unless
/// the options force it, and leaves a current part, except that it moves a
/// current region that is out of place or under the other form of its
/// opening marker. Every refusal comes before any write.
// sokf-implements: KIT-4_AC-1
// sokf-implements: KIT-4_AC-2
// sokf-implements: KIT-4_AC-5
pub fn install<T: Tool + ?Sized>(tool: &T, opts: &InstallOptions) -> Result<InstallResult> {
    let mut run = run(tool, &opts.harnesses, opts.scope, &opts.force)?;
    if let Some(text) = &run.handed {
        Markers::check_text(text, super::TextKind::Instructions)?;
    }
    let shared = run.share()?;
    let examined = run.examine(&shared)?;
    let mut plan = Plan::default();
    let mut record = run.record.clone();
    // The record lists every named harness as installed, even one with
    // nothing to write yet, such as one whose sources are all missing, so
    // that later runs know the harness.
    for m in run.members.iter().filter(|m| m.named) {
        record
            .harnesses
            .entry(m.harness.id().to_string())
            .or_default();
    }
    let mut parts = Vec::new();
    let mut warnings = Vec::new();
    for e in &examined {
        let m = &run.members[e.member];
        if !m.named {
            continue;
        }
        let written = match e.state {
            State::Absent | State::Stale => true,
            State::Edited => opts.force.covers(e.part.name()),
            _ => false,
        };
        if !written {
            warnings.extend(unusable_warning(&run, e, false));
        }
        // A current region in the wrong place, or under the other form of
        // its opening marker, moves with its lines as found.
        // sokf-implements: KIT-26_AC-4
        let mut placed = false;
        if !written && is_current_region(e) {
            let fs_path = run.cx.path(&e.path);
            let existing = existing_text(&plan, &fs_path)?;
            if let Some((text, _)) = placing(&run.markers, existing.as_deref()) {
                plan.set(fs_path, text);
                placed = true;
            }
        }
        let action = if placed {
            Some(Action::Updated)
        } else if !written {
            None
        } else if !e.existed {
            Some(Action::Created)
        } else if matches!(e.part.kind, Kind::Files { .. }) {
            Some(Action::Rewrote)
        } else {
            Some(Action::Updated)
        };
        if written {
            plan_part(&run.cx, &run.markers, &mut plan, e)?;
        }
        let table = record
            .harnesses
            .entry(m.harness.id().to_string())
            .or_default();
        match e.state {
            // A declined part keeps its hash, so that it is stale, not edited,
            // when the user stops declining it. A shared part keeps any hash
            // that it has, and an edited part left by install keeps its own.
            State::Skipped | State::Shared => {}
            State::Edited if !written => {}
            _ => {
                table.insert(e.part.name().to_string(), hash(&expected(e.part)));
            }
        }
        parts.push((
            e.member,
            PartResult {
                part: e.part.name().to_string(),
                state: e.state,
                action,
                path: e.path.clone(),
                by: e.by.clone(),
                in_place: e.in_place,
            },
        ));
    }
    super::companion::plan_companions(&mut run, &mut plan);
    if record != run.record || !run.record_path.is_file() {
        plan.record = Some((
            run.record_path.clone(),
            Some(render_record(&record, &tool.record_header())),
        ));
    }
    apply_plan(&plan)?;
    run.warnings.extend(warnings);
    Ok(run.result(&parts))
}

/// The warning for an edited part for which the record couldn't vouch
/// (`KIT-3_AC-10`).
pub(super) fn unusable_warning(run: &Run, e: &Examined<'_>, uninstall: bool) -> Option<String> {
    let why = e.unusable.as_ref()?;
    let harness = run.members[e.member].harness.id();
    Some(why.warning(harness, e.part.name(), &e.path, uninstall))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_build() {
        let o = InstallOptions::new(["claude", "codex"], Scope::User).force(true);
        assert_eq!(o.harnesses, ["claude", "codex"]);
        assert_eq!(o.scope, Scope::User);
        assert_eq!(o.force, Force::All);
        assert_eq!(o.clone().force(false).force, Force::None);
        let p = o.clone().force_parts(["skills", "hooks"]);
        assert_eq!(p.force, Force::Parts(vec!["skills".into(), "hooks".into()]));
        assert!(p.force.covers("hooks") && !p.force.covers("mcp"));
        assert_eq!(o.clone().force_parts(["skills", "all"]).force, Force::All);
        assert_eq!(o.force_parts(Vec::<String>::new()).force, Force::None);
        assert_eq!(
            InstallOptions::new(["c"], Scope::Project).force,
            Force::None
        );
    }
}
