//! The functions that plan the write of one part, and the removal of one
//! part or one leftover. A change to an existing file starts from the text
//! already planned for the file, or else from the text on disk.

use std::path::{Path, PathBuf};

use crate::{
    Result,
    fs::{link_chain, read_text, real},
    harness::{
        InstallOptions, InstallResult, Markers, MergeOp, State, Tool,
        examine::Examined,
        file::render_files,
        install::{Run, plan_install},
        leftover::{KeptFiles, Leftovers, Now},
        merge::{Doc, Entry, holds_nothing, render_merge, render_unmerge},
        one_place::{Common, same_text},
        part::Kind,
        write::{Plan, is_unchanged, resolved},
    },
};

/// Makes every check of [`install`](super::install()), and writes nothing, so
/// that a caller can refuse an install before it changes a file itself.
/// Returns the result of the install's first plan.
pub(crate) fn check_install<T: Tool + ?Sized>(
    tool: &T,
    opts: &InstallOptions,
) -> Result<InstallResult> {
    plan_install(tool, opts).map(|planned| planned.result)
}

/// The text of `path`: the text already planned for it, or `None` for a
/// planned deletion, else the text on disk.
pub(super) fn existing_text(plan: &Plan, path: &Path) -> Result<Option<String>> {
    if let Some(planned) = plan.pending(path) {
        return Ok(planned.map(str::to_string));
    }
    read_text(path)
}

/// Plans the permission to execute for the files of the current part `e` that
/// lack it, and returns whether there are any.
// sokf-implements: KIT-4_AC-11
// sokf-implements: KIT-4_AC-12
pub(super) fn plan_permissions(run: &Run, plan: &mut Plan, e: &Examined<'_>) -> bool {
    let at = run.cx.path(&e.path);
    for rel in &e.not_executable {
        plan.make_executable(at.join(rel));
    }
    !e.not_executable.is_empty()
}

/// Plans the write of one part. Without `forced`, leaves each file and each
/// entry that has the content of another harness's part. Refuses a text that
/// the setup can't copy, and a write of a text into its own file, except that a
/// file of a file part stays unwritten when only its line ends would change.
// sokf-implements: KIT-4_AC-7
// sokf-implements: KIT-7_AC-1
pub(super) fn plan_part(run: &Run, plan: &mut Plan, e: &Examined<'_>, forced: bool) -> Result<()> {
    let fs_path = run.cx.path(&e.path);
    match &e.part.kind {
        Kind::Files { .. } => {
            let stays = |rel: &str| !forced && e.other_files.iter().any(|f| f == rel);
            for (rel, text) in render_files(e.part).into_iter().filter(|(r, _)| !stays(r)) {
                let path = fs_path.join(&rel);
                if !is_unchanged(&path, &text) {
                    // A file that is its own source differs only in its line
                    // ends, and stays as the user wrote it.
                    let harness = run.members[e.member].harness.id();
                    if run.is_own_source(harness, e.part.name(), (&rel, &text), &path) {
                        continue;
                    }
                    run.check_own_file(e, Some(&rel), &path)?;
                    run.check_copy(e, Some(&rel))?;
                }
                // This text can replace another harness's text in the plan. The
                // permission planned for that text must then go too.
                let earlier = existing_text(plan, &path).ok().flatten();
                if earlier.is_none_or(|t| !same_text(&rel, &t, &text)) {
                    plan.keep_permissions(&path);
                }
                // sokf-implements: KIT-4_AC-10
                if run.lacks_permission(e.part, &e.path, &rel) {
                    plan.make_executable(path.clone());
                }
                plan.set(path, text);
            }
        }
        Kind::Region { block, .. } => {
            let existing = existing_text(plan, &fs_path)?;
            if let Some(text) = run.markers.render(existing.as_deref(), block) {
                run.check_own_file(e, None, &fs_path)?;
                run.check_copy(e, None)?;
                plan.set(fs_path, text);
            }
        }
        Kind::Merge { .. } => {
            // The tool's old entries of a hook event that it no longer uses
            // are removed as in an uninstall, so that no empty event stays.
            let (unused, write): (Vec<_>, Vec<_>) = e
                .merged
                .write
                .iter()
                .filter(|op| forced || !e.merged.others.contains(op))
                .cloned()
                .partition(MergeOp::expects_nothing);
            if !unused.is_empty() {
                remove_entries(plan, fs_path.clone(), &e.path, &unused)?;
            }
            let existing = existing_text(plan, &fs_path)?;
            if let Some(text) = render_merge(&e.path, existing.as_deref(), &write)? {
                run.check_copy(e, None)?;
                plan.set(fs_path, text);
            }
        }
        Kind::External(ext) => plan.externals.push(ext.clone()),
    }
    Ok(())
}

