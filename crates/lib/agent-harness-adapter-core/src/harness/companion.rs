//! The companion files of an install: the files needed by a harness in
//! addition to its parts. An install creates each one that is absent, and
//! never records or removes one. `status` lists each absent one as pending.
//! An uninstall, or an install that removes a leftover, keeps a companion
//! file when a harness still needs it to load what the run leaves for other
//! tools.
//!
//! The module also gives the notes about what a harness no longer loads after a
//! run.

use std::{collections::BTreeMap, path::PathBuf};

use crate::{
    harness::{
        Companion, Context, Harness, InstallResult, Part, Scope, find,
        install::{Member, Run},
        leftover::For,
        write::{Plan, own, resolved},
    },
    integration::Item,
    manifest::OwnSetup,
};

/// The companion files that `m`'s harness gives for the parts of its
/// profile that aren't declined, in the folders in use.
fn wanted(m: &Member, cx: &Context) -> Vec<Companion> {
    let kept: Vec<Part> = m
        .profile
        .parts()
        .iter()
        .filter(|p| !m.declined.iter().any(|d| d == p.name()))
        .cloned()
        .collect();
    let cx = cx.with_folders(m.folders.clone());
    let mut files = m.harness.companions(&cx, &kept);
    for c in &mut files {
        c.path = cx.location(&c.path);
    }
    files
}

/// Plans the companion files of each named harness of `run`, and adds the
/// note of each to the harness's notes. Skips a companion file whose path
/// exists after the run's other writes.
// sokf-implements: HAR-1_AC-9
pub(super) fn plan_companions(run: &mut Run, plan: &mut Plan) {
    for m in run.members.iter_mut().filter(|m| m.named) {
        for c in wanted(m, &run.cx) {
            let path = run.cx.path(&c.path);
            // The plan can delete the file, when it contained nothing but a
            // leftover.
            let there = match plan.pending(&path) {
                Some(planned) => planned.is_some(),
                None => std::fs::symlink_metadata(&path).is_ok(),
            };
            if there {
                continue;
            }
            plan.set(path, c.text);
            m.created.push(c.note);
        }
    }
}

/// Marks as pending each absent companion file of each named harness of
/// `run`, and adds a note about it to the harness's notes. `status` then
/// reports the harnesses as not in sync until an install creates the file.
// sokf-implements: KIT-5_AC-4
pub(super) fn pending_companions(run: &mut Run) {
    // The loop skips a companion file at a part's location, as
    // `plan_companions` skips one with a planned write.
    let parts: Vec<String> = run
        .members
        .iter()
        .filter(|m| m.named)
        .flat_map(|m| m.profile.parts().iter().map(Part::location))
        .collect();
    for m in run.members.iter_mut().filter(|m| m.named) {
        for c in wanted(m, &run.cx) {
            if !parts.contains(&c.path) && std::fs::symlink_metadata(run.cx.path(&c.path)).is_err()
            {
                m.created
                    .push(format!("missing {}: an install creates it", c.path));
                m.pending.push(c.path);
            }
        }
    }
}

/// The text of the file `rel` of `cx` on the disk, or `None` when the file is
/// absent or can't be read.
fn found_in(cx: &Context, rel: &str) -> Option<String> {
    crate::fs::read_text(&cx.path(rel)).ok().flatten()
}

/// The text that `plan` leaves in the file `rel` of `cx`, or `None` when the
/// file is then absent or can't be read.
fn left_in(cx: &Context, plan: &Plan, rel: &str) -> Option<String> {
    match plan.pending(&cx.path(rel)) {
        Some(planned) => planned.map(str::to_string),
        None => found_in(cx, rel),
    }
}

