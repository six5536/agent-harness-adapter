//! `<tool> harness install` over a set of harnesses, generic over a
//! [`Tool`], and the run that it shares with `uninstall`, `status`, `edits`,
//! and `keep_instructions`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    Error, Result,
    fs::shown,
    harness::{
        Bounds, Context, Folders, Force, Harness, InstallOptions, Markers, Part, Profile, Reads,
        Scope, State, Tool,
        companion::{Earlier, keep_companions, note_lost_blocks, plan_companions},
        elsewhere::{Elsewhere, elsewhere},
        examine::edited_warnings,
        folder::{installed_in, reads},
        found::FilesByPlace,
        in_source::without_source_files,
        leftover::{For, Leftover, leftovers, record_shared, removed_note},
        missed::{self, Missed},
        one_place::Writers,
        part::Kind,
        planning::{
            existing_text, is_current_region, placing, plan_part, plan_permissions, remove_needed,
        },
        record::{Record, read_record, render_record},
        record_of,
        result::{Action, HarnessResult, InstallResult, MissingSource, PartResult},
        root_of,
        write::{Plan, apply_plan},
    },
    integration::{Integration, Item, Skill},
};

/// One harness of the set: its profile, where it loads each item, and what
/// it declined.
pub(super) struct Member {
    pub(super) harness: Arc<dyn Harness>,
    /// The harness's folders moved by a variable.
    pub(super) folders: Folders,
    /// The name of the harness's table in the record.
    pub(super) table: String,
    pub(super) named: bool,
    pub(super) profile: Profile,
    pub(super) reads: BTreeMap<Item, Reads>,
    /// The locations of the other harnesses' parts, as the harness sees them
    /// ([`Context::rendered`]).
    pub(super) rendered: BTreeSet<String>,
    pub(super) unsupported: Vec<Item>,
    pub(super) declined: Vec<String>,
    /// Every part that the user declined for the harness, whether or not the
    /// harness renders it.
    pub(super) refused: Vec<String>,
    /// The integration's hooks and denied commands left out by the harness.
    pub(super) missed: Missed,
    /// When the profile has no hooks part, the one that it would have if the
    /// harness left out no background hook ([`missed::whole_hooks`]).
    pub(super) whole_hooks: Option<Part>,
    /// The notes about the companion files created by an install or found
    /// absent by `status`.
    pub(super) created: Vec<String>,
    /// The notes of the harness's [`Remarks`](super::Remarks).
    pub(super) remarks: Vec<String>,
    /// The absent companion files found by `status`, which an install would
    /// create.
    pub(super) pending: Vec<String>,
}

/// Where the content of a shared part is: at `location`, written by the
/// harness `by`, or, when `by` is `None`, in the item's source, which the
/// harness loads in place.
#[derive(Debug, Clone)]
pub(super) struct Covered {
    pub(super) location: String,
    pub(super) by: Option<String>,
}

/// Everything that `install`, `uninstall`, `status`, `edits`, and
/// `keep_instructions` read.
pub(super) struct Run {
    /// The context with no moved folders, because the locations of the run's
    /// parts are those in use, which must not move again.
    pub(super) cx: Context,
    pub(super) markers: Markers,
    /// The limit of a setup from a project's config.
    pub(super) bounds: Option<Bounds>,
    pub(super) record_path: PathBuf,
    /// The record used by the run, as corrected by [`Run::drop_old_places`].
    pub(super) record: Record,
    /// The record as read from its file, without the corrections.
    pub(super) stored: Record,
    /// The files that `record` lists, and those that `members` declare.
    pub(super) files: FilesByPlace,
    pub(super) members: Vec<Member>,
    /// The installs listed by the record in folders not in use.
    pub(super) elsewhere: Vec<Elsewhere>,
    /// The folders given by variables or by the names of the record's tables,
    /// also those of a harness that the options leave out.
    pub(super) given: Vec<PathBuf>,
    /// The files that [`Run::earlier`] gives for each table of a folder in
    /// use, also for a harness that the options leave out.
    earlier: BTreeMap<String, Vec<String>>,
    pub(super) warnings: Vec<String>,
    /// The location of the source of each item read from a source: relative to
    /// the root, or, for a source outside the root, its whole path, as for a
    /// location in a moved folder.
    pub(super) sources: BTreeMap<Item, String>,
    /// The path of each source, under the root or not.
    pub(super) source_paths: Vec<PathBuf>,
    pub(super) missing: Vec<MissingSource>,
    pub(super) integration: Integration,
    /// The instructions handed over by the tool itself, not read from a
    /// source.
    pub(super) handed: Option<String>,
    /// The instructions as a harness gets them in a block that isn't a
    /// reference.
    pub(super) instructions: Option<String>,
}