/// A file that stays after the deletion of a link to it, because
/// [`Run::owns_target`] is false for it.
pub(super) struct Unlinked {
    /// The index of the member whose part had the link.
    pub(super) member: usize,
    /// The name of the part.
    pub(super) part: String,
    /// The path of the link, relative to the root.
    pub(super) path: String,
    /// The place of the file.
    pub(super) place: PathBuf,
}

/// Plans the removal of one part, except for the files and entries in `common`,
/// the files behind a link that can be the user's ([`Examined::behind`]), and
/// the files in `kept`. When the path of a file in `common` is a link, the link
/// still goes, as [`remove_part_file`] says. `now` has the parts that stay.
/// Returns each [`Unlinked`] file, or `None` when the part can't be removed: an
/// external part that its tool can't remove.
// sokf-implements: KIT-22_AC-1
// sokf-implements: KIT-22_AC-2
// sokf-implements: KIT-22_AC-22
pub(super) fn plan_removal(
    run: &Run,
    plan: &mut Plan,
    e: &Examined<'_>,
    common: &Common,
    now: &Now,
    kept: &KeptFiles,
) -> Result<Option<Vec<Unlinked>>> {
    let fs_path = run.cx.path(&e.path);
    let mut unlinked = Vec::new();
    match &e.part.kind {
        Kind::Files { .. } => {
            for (rel, _) in render_files(e.part) {
                if e.behind.contains(&rel) || kept.has(&rel) {
                    continue;
                }
                let at = (e.path.as_str(), rel.as_str());
                let stays = common.has_file(&rel);
                let place = remove_part_file(run, plan, now, at, stays);
                unlinked.extend(place.map(|place| Unlinked {
                    member: e.member,
                    part: e.part.name().to_string(),
                    path: format!("{}/{rel}", e.path),
                    place,
                }));
            }
        }
        Kind::Region { .. } => remove_block(plan, &run.markers, fs_path)?,
        Kind::Merge { .. } => {
            let undo = e.merged.removed().filter(|op| !common.has_op(op));
            let undo: Vec<MergeOp> = undo.cloned().collect();
            remove_entries(plan, fs_path, &e.path, &undo)?;
        }
        Kind::External(ext) => {
            if !ext.removable() {
                return Ok(None);
            }
            plan.removals.push(ext.clone());
        }
    }
    Ok(Some(unlinked))
}

/// Whether `e` is a file part with at least one existing file, and `plan`
/// deletes none of its files. `plan` must already contain the removal of the
/// part.
pub(super) fn leaves_files(run: &Run, plan: &Plan, e: &Examined<'_>) -> bool {
    let files = render_files(e.part).into_iter();
    let files = files.map(|(rel, _)| run.file(&e.path, &rel));
    let mut there = files.filter(|path| path.exists()).peekable();
    there.peek().is_some() && there.all(|path| plan.pending(&path) != Some(None))
}

/// Plans the removal of the file `rel` of a file part at `location`. When
/// `stays` is true, because another part has the file too, the function plans
/// only the removal of a link at the file's path. `now` has the parts that
/// stay.
///
/// When the path is a link, the function also plans the deletion of the file to
/// which the link leads, and of each link between the two, if
/// [`Run::owns_target`] is true for the file. It leaves the file when a part
/// that stays has it, or when it is in a source, and leaves each further link
/// outside the limit of a project's config. It also leaves the link at the path
/// when the path of a file that stays leads through that link. Returns the
/// place of the file when the file stays only because [`Run::owns_target`] is
/// false.
// sokf-implements: KIT-22_AC-26
// sokf-implements: KIT-22_AC-28
// sokf-implements: KIT-32_AC-6
pub(super) fn remove_part_file(
    run: &Run,
    plan: &mut Plan,
    now: &Now,
    (location, rel): (&str, &str),
    stays: bool,
) -> Option<PathBuf> {
    let path = run.file(location, rel);
    let chain = link_chain(&path);
    let Some(target) = chain.last() else {
        if !stays {
            remove_file(plan, path);
        }
        return None;
    };
    if now.leads_through(&path) {
        return None;
    }
    let has_other =
        stays || now.has(&real(target)) || plan.is_source_file(target) || !target.exists();
    let is_ours = run.owns_target(&path);
    let goes = !has_other && is_ours;
    let allows = |at: &PathBuf| run.bounds.as_ref().is_none_or(|b| b.contains(at));
    let root = real(&run.cx.root);
    // The file goes first, and the link at the path last, so that a later run
    // still finds the file when its deletion fails.
    for at in chain.iter().rev().filter(|at| goes && allows(at)) {
        // The path starts with the root as the plan gives it, with no link
        // resolved, so that the run also removes the directories that the
        // deletion leaves empty.
        let below = at.strip_prefix(&root).map(|rel| run.cx.root.join(rel));
        remove_file(plan, below.unwrap_or_else(|_| at.clone()));
    }
    remove_file(plan, path);
    (!has_other && !is_ours).then(|| target.clone())
}

