//! `<tool> harness status`: the state of every part of a set of harnesses,
//! found by the run and the examination of install, and the absent
//! companion files, all without any write.

use std::path::Path;

use crate::{
    Result,
    fs::read_text,
    harness::{
        Bounds, InstallOptions, InstallResult, PartResult, Scope, Tool,
        examine::{edited_warnings, permission_warning},
        install::run,
        leftover::{For, leftovers},
        one_place::Writers,
        planning::{is_current_region, placing},
    },
};

/// Returns the state of every part of `harnesses` at `scope`, and the
/// absent companion files that an install would create. Writes nothing.
// sokf-implements: KIT-5_AC-1
pub fn status<T: Tool + ?Sized, I: IntoIterator<Item = S>, S: AsRef<str>>(
    tool: &T,
    harnesses: I,
    scope: Scope,
) -> Result<InstallResult> {
    status_within(tool, harnesses, scope, None)
}

/// [`status`] of a setup with the limit `bounds`, which also warns about each
/// place outside the limit.
pub(crate) fn status_within<T: Tool + ?Sized, I: IntoIterator<Item = S>, S: AsRef<str>>(
    tool: &T,
    harnesses: I,
    scope: Scope,
    bounds: Option<Bounds>,
) -> Result<InstallResult> {
    let named = harnesses.into_iter().map(|s| s.as_ref().to_string());
    let options = InstallOptions {
        bounds,
        ..InstallOptions::new(named, scope)
    };
    let mut run = run(tool, &options)?;
    let shared = run.share()?;
    let examined = run.examine(&shared)?;
    // A current region that install would move is current, with a warning.
    // sokf-implements: KIT-26_AC-4
    let mut moves = Vec::new();
    for e in examined.iter().filter(|e| run.members[e.member].named) {
        moves.extend(edited_warnings(&run, e));
        moves.extend(permission_warning(&run, e));
        let text = if is_current_region(e) {
            read_text(&run.cx.path(&e.path))?
        } else {
            None
        };
        if let Some((_, moved)) = placing(&run.markers, text.as_deref()) {
            let (h, part, path) = (run.members[e.member].harness.id(), e.part.name(), &e.path);
            moves.push(if moved {
                format!("{h}: the tools' blocks in {path} are out of their order; install moves them ({part})")
            } else {
                format!("{h}: the {part} block in {path} opens with the other form of its marker; install rewrites it")
            });
        }
    }
    let left = leftovers(&run, &shared, &examined, For::Install, |_, _, _| false);
    let mut parts: Vec<(usize, PartResult)> = examined
        .iter()
        .filter(|e| run.members[e.member].named)
        .map(|e| (e.member, left.report(e, None, For::Install, false).0))
        .collect();
    for i in 0..run.members.len() {
        let dropped = left.report_dropped(i, For::Install, false).0;
        parts.extend(dropped.into_iter().map(|p| (i, p)));
    }
    moves.extend(left.warnings(&run, For::Install));
    moves.extend(run.outside(&examined));
    let read = |path: &Path| read_text(path).ok().flatten();
    moves.extend(Writers::of(&run, &shared).warnings(&run, &read));
    moves.extend(run.status_warnings(&parts));
    run.warnings.extend(moves);
    super::companion::pending_companions(&mut run);
    Ok(run.result(&parts))
}