/// Plans each companion file that a named harness of `run` still needs after
/// an uninstall, or after an install that removes a leftover, and adds the
/// file's note to the harness's notes. The harness chooses the files from
/// the text of each file before the run and as `plan` leaves it, and from
/// whether the run still gives the harness the tool's instructions, which only
/// an install does. `whose` says whether the run is an install or an uninstall.
/// A harness of `leaving` needs none, because the project no longer uses it.
// sokf-implements: HAR-1_AC-10
// sokf-implements: HAR-14_AC-10
// sokf-implements: AHA-8_AC-20
pub(super) fn keep_companions(run: &mut Run, plan: &mut Plan, whose: For, leaving: &[String]) {
    let mut kept = Vec::new();
    for (i, m) in run.members.iter().enumerate().filter(|(_, m)| m.named) {
        if leaving.iter().any(|id| id == m.harness.id()) {
            continue;
        }
        let name = Item::Instructions.as_str();
        let mut cx = run.context(m);
        cx.still_instructed = whose == For::Install
            && m.profile.part(name).is_some()
            && !m.declined.iter().any(|d| d == name);
        let before = |rel: &str| found_in(&cx, rel);
        let after = |rel: &str| left_in(&cx, plan, rel);
        for c in m.harness.kept_companions(&cx, &before, &after) {
            kept.push((i, cx.path(&c.path), c));
        }
    }
    for (i, path, c) in kept {
        plan.set(path, c.text);
        run.members[i].created.push(c.note);
    }
}

/// The files written or deleted by the plans of one run, by place, each with
/// its text before the run, or `None` for a file that was absent or couldn't
/// be read.
#[derive(Default)]
pub(super) struct Earlier(BTreeMap<PathBuf, Option<String>>);

impl Earlier {
    /// Adds the files of `plan`, the run's next plan, which must not be applied
    /// yet. A file added for an earlier plan keeps its text.
    pub(super) fn add(&mut self, plan: &Plan) {
        for path in plan.paths() {
            // After the run deletes a link, the link's path no longer resolves
            // to the link's target.
            for place in [resolved(path), own(path)] {
                self.0
                    .entry(place)
                    .or_insert_with(|| crate::fs::read_text(path).ok().flatten());
            }
        }
    }

    /// Whether a plan writes a file that was absent before the run.
    fn creates(&self) -> bool {
        self.0.values().any(Option::is_none)
    }

    /// The text of the file `rel` of `cx` before the run.
    fn text(&self, cx: &Context, rel: &str) -> Option<String> {
        let found = self.0.get(&resolved(&cx.path(rel)));
        found.cloned().unwrap_or_else(|| found_in(cx, rel))
    }
}

/// Adds to each harness of `result` a note about each other tool whose block
/// the harness loaded before the run but doesn't load after it. `result` lists
/// the named harnesses of `run` in the same order. `earlier` gives the files'
/// texts before the run, and `plan` those after it. A harness of `leaving` gets
/// no note, because the other tools also leave that harness.
///
/// When the run created a file at the project scope, a note can also be about
/// the project's own instructions or the user's own text. The function then
/// also checks each harness that is on the project's list but not in `result`,
/// and adds the notes for such a harness to the warnings of `result`, each with
/// the harness's id before it.
// sokf-implements: HAR-14_AC-11
// sokf-implements: HAR-14_AC-18
// sokf-implements: HAR-14_AC-19
pub(super) fn note_lost_blocks(
    result: &mut InstallResult,
    run: &Run,
    earlier: &Earlier,
    plan: &Plan,
    leaving: &[String],
) {
    let creates = earlier.creates() && run.cx.scope == Scope::Project;
    let own_setup = creates.then(|| OwnSetup::read(&run.cx.root)).flatten();
    let lost = |harness: &dyn Harness, mut cx: Context| {
        cx.own_setup.clone_from(&own_setup);
        let before = |rel: &str| earlier.text(&cx, rel);
        let after = |rel: &str| left_in(&cx, plan, rel);
        harness.lost_blocks(&cx, &before, &after)
    };
    let named = run.members.iter().filter(|m| m.named);
    for (m, out) in named.zip(&mut result.harnesses) {
        if !leaving.iter().any(|id| id == m.harness.id()) {
            out.notes.extend(lost(&*m.harness, run.context(m)));
        }
    }
    let listed = own_setup.iter().flat_map(|own| own.list.iter().flatten());
    for harness in listed.filter_map(|id| find(id)) {
        let id = harness.id();
        if !result.harnesses.iter().any(|h| h.harness == id) {
            for note in lost(&*harness, run.cx.clone()) {
                let warning = format!("{id}: {note}");
                // The list can have an id twice.
                if !result.warnings.contains(&warning) {
                    result.warnings.push(warning);
                }
            }
        }
    }
}