/// Plans the deletion of the file at `path`, if the file exists or the plan
/// writes it.
fn remove_file(plan: &mut Plan, path: PathBuf) {
    if path.exists() || plan.pending(&path).is_some() {
        plan.delete(path);
    }
}

/// Plans the removal of the tool's block from the file at `path`. When the file
/// contains nothing else, [`Plan::empty`] says what happens to it.
pub(super) fn remove_block(plan: &mut Plan, markers: &Markers, path: PathBuf) -> Result<()> {
    let Some(text) = existing_text(plan, &path)? else {
        plan.delete_emptied(path);
        return Ok(());
    };
    match markers.remove(&text) {
        Some(out) if out.trim().is_empty() => plan.empty(path, out),
        Some(out) => plan.set(path, out),
        None => plan.delete_emptied(path),
    }
    Ok(())
}

/// Plans the removal of the entries of `ops` from the file at `path`. When the
/// file contains nothing else, [`Plan::empty`] says what happens to it. `shown`
/// is the path as a refusal shows it.
pub(super) fn remove_entries(
    plan: &mut Plan,
    path: PathBuf,
    shown: &str,
    ops: &[MergeOp],
) -> Result<()> {
    let Some(text) = existing_text(plan, &path)? else {
        plan.delete_emptied(path);
        return Ok(());
    };
    let needed = ops.iter().filter(|op| !op.needed_by().is_empty());
    let needed = needed.map(|op| (path.clone(), shown.to_string(), op.clone()));
    plan.needed.extend(needed);
    match render_unmerge(shown, &text, ops)? {
        Some(out) if holds_nothing(shown, &out) => plan.empty(path, out),
        Some(out) => plan.set(path, out),
        None => plan.delete_emptied(path),
    }
    Ok(())
}

/// Plans again the removal of each member and entry in the field `needed` of
/// `plan`, such as the version of a hooks file. The first removal leaves a
/// member or an entry that other content of its file needs, even when the tool
/// wrote that content, for a part that stays or for one that the run removes
/// later. None of these parts has the member or the entry, so this removal takes
/// it out unless the user's own content needs it.
///
/// The tool's content in the file is what the record of `run` lists, the rest of
/// the field `needed`, and what `others`, the parts that stay, have there, which
/// the record of an old version doesn't list. An entry that `left` leaves at a
/// place where the library removes no leftover doesn't count as the tool's,
/// because it can be the user's own. Neither does an entry that the record's
/// match finds there at a hook event, because the run has already removed the
/// entries that the tool's own match finds.
// sokf-implements: KIT-22_AC-12
// sokf-implements: KIT-30_AC-38
pub(super) fn remove_needed(
    run: &Run,
    plan: &mut Plan,
    left: &Leftovers,
    others: &[&Examined<'_>],
) -> Result<()> {
    let needed = std::mem::take(&mut plan.needed);
    for (path, shown, op) in &needed {
        let Some(text) = existing_text(plan, path)? else {
            continue;
        };
        let place = resolved(path);
        let here = others
            .iter()
            .filter(|e| resolved(&run.cx.path(&e.path)) == place);
        let gone = needed.iter().filter(|(p, ..)| resolved(p) == place);
        let ops = here.flat_map(|e| &e.merged.undo);
        let ops = ops.chain(gone.map(|(.., op)| op)).cloned();
        let doc = Doc::parse(shown, &text)?;
        let listed = run.all_listed(shown).into_iter();
        let can_be_users = run.limit_at(path, &place).is_some();
        let stays =
            |e: &Entry| (can_be_users && e.is_owned()) || left.leaves_outside(run, &place, e);
        let listed = listed.filter(|e| !stays(e));
        let listed = listed.filter_map(|entry| {
            let value = entry.find(&doc)?;
            Some(entry.removal(&value))
        });
        let ops: Vec<MergeOp> = ops.chain(listed).collect();
        let rest = render_unmerge(shown, &text, &ops)?.unwrap_or(text);
        if Doc::parse(shown, &rest)?.extract(op)?.is_none() {
            remove_entries(plan, path.clone(), shown, &[op.unneeded()])?;
        }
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
