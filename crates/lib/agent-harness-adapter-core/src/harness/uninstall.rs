//! `uninstall`: the removal of a tool's integration from a set of harnesses
//! (`KIT-22`), with the run, the states, and the plan of install.

use std::collections::BTreeMap;

use crate::{
    Result,
    harness::{
        Action, InstallResult, PartResult, Scope, State, Tool,
        file::render_files,
        install::{Covered, Examined, Force, Run, existing_text, run, unusable_warning},
        installed,
        merge::render_unmerge,
        part::Kind,
        record::{Record, render_record},
        write::{Plan, apply_plan},
    },
    integration::Item,
};

// sokf:begin uninstall-options
/// The options of [`uninstall`], built with [`UninstallOptions::new`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UninstallOptions {
    /// The harness ids, such as `claude`, or `all` for the installed
    /// harnesses.
    pub harnesses: Vec<String>,
    /// The scope (`--scope`).
    pub scope: Scope,
    /// Whether to also remove the parts that the user edited (`--force`).
    pub force: bool,
    /// Whether to keep a part for another installed harness only when that
    /// harness's own part is there, and not when the part only covers that
    /// harness. `follow` sets it, because its next install writes the
    /// covered harness's part where the harness reads it.
    pub(crate) own_only: bool,
}
// sokf:end uninstall-options

impl UninstallOptions {
    /// The options to uninstall `harnesses` at `scope`, without `--force`.
    pub fn new<I: IntoIterator<Item = S>, S: Into<String>>(harnesses: I, scope: Scope) -> Self {
        UninstallOptions {
            harnesses: harnesses.into_iter().map(Into::into).collect(),
            scope,
            force: false,
            own_only: false,
        }
    }

    /// Sets whether to also remove the parts that the user edited
    /// (`--force`).
    #[must_use]
    pub fn force(mut self, force: bool) -> Self {
        self.force = force;
        self
    }
}

/// The installed harnesses that aren't named, that read `e`'s item at `e`'s
/// location, and that either have their own part for the item there or are
/// covered by `e`'s part. Each harness is paired with whether its own part
/// is there, in which case it owns the part kept.
// sokf-implements: KIT-22_AC-4
fn users(
    run: &Run,
    shared: &BTreeMap<(usize, String), Covered>,
    e: &Examined<'_>,
) -> Vec<(String, bool)> {
    let Ok(item) = e.part.name().parse::<Item>() else {
        return Vec::new();
    };
    run.members
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.named)
        .filter(|(_, m)| {
            m.reads
                .get(&item)
                .is_some_and(|r| r.always.iter().chain(&r.maybe).any(|l| *l == e.path))
        })
        .filter_map(|(i, m)| {
            let own = m
                .profile
                .part(e.part.name())
                .is_some_and(|p| p.location() == e.path);
            let covered = shared
                .get(&(i, e.part.name().to_string()))
                .is_some_and(|c| c.by.is_some() && c.location == e.path);
            (own || covered).then(|| (m.harness.id().to_string(), own))
        })
        .collect()
}

/// Plans the removal of one part. Returns `false` when the part can't be
/// removed: an external part that its tool can't remove.
// sokf-implements: KIT-22_AC-1
// sokf-implements: KIT-22_AC-2
fn plan_removal(run: &Run, plan: &mut Plan, e: &Examined<'_>) -> Result<bool> {
    let fs_path = run.cx.path(&e.path);
    match &e.part.kind {
        Kind::Files { .. } => {
            for (rel, _) in render_files(e.part) {
                let file = fs_path.join(rel);
                if file.exists() || plan.pending(&file).is_some() {
                    plan.delete(file);
                }
            }
        }
        Kind::Region { .. } => {
            let Some(text) = existing_text(plan, &fs_path)? else {
                return Ok(true);
            };
            match run.markers.remove(&text) {
                Some(out) if out.trim().is_empty() => plan.delete(fs_path),
                Some(out) => plan.set(fs_path, out),
                None => {}
            }
        }
        Kind::Merge { ops, .. } => {
            let Some(text) = existing_text(plan, &fs_path)? else {
                return Ok(true);
            };
            match render_unmerge(&e.path, &text, ops)? {
                Some(out) if out.is_empty() => plan.delete(fs_path),
                Some(out) => plan.set(fs_path, out),
                None => {}
            }
        }
        Kind::External(ext) => {
            if !ext.removable() {
                return Ok(false);
            }
            plan.removals.push(ext.clone());
        }
    }
    Ok(true)
}