/// The profile rendered by `harness` for `integration`, followed by the raw
/// parts, with each part in the folder in use, and the integration's items
/// that have no part in the profile. The items don't include hooks when the
/// harness takes hooks, but every hook of the integration is a background hook
/// that the harness leaves out.
/// Returns an internal error for a rendered part not named after an item,
/// for an item rendered twice, and for a raw part with another part's name.
// sokf-implements: KIT-17_AC-3
// sokf-implements: KIT-17_AC-4
// sokf-implements: KIT-29_AC-1
pub(super) fn profile(
    harness: &dyn Harness,
    integration: &Integration,
    cx: &Context,
) -> Result<(Profile, Vec<Item>)> {
    let declared = missed::rendered(harness, integration);
    let mut parts = harness.render(&declared, cx)?;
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
    // A harness renders only texts, so the integration says which files of the
    // skills are executable.
    for part in parts
        .iter_mut()
        .filter(|p| p.name() == Item::Skills.as_str())
    {
        let skills = integration.skills().iter();
        let files = skills.flat_map(Skill::executable_files).collect();
        *part = part.clone().with_executable(files);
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
    let mut other_links = Vec::new();
    for part in &mut parts {
        let moved = part.clone().relocated(|l| cx.location(l));
        let (kept, places) = without_source_files(moved, integration, cx);
        other_links.extend(places.into_iter().map(|p| (kept.name().to_string(), p)));
        *part = kept;
    }
    let mut unsupported = integration.items();
    unsupported.retain(|i| !rendered.contains(i));
    // The harness takes hooks, but leaves out every hook of the integration,
    // because each is a background hook. A note says so ([`Missed`]).
    if unsupported.contains(&Item::Hooks)
        && declared.hooks().is_empty()
        && missed::takes_hooks(harness, cx)
    {
        unsupported.retain(|i| *i != Item::Hooks);
    }
    let profile = Profile::new(parts).with_other_links(other_links);
    Ok((profile, unsupported))
}

/// Resolves the set of harnesses, renders each profile, and reads the
/// declined parts. Refuses a named harness that is unknown or has no files
/// at the scope, and, at the user scope, a variable whose value can't give a
/// harness's folder, such as a relative path. Also refuses a forced part that
/// none of the harnesses to which `opts` applies the force has in its profile
/// or in the record, or that one of them declined.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the set, whose steps share the run's state"
)]
// sokf-implements: KIT-1_AC-1
// sokf-implements: KIT-1_AC-2
// sokf-implements: KIT-19_AC-1
// sokf-implements: KIT-8_AC-1
// sokf-implements: KIT-6_AC-1
pub(super) fn run<T: Tool + ?Sized>(tool: &T, opts: &InstallOptions) -> Result<Run> {
    let (named, scope) = (&opts.harnesses, opts.scope);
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
    let root = root_of(tool, scope)?;
    let record_path = record_of(tool, scope)?;
    let record = read_record(&record_path, &shown(&root, &record_path))?;
    let user_root = match scope {
        Scope::User => Some(root.clone()),
        _ => root_of(tool, Scope::User).ok(),
    };
    let cx = Context::new(tool.name(), scope, root, user_root);
    let declared = tool.integration(scope);
    let integration = declared.resolve(&cx);
    let sources: BTreeMap<Item, String> = Item::ALL
        .into_iter()
        .filter_map(|i| Some((i, shown(&cx.root, &declared.source(i)?.path))))
        .collect();
    let source_paths = Item::ALL
        .into_iter()
        .filter_map(|i| Some(declared.source(i)?.path.clone()))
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
    let mut set: Vec<(&Arc<dyn Harness>, bool, Folders, String)> = Vec::new();
    for h in supported.iter().filter(|h| h.scopes().contains(&scope)) {
        let (root, home, tables) = (&cx.root, cx.user_root.as_deref(), record.harnesses.keys());
        if named.iter().any(|n| n == h.id()) {
            let folders = Folders::of(h.as_ref(), scope, home)?;
            let table = folders.table(scope, root, h.id(), tables).name;
            set.push((h, true, folders, table));
        } else if let Some((folders, table)) = installed_in(h.as_ref(), scope, root, home, tables)?
        {
            set.push((h, false, folders, table));
        }
    }
    let in_use: Vec<String> = set.iter().map(|(.., table)| table.clone()).collect();
    let earlier = set
        .iter()
        .map(|(h, _, folders, table)| {
            let cx = cx.with_folders(folders.clone());
            let files = h.earlier_locations(Item::Instructions, scope);
            let files = files.iter().map(|l| cx.location(l)).collect();
            (table.clone(), files)
        })
        .collect();
    let mut given: Vec<PathBuf> = set
        .iter()
        .flat_map(|(_, _, folders, _)| folders.given().map(PathBuf::from))
        .collect();
    set.retain(|(h, ..)| !opts.without.iter().any(|id| id == h.id()));
    let elsewhere = elsewhere(tool, &cx, store.as_ref(), &integration, &record, &in_use)?;
    given.extend(elsewhere.iter().flat_map(|e| e.given.iter().cloned()));
    // A first render gives the location of each part that a harness doesn't
    // decline. Each harness then renders again with the other harnesses'
    // locations, so that a choice made from the files present sees a file
    // that the same run writes. A harness sees only the locations of the
    // first render, and so never sees a location that another harness chose
    // from them.
    // sokf-implements: KIT-19_AC-9
    let mut first: Vec<Vec<String>> = Vec::with_capacity(set.len());
    for (h, _, folders, _) in &set {
        let cx = cx.with_folders(folders.clone());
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
    // sokf-implements: KIT-20_AC-5
    let private = opts.bounds.as_ref().is_some_and(|b| {
        integration
            .hook_files()
            .any(|f| b.admit_copy(f, None).is_err())
    });
    let mut members = Vec::new();
    for (i, (h, is_named, folders, table)) in set.into_iter().enumerate() {
        let mut cx = cx.with_folders(folders.clone());
        cx.rendered = first
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .flat_map(|(_, l)| l.iter().cloned())
            .collect();
        let (profile, unsupported) = profile(h.as_ref(), &integration, &cx)?;
        let missed = Missed::of(h.as_ref(), &integration, &unsupported, private);
        let whole_hooks = match profile.part(Item::Hooks.as_str()) {
            Some(_) => None,
            None => missed::whole_hooks(h.as_ref(), &integration, &cx),
        };
        let refused = store.declined(h.id())?;
        let declined: Vec<String> = refused
            .iter()
            .filter(|p| profile.part(p).is_some())
            .cloned()
            .collect();
        let mut loads = BTreeMap::new();
        for p in profile.parts() {
            if let Ok(item) = p.name().parse::<Item>() {
                loads.insert(item, reads(h.as_ref(), item, &cx)?);
            }
        }
        members.push(Member {
            harness: Arc::clone(h),
            folders,
            table,
            named: is_named,
            profile,
            reads: loads,
            rendered: cx.rendered,
            unsupported,
            declined,
            refused,
            missed,
            whole_hooks,
            created: Vec::new(),
            remarks: Vec::new(),
            pending: Vec::new(),
        });
    }
    if let Force::Parts(parts) = &opts.force {
        for part in parts {
            // The tool no longer declares a part that only the record has.
            let has = |m: &Member| {
                m.named
                    && opts.forces(m.harness.id(), part)
                    && (m.profile.part(part).is_some() || record.value(&m.table, part).is_some())
            };
            if !members.iter().any(has) {
                return Err(Error::UnknownPart {
                    harness: opts.forced_for.as_ref().unwrap_or(named).join(", "),
                    part: part.clone(),
                });
            }
            if let Some(m) = members.iter().find(|m| has(m) && m.refused.contains(part)) {
                return Err(Error::DeclinedPart {
                    harness: m.harness.id().to_string(),
                    part: part.clone(),
                    store: store.location(),
                });
            }
        }
    }
    let mut run = Run {
        markers: Markers::new(tool.name()).order(declared.block_order_value()),
        cx,
        bounds: opts.bounds.clone(),
        record_path,
        stored: Record::default(),
        files: FilesByPlace::default(),
        record,
        members,
        elsewhere,
        given,
        earlier,
        warnings: integration.warnings().to_vec(),
        sources,
        source_paths,
        missing,
        instructions: integration.instructions_block().map(str::to_string),
        handed: declared
            .source(Item::Instructions)
            .is_none()
            .then(|| declared.instructions_block().map(str::to_string))
            .flatten(),
        integration,
    };
    run.drop_old_places();
    Ok(run)
}

impl Run {
    /// The context of `member`'s harness, with its moved folders.
    pub(super) fn context(&self, member: &Member) -> Context {
        self.cx.with_folders(member.folders.clone())
    }

    /// The files in which the harness of `table` could have its block of
    /// instructions ([`Harness::earlier_locations`]).
    pub(super) fn earlier(&self, table: &str) -> &[String] {
        let elsewhere = || self.elsewhere.iter().find(|e| e.table == table);
        self.earlier
            .get(table)
            .or_else(|| Some(&elsewhere()?.earlier))
            .map_or(&[], Vec::as_slice)
    }

    /// An empty plan, which can also remove the directories that its
    /// deletions leave empty.
    pub(super) fn plan(&self) -> Plan {
        Plan {
            prune_roots: std::iter::once(self.cx.root.as_path())
                .chain(self.members.iter().flat_map(|m| m.folders.given()))
                .map(Path::to_path_buf)
                .collect(),
            bounds: self.bounds.clone(),
            source_files: self.source_files(),
            ..Plan::default()
        }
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
                    notes: m
                        .missed
                        .notes(m.harness.id())
                        .into_iter()
                        .chain(m.created.iter().cloned())
                        .chain(m.harness.notes(&self.context(m), &parts))
                        .chain(m.remarks.iter().cloned())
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
            list: None,
            not_listed: Vec::new(),
            not_installed: Vec::new(),
            left_changed: false,
        }
    }
}

