//! The companion files of an install: the files needed by a harness in
//! addition to its parts. An install creates each one that is absent, and
//! never records or removes one. `status` lists each absent one as pending.
//! An uninstall keeps a companion file when a harness still needs it to
//! load what the uninstall leaves for other tools.

use crate::harness::{
    Companion, Context, Part,
    install::{Member, Run},
    write::Plan,
};

/// The companion files that `m`'s harness gives for the parts of its
/// profile that aren't declined.
fn wanted(m: &Member, cx: &Context) -> Vec<Companion> {
    let kept: Vec<Part> = m
        .profile
        .parts()
        .iter()
        .filter(|p| !m.declined.iter().any(|d| d == p.name()))
        .cloned()
        .collect();
    m.harness.companions(cx, &kept)
}

/// Plans the companion files of each named harness of `run`, and adds the
/// note of each to the harness's notes. Skips a companion file whose path
/// exists or already has a planned write.
// sokf-implements: HAR-1_AC-9
pub(super) fn plan_companions(run: &mut Run, plan: &mut Plan) {
    for m in run.members.iter_mut().filter(|m| m.named) {
        for c in wanted(m, &run.cx) {
            let path = run.cx.path(&c.path);
            if std::fs::symlink_metadata(&path).is_ok() || plan.pending(&path).is_some() {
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

/// Plans each companion file that a named harness of `run` needs to keep
/// after the uninstall, from the text of each file before the uninstall and
/// as `plan` leaves it, and adds the file's note to the harness's notes.
// sokf-implements: HAR-1_AC-10
pub(super) fn keep_companions(run: &mut Run, plan: &mut Plan) {
    let cx = run.cx.clone();
    let before = |rel: &str| crate::fs::read_text(&cx.path(rel)).ok().flatten();
    let after = |rel: &str| match plan.pending(&cx.path(rel)) {
        Some(planned) => planned.map(str::to_string),
        None => before(rel),
    };
    let mut kept = Vec::new();
    for (i, m) in run.members.iter().enumerate().filter(|(_, m)| m.named) {
        for c in m.harness.kept_companions(&cx, &before, &after) {
            kept.push((i, c));
        }
    }
    for (i, c) in kept {
        plan.set(cx.path(&c.path), c.text);
        run.members[i].created.push(c.note);
    }
}