/// Copies the value recorded in `from` for each part of `kept`, whole, to
/// each harness of `record` that has its own part at the kept part's
/// location and whose table has no value for the part, so that a later
/// install finds the part stale, not edited.
// sokf-implements: KIT-22_AC-4
fn copy_kept(from: &Record, kept: &[(String, String, Vec<String>)], record: &mut Record) {
    for (owner, part, users) in kept {
        let Some(hash) = from.harnesses.get(owner).and_then(|t| t.get(part)) else {
            continue;
        };
        for u in users {
            if let Some(table) = record.harnesses.get_mut(u) {
                table.entry(part.clone()).or_insert_with(|| hash.clone());
            }
        }
    }
}

/// Removes the tool's integration from each named harness. A current or
/// stale part is removed, and an edited part only with `force`, unless an
/// installed harness that isn't named reads it. A declined, shared, or
/// absent part stays. The named harnesses' tables are removed from the
/// record, and the declined store stays as found. A companion file stays
/// when a harness still needs it to load what the uninstall leaves for
/// other tools. Every refusal comes before any write.
// sokf-implements: KIT-22_AC-3
// sokf-implements: KIT-22_AC-6
// sokf-implements: KIT-22_AC-7
// sokf-implements: KIT-22_AC-8
// sokf-implements: KIT-22_AC-9
pub fn uninstall<T: Tool + ?Sized>(tool: &T, opts: &UninstallOptions) -> Result<InstallResult> {
    let named = if opts.harnesses.iter().any(|n| n == "all") {
        installed(tool, opts.scope)?
    } else {
        opts.harnesses.clone()
    };
    let mut run = run(tool, &named, opts.scope, &Force::None)?;
    let shared = run.share()?;
    let examined = run.examine(&shared)?;
    let mut plan = Plan {
        prune_root: Some(run.cx.root.clone()),
        ..Plan::default()
    };
    let mut parts = Vec::new();
    let mut warnings = Vec::new();
    // Kept parts: (the named harness, the part, the harnesses that own it).
    let mut kept: Vec<(String, String, Vec<String>)> = Vec::new();
    for e in &examined {
        let m = &run.members[e.member];
        if !m.named {
            continue;
        }
        let wanted = match e.state {
            State::Current | State::Stale => true,
            State::Edited => opts.force,
            _ => false,
        };
        if !wanted {
            warnings.extend(unusable_warning(&run, e, true));
        }
        let users = if wanted {
            users(&run, &shared, e)
                .into_iter()
                .filter(|(_, own)| *own || !opts.own_only)
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let mut action = None;
        let mut by = e.by.clone();
        if wanted && !users.is_empty() {
            action = Some(Action::Kept);
            let names: Vec<&str> = users.iter().map(|(u, _)| u.as_str()).collect();
            by = Some(names.join(", "));
            kept.push((
                m.harness.id().to_string(),
                e.part.name().to_string(),
                users
                    .iter()
                    .filter(|(_, owns)| *owns)
                    .map(|(u, _)| u.clone())
                    .collect(),
            ));
        } else if wanted {
            if plan_removal(&run, &mut plan, e)? {
                action = Some(Action::Removed);
            } else {
                warnings.push(format!(
                    "{}: {} ({}) is left: the tool cannot remove it",
                    m.harness.id(),
                    e.path,
                    e.part.name()
                ));
            }
        }
        parts.push((
            e.member,
            PartResult {
                part: e.part.name().to_string(),
                state: e.state,
                action,
                path: e.path.clone(),
                by,
                in_place: e.in_place,
            },
        ));
    }
    let mut record = run.record.clone();
    copy_kept(&run.record, &kept, &mut record);
    for m in run.members.iter().filter(|m| m.named) {
        record.harnesses.remove(m.harness.id());
    }
    if record.harnesses.is_empty() {
        if run.record_path.is_file() {
            plan.record = Some((run.record_path.clone(), None));
        }
    } else if record != run.record {
        let text = render_record(&record, &tool.record_header());
        plan.record = Some((run.record_path.clone(), Some(text)));
    }
    super::companion::keep_companions(&mut run, &mut plan);
    // The declined store is the user's: uninstall leaves it as found.
    apply_plan(&plan)?;
    // The warnings of install's run, such as about content loaded twice,
    // don't apply to an uninstall, so the result keeps only the uninstall's
    // warnings.
    run.warnings = warnings;
    Ok(run.result(&parts))
}