/// Makes the files under the root match the profile of each named harness.
/// It skips a declined part, leaves a shared part to its writer, creates an
/// absent part, and rewrites a stale part. It leaves an edited part unless
/// the options force it, and leaves the MCP servers in their source even then.
/// It leaves a current part, except that it moves a current region that is out
/// of place or under the other form of its opening marker. It also removes
/// content that the tool wrote earlier and no longer writes, but leaves such
/// content when someone changed it, unless the options force its part. An
/// earlier block that has the only text of the source of the instructions stays
/// even then, because it might be the user's only copy. Every refusal comes
/// before any write, except one in [`Error::Unfinished`].
// sokf-implements: KIT-4_AC-1
// sokf-implements: KIT-4_AC-2
// sokf-implements: KIT-4_AC-5
pub fn install<T: Tool + ?Sized>(tool: &T, opts: &InstallOptions) -> Result<InstallResult> {
    let first = plan_install(tool, opts)?;
    let mut earlier = Earlier::default();
    earlier.add(&first.plan);
    apply_plan(&first.plan, &opts.permissions)?;
    let (mut result, mut removes) = (first.result, first.removes);
    let mut created = first.created;
    // A harness can choose a part's file from what the files contain, or load
    // a shared part through an import in one of them, so a removal can change
    // where a part belongs, which harness writes it, or which companion file
    // is needed. Each further plan does what a second install would do, so
    // that a second install changes nothing.
    // sokf-implements: KIT-6_AC-3
    // sokf-implements: KIT-7_AC-1
    // sokf-implements: KIT-30_AC-16
    let settling = InstallOptions {
        force: Force::None,
        ..opts.clone()
    };
    for _ in 0..MOST_SETTLING_PLANS {
        if !removes {
            break;
        }
        let next = plan_install(tool, &settling).map_err(Error::unfinished)?;
        if next.plan.is_empty() {
            break;
        }
        earlier.add(&next.plan);
        apply_plan(&next.plan, &opts.permissions).map_err(Error::unfinished)?;
        settle(&mut result, next.result, &created);
        removes = next.removes;
        created.extend(next.created);
    }
    // Every plan is applied, so the files on the disk have the texts after the
    // run, which an empty plan leaves as they are.
    let done = Plan::default();
    note_lost_blocks(&mut result, &first.run, &earlier, &done, &[]);
    Ok(result)
}

/// The most plans that an install applies after its first one, when the first
/// removes leftovers. One is normally enough. The limit is there only to end
/// an install for a harness that chooses another file after every plan.
const MOST_SETTLING_PLANS: usize = 3;

/// Adds `later`, the result of a further plan of the same install, to
/// `result`. Each part of `result` with an action in `later` is replaced by
/// the part of `later`, but keeps the state found before the install. Each
/// note and each warning that `result` doesn't have yet is added, except the
/// notes in `created`, which [`Planned`] describes.
fn settle(result: &mut InstallResult, later: InstallResult, created: &[String]) {
    for (all, more) in result.harnesses.iter_mut().zip(later.harnesses) {
        for part in more.parts.into_iter().filter(|p| p.action.is_some()) {
            if let Some(old) = all.parts.iter_mut().find(|p| p.part == part.part) {
                *old = PartResult {
                    state: old.state,
                    ..part
                };
            }
        }
        for note in more.notes {
            if !all.notes.contains(&note) && !created.contains(&note) {
                all.notes.push(note);
            }
        }
    }
    for warning in later.warnings {
        if !result.warnings.contains(&warning) {
            result.warnings.push(warning);
        }
    }
}

/// One plan of an install, and what the install needs to know about the plan.
pub(super) struct Planned {
    run: Run,
    plan: Plan,
    /// The result to return after the plan is written.
    pub(super) result: InstallResult,
    /// Whether the plan removes a leftover.
    removes: bool,
    /// For each part that the plan writes where nothing of the part was, the
    /// note that a further plan of the same install would give for the part's
    /// removal from there. The result leaves out such a note, because the
    /// part wasn't there before the install.
    created: Vec<String>,
}

/// The plan of the install that `opts` gives.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the parts, whose steps share the plan and the record"
)]
pub(super) fn plan_install<T: Tool + ?Sized>(tool: &T, opts: &InstallOptions) -> Result<Planned> {
    let mut run = run(tool, opts)?;
    run.check_handed()?;
    let shared = run.share()?;
    let examined = run.examine(&shared)?;
    // The parts forced for a harness, by member and name: its own, and, of
    // those that it writes for other harnesses, each part of a harness that
    // the options force.
    // sokf-implements: AHA-8_AC-11
    let own = |i: usize, part: &str| opts.forces(run.members[i].harness.id(), part);
    let forced = |i: usize, part: &str| {
        let writer = run.members[i].harness.id();
        own(i, part)
            || shared.iter().any(|((user, name), covered)| {
                name == part && covered.by.as_deref() == Some(writer) && own(*user, part)
            })
    };
    let left = leftovers(&run, &shared, &examined, For::Install, |i, part, here| {
        own(i, part) || (here && forced(i, part))
    });
    // Every MCP server in the object from which the library reads the servers
    // is the user's, so the install doesn't force a part there.
    // sokf-implements: KIT-4_AC-14
    let forced: Vec<bool> = examined
        .iter()
        .map(|e| forced(e.member, e.part.name()) && !run.is_in_servers_source(e.part))
        .collect();
    let writers = Writers::of(&run, &shared);
    let mut plan = run.plan();
    let unlinked = left.plan(&run, &mut plan)?;
    remove_needed(&run, &mut plan, &left, &examined.iter().collect::<Vec<_>>())?;
    let mut record = run.record.clone();
    // The record lists every named harness as installed, even one with
    // nothing to write yet, such as one whose sources are all missing, so
    // that later runs know the harness.
    let mut warnings = Vec::new();
    for m in run.members.iter().filter(|m| m.named) {
        record.harnesses.entry(m.table.clone()).or_default();
        warnings.extend(m.folders.both(&run.cx.root, m.harness.id(), &run.record));
    }
    let mut parts = Vec::new();
    let mut notes = Vec::new();
    let mut created = Vec::new();
    let mut copies = Vec::new();
    // The harnesses with a forced part come last, so that no harness without
    // one replaces the forced content when the paths of two parts lead to one
    // file. The parts of one harness keep their order, which decides the order
    // of the entries in a file.
    // sokf-implements: KIT-4_AC-5
    let forces =
        |member: usize| (0..examined.len()).any(|k| forced[k] && examined[k].member == member);
    let mut order: Vec<usize> = (0..examined.len()).collect();
    order.sort_by_key(|&k| forces(examined[k].member));
    for k in order {
        let (e, forced) = (&examined[k], forced[k]);
        let m = &run.members[e.member];
        if !m.named {
            continue;
        }
        let name = e.part.name();
        let written = match e.state {
            State::Absent => !e.part.has_no_files(),
            State::Stale => true,
            State::Edited => forced,
            // The place can have another harness's version, even one that this
            // run planned for an earlier harness.
            // sokf-implements: KIT-4_AC-5
            State::Current if forced => {
                let read = |path: &Path| existing_text(&plan, path).ok().flatten();
                !writers.versions(&run, e.member, name, &read).is_empty()
            }
            _ => false,
        };
        if !written {
            warnings.extend(edited_warnings(&run, e));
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
        let made_executable = !written && plan_permissions(&run, &mut plan, e);
        let action = if placed {
            Some(Action::Updated)
        } else if made_executable {
            Some(Action::Rewrote)
        } else if !written {
            None
        } else if !e.existed {
            Some(Action::Created)
        } else if matches!(e.part.kind, Kind::Files { .. }) {
            Some(Action::Rewrote)
        } else {
            Some(Action::Updated)
        };
        if written && e.state == State::Absent {
            created.push(removed_note(&e.path, name));
        }
        if written {
            plan_part(&run, &mut plan, e, forced)?;
        }
        match e.state {
            // A declined part keeps its value, so that it is stale, not
            // edited, when the user stops declining it.
            State::Skipped => {}
            // The loop with `record_shared` below then records the value of
            // the harness that writes the part.
            State::Shared => left.record(&run, &mut record, e.member, name, None),
            State::Edited if !written => left.record_edited(&run, &mut record, e),
            _ => {
                let after = existing_text(&plan, &run.cx.path(&e.path));
                let copy = e.written_copy(after.ok().flatten().as_deref());
                if written {
                    copies.push((name, copy.clone()));
                }
                left.record(&run, &mut record, e.member, name, Some(copy));
            }
        }
        let (part, more) = left.report(e, action, For::Install, true);
        parts.push((k, part));
        notes.extend(more.into_iter().map(|n| (k, n)));
    }
    // The result lists the parts and the notes in the order of `examined`, not
    // in the order of the writes.
    parts.sort_by_key(|(k, _)| *k);
    notes.sort_by_key(|(k, _)| *k);
    let of = |k: usize| examined[k].member;
    let mut parts: Vec<_> = parts.into_iter().map(|(k, p)| (of(k), p)).collect();
    let mut notes: Vec<_> = notes.into_iter().map(|(k, n)| (of(k), n)).collect();
    for (i, m) in run.members.iter().enumerate().filter(|(_, m)| m.named) {
        let (dropped, more) = left.report_dropped(i, For::Install, true);
        parts.extend(dropped.into_iter().map(|p| (i, p)));
        notes.extend(more.into_iter().map(|n| (i, n)));
        let undeclared: Vec<&String> =
            run.record
                .harnesses
                .get(&m.table)
                .map_or_else(Vec::new, |parts| {
                    parts
                        .keys()
                        .filter(|p| m.profile.part(p).is_none())
                        .collect()
                });
        for name in undeclared {
            if !m.refused.contains(name) {
                left.record(&run, &mut record, i, name, None);
            }
        }
    }
    left.forget(&run, &mut record);
    left.hand_over(&run, &shared, For::Install, &plan, &mut record);
    // This loop comes last, because it copies from the table of the harness
    // that writes the shared part, and that table is complete only now.
    for e in examined.iter().filter(|e| e.state == State::Shared) {
        record_shared(&run, &examined, &left, e, &mut record);
    }
    warnings.extend(left.warnings(&run, For::Install));
    warnings.extend(run.unlinked_warnings(&plan, &unlinked));
    warnings.extend(run.outside(&examined));
    let read = |path: &Path| existing_text(&plan, path).ok().flatten();
    warnings.extend(writers.warnings(&run, &read));
    writers.record(&run, &read, &mut record);
    for (name, copy) in &copies {
        run.end_marks(&mut record, name, copy);
    }
    let removes = left.list.iter().any(Leftover::removes);
    for (i, note) in notes {
        run.members[i].created.push(note);
    }
    plan_companions(&mut run, &mut plan);
    if removes {
        keep_companions(&mut run, &mut plan, For::Install, &[]);
    }
    left.forget_old_files(&run, &mut record);
    run.forget_own_sources(&plan, &mut record);
    run.mark_files(&plan, &mut record);
    debug_assert!(run.has_no_new_bare_value(&record), "{record:?}");
    if record != run.stored || !run.record_path.is_file() {
        plan.record = Some((
            run.record_path.clone(),
            Some(render_record(&record, &tool.record_header())),
        ));
    }
    run.check(&plan)?;
    run.warnings.extend(warnings);
    run.add_remarks(&plan, &parts, opts.quiet);
    Ok(Planned {
        result: run.result(&parts),
        run,
        plan,
        removes,
        created,
    })
}
