//! `uninstall`: the removal of a tool's integration from a set of harnesses
//! (`KIT-22`), with the run, the states, and the plan of install.

use std::collections::BTreeMap;

use crate::{
    Result,
    harness::{
        Action, Bounds, FilePermissions, InstallOptions, InstallResult, Scope, State, Tool,
        companion::{Earlier, keep_companions, note_lost_blocks},
        examine::{Examined, unusable_warning},
        install::{Member, Run, run},
        installed,
        leftover::{
            For, KeptFiles, Leftovers, Now, external_warning, forgotten_files, forgotten_warning,
            kept_files, leftovers, unlisted_warning, unproven_warning,
        },
        meaning::Remedy,
        one_place::Common,
        part::Kind,
        planning::{leaves_files, plan_removal, remove_needed},
        record::{PartCopy, Record, Recorded, Written, render_record},
        remaining::{Heirs, Remaining, Sharer, is_same_part},
        state::{Observed, hash, observe},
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
    /// harness. `follow` and an install that removes a harness set it, because
    /// their next install writes the covered harness's part where the harness
    /// reads it. A part that covers a harness installed in a folder not in
    /// use stays, because that install doesn't write there.
    pub(crate) own_only: bool,
    /// The harnesses that the project no longer uses, because the config's
    /// list leaves them out. They need no companion file any more, not even
    /// for another tool's block.
    pub(crate) leaving: Vec<String>,
    /// The limit of a setup from a project's config.
    pub(crate) bounds: Option<Bounds>,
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
            leaving: Vec::new(),
            bounds: None,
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

/// An installed harness that still needs a part, so that an uninstall keeps
/// it.
struct User {
    /// The harness's id, or its table's name for a folder not in use.
    name: String,
    /// The harness's table in the record.
    table: String,
    /// Whether the harness's own part is at the kept part's location, so
    /// that the harness's next install finds the kept part as its own.
    /// Otherwise, the kept part is an earlier copy, which the harness's next
    /// install removes when no harness writes it.
    own: bool,
}

/// The harnesses for which an uninstall of the named harnesses of `run` keeps
/// `e`'s part. They are the installed harnesses that aren't named, that read
/// `e`'s item at `e`'s location, and that, without the named harnesses, either
/// have the same part for the item there or share another harness's part that is
/// the same. [`is_same_part`] says which part counts as the same. A harness in
/// which the user declined the part counts only when the record has a value of
/// the part for that harness.
///
/// `remaining` is the run without the named harnesses, or `None` for an
/// uninstall with `own_only`, which keeps a part only for a harness whose own
/// part is the same, or is the tool's block in the same file, so that the
/// install that follows replaces the block where it is.
///
/// A harness installed in a folder not in use, named or not, counts when its
/// own part is the same, or is the tool's block in the same file. It also
/// counts when it might load `e`'s part, renders its own part in another
/// location, and the record either has no value for its own part or lists the
/// part at `e`'s location for it.
// sokf-implements: KIT-22_AC-4
// sokf-implements: KIT-29_AC-9
fn users(run: &Run, remaining: Option<&Remaining>, e: &Examined<'_>) -> Vec<User> {
    let name = e.part.name();
    let item = name.parse::<Item>().ok();
    let here = |location: &str| run.same_place(location, &e.path);
    let elsewhere = run.elsewhere.iter().filter_map(|there| {
        let linked = there.linked_part(&run.record, name);
        let linked = linked.is_some_and(|p| is_same_part(run, p, e));
        let needs = there.needs(&run.record, e.part, &e.path);
        Some(User {
            name: there.table.clone(),
            table: there.table.clone(),
            own: needs.or(linked.then_some(true))?,
        })
    });
    let after = remaining.map_or(run, |r| &r.run);
    after
        .members
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            let declined = m.refused.iter().any(|r| r == name);
            let recorded = run.record.value(&m.table, name).is_some();
            !m.named && (!declined || recorded)
        })
        .filter(|(_, m)| {
            item.and_then(|i| m.reads.get(&i))
                .is_some_and(|r| r.always.iter().chain(&r.maybe).any(|l| here(l)))
        })
        .filter_map(|(i, m)| {
            let shared = remaining.and_then(|r| r.shared.get(&(i, name.to_string())));
            let covered = remaining
                .zip(shared)
                .is_some_and(|(r, c)| c.by.is_some() && r.has_at(c, e));
            let own = m.profile.part(name).is_some_and(|p| {
                let same = is_same_part(run, p, e);
                match remaining {
                    None => same || p.same_block(e.part),
                    Some(_) => same && (shared.is_none() || covered),
                }
            });
            (own || covered).then(|| User {
                name: m.harness.id().to_string(),
                table: m.table.clone(),
                own,
            })
        })
        .chain(elsewhere)
        .collect()
}

/// Whether `e`, a part that the uninstall leaves, is an edited part with entries
/// that only the record shows to be the tool's, so that no uninstall removes
/// them after this one takes the harness out of the record. A part that another
/// installed harness uses doesn't count, because the user still needs it, and
/// neither does one for which another warning gives the same advice.
// sokf-implements: KIT-22_AC-23
fn is_forgotten(run: &Run, heirs: &Heirs<'_>, e: &Examined<'_>) -> Result<bool> {
    let is_left = e.state == State::Edited && e.unusable.is_none();
    Ok(is_left && e.merged.needs_record && heirs.sharers(run, e)?.is_empty())
}

/// Whether an installed harness that isn't named uses what the uninstall leaves
/// of `e`: one that [`users`] gives, or one whose own part of the same name is at
/// the same place, even with other content.
// sokf-implements: KIT-30_AC-40
fn is_used_elsewhere(run: &Run, remaining: &Remaining, e: &Examined<'_>) -> bool {
    let name = e.part.name();
    let uses = |m: &Member| {
        let part = m.profile.part(name);
        !m.named
            && !m.refused.iter().any(|r| r == name)
            && part.is_some_and(|p| run.same_place(&p.location(), &e.path))
    };
    run.members.iter().any(uses) || !users(run, Some(remaining), e).is_empty()
}

/// What the parts of `sharers` have in common with the part of a named harness.
fn common_with(sharers: &[Sharer]) -> Common {
    let mut common = Common::default();
    for s in sharers {
        common.join(&s.common);
    }
    common
}

/// The files of `e`, an edited part that the uninstall leaves, whose text the
/// sources don't have: first those that can be the user's, with the rest of
/// their skills ([`kept_files`]), and then the others, which no later uninstall
/// removes ([`forgotten_files`]). Both leave out each file that another
/// installed harness uses, because the user still needs it. `listed` says
/// whether the record still lists `e` after the uninstall, so that a later one
/// can remove the others. `remaining` has the same meaning as for [`users`].
// sokf-implements: KIT-22_AC-31
fn files_only_there(
    run: &Run,
    plan: &Plan,
    heirs: &Heirs<'_>,
    remaining: Option<&Remaining>,
    e: &Examined<'_>,
    left: &Leftovers,
    listed: bool,
) -> Result<(KeptFiles, KeptFiles)> {
    if !matches!(e.part.kind, Kind::Files { .. }) || !users(run, remaining, e).is_empty() {
        return Ok(Default::default());
    }
    let common = common_with(&heirs.sharers(run, e)?);
    let own = kept_files(run, plan, e, left, &common);
    let forgotten = if listed {
        KeptFiles::default()
    } else {
        forgotten_files(run, plan, e, &own, &common)
    };
    Ok((own, forgotten))
}

/// The parts that count as staying at an uninstall: the parts of the remaining
/// harnesses, the parts of the installs in other folders that [`Now::without`]
/// includes, the declined parts that the record lists for the named harnesses,
/// and, without `force`, the edited parts of the named harnesses.
fn staying(run: &Run, remaining: &Remaining, examined: &[Examined<'_>], force: bool) -> Now {
    let named = run.members.iter().filter(|m| m.named);
    let named: Vec<&str> = named.map(|m| m.harness.id()).collect();
    let mut now = Now::without(&named, &remaining.run, &remaining.shared);
    let is_left =
        |e: &&Examined<'_>| run.members[e.member].named && e.state == State::Edited && !force;
    for e in examined.iter().filter(is_left) {
        now.add_part(run, e.part);
    }
    for m in run.members.iter().filter(|m| m.named) {
        let parts = m.profile.parts().iter();
        let declined = parts.filter(|p| m.refused.iter().any(|r| r == p.name()));
        now.add(run, &m.table, &m.refused, Some(declined));
    }
    now
}

/// A part that an uninstall keeps, with what [`copy_kept`] needs to record
/// it for the harnesses that use it.
struct Kept {
    /// The named harness's table.
    from: String,
    /// The part's name.
    part: String,
    /// The value of the content found, or `None` for an edited part.
    found: Option<Recorded>,
    /// The copy to record, from [`Run::recorded_copy`].
    copy: Option<PartCopy>,
    /// The places of the part's files behind a link.
    places: BTreeMap<String, String>,
    users: Vec<User>,
}

/// Records each part of `kept` in the tables of the harnesses that use it,
/// with the part's value, and its place and entries where they are known, so
/// that a later run still finds the part. For a part that isn't edited, the
/// value is that of the content found, which replaces an older value, so
/// that a later install finds the part stale, not edited. The table still
/// lists everything else that it listed before, such as a leftover. For an
/// edited part, the value is the one that `from` has for the named harness,
/// and a table that already has a value for the part keeps it.
// sokf-implements: KIT-22_AC-4
fn copy_kept(from: &Record, kept: Vec<Kept>, record: &mut Record) {
    for k in kept {
        let value = k.found.as_ref().or_else(|| from.value(&k.from, &k.part));
        let Some(value) = value else {
            continue;
        };
        for user in &k.users {
            let table = &user.table;
            let has_own = record.value(table, &k.part).is_some();
            // A table written by a version up to 0.7.1 has one value for the
            // part and no place, so it can't also list a copy at another
            // place.
            let old = has_own && record.written(table, &k.part).is_none();
            if (has_own && k.found.is_none())
                || (old && !user.own)
                || !record.harnesses.contains_key(table)
            {
                continue;
            }
            let Some(mut copy) = k.copy.clone() else {
                if user.own {
                    record.renew(table, &k.part, value.clone());
                }
                continue;
            };
            if k.found.is_some() {
                copy.value = value.clone();
                copy.places.clone_from(&k.places);
            }
            let others: Vec<PartCopy> = record
                .written(table, &k.part)
                .into_iter()
                .flat_map(Written::copies)
                .cloned()
                .collect();
            let copies = std::iter::once(copy).chain(others).collect();
            record.put(table, &k.part, copies);
        }
    }
}

/// The value of the content found for `e`'s part, or `None` when the part is
/// edited or absent.
fn found_value(run: &Run, e: &Examined<'_>) -> Result<Option<Recorded>> {
    if e.state == State::Edited {
        return Ok(None);
    }
    Ok(
        match observe(&run.cx, &e.observed_part(), &e.path, &run.markers)? {
            Observed::Present(found) => Some(hash(&found)),
            Observed::Absent => None,
        },
    )
}

/// Removes the tool's integration from each named harness. A current or
/// stale part is removed, and an edited part only with `force`, unless an
/// installed harness that isn't named, or a harness installed in a folder
/// not in use, needs the part. A declined, shared, or absent part stays. When
/// a remaining harness shared a removed part, and so needs another part, the
/// uninstall writes the other part. Content that the tool wrote earlier and no
/// longer writes is removed too, but only with `force` when someone changed
/// it. An earlier block that has the only text of the source of the
/// instructions stays even with `force`, because it might be the user's only
/// copy. Where the record has no value for a part, an MCP server, a permission,
/// or any other entry that doesn't show who wrote it stays too, even with
/// `force`, unless another harness's table lists the entry. A file of a file
/// part also stays, with the rest of its skill, even with `force`, when the
/// file can be the user's and the sources don't have its text. The named
/// harnesses' tables for the folders in use are removed from the record, and
/// the declined store stays as found. A companion file stays when a harness
/// still needs it to load what the uninstall leaves for other tools. Every
/// refusal comes before any write.
// sokf-implements: KIT-22_AC-3
// sokf-implements: KIT-22_AC-6
// sokf-implements: KIT-22_AC-7
// sokf-implements: KIT-22_AC-8
// sokf-implements: KIT-22_AC-9
pub fn uninstall<T: Tool + ?Sized>(tool: &T, opts: &UninstallOptions) -> Result<InstallResult> {
    let (plan, result) = plan_uninstall(tool, opts)?;
    apply_plan(&plan, &FilePermissions::new())?;
    Ok(result)
}

/// Makes every check of [`uninstall`], and writes nothing, so that a caller can
/// refuse an uninstall before it changes a file itself. Returns the result that
/// the uninstall would give.
pub(crate) fn check_uninstall<T: Tool + ?Sized>(
    tool: &T,
    opts: &UninstallOptions,
) -> Result<InstallResult> {
    plan_uninstall(tool, opts).map(|(_, result)| result)
}

/// The plan of the uninstall that `opts` gives, and the result to return
/// after the plan is written.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the parts, whose steps share the plan and the record"
)]
fn plan_uninstall<T: Tool + ?Sized>(
    tool: &T,
    opts: &UninstallOptions,
) -> Result<(Plan, InstallResult)> {
    let named = if opts.harnesses.iter().any(|n| n == "all") {
        installed(tool, opts.scope)?
    } else {
        opts.harnesses.clone()
    };
    let options = InstallOptions {
        bounds: opts.bounds.clone(),
        ..InstallOptions::new(named.clone(), opts.scope)
    };
    let mut run = run(tool, &options)?;
    let shared = run.share()?;
    let examined = run.examine(&shared)?;
    let mut remaining = Remaining::new(tool, &named, opts)?;
    let mut heirs = remaining.heirs()?;
    let mut left = leftovers(&run, &shared, &examined, For::Uninstall, |_, _, _| {
        opts.force
    });
    let now = staying(&run, &remaining, &examined, opts.force);
    let mut plan = run.plan();
    let mut unlinked = Vec::new();
    let mut parts = Vec::new();
    let mut notes = Vec::new();
    let mut warnings = Vec::new();
    let mut kept: Vec<Kept> = Vec::new();
    for e in &examined {
        let m = &run.members[e.member];
        if !m.named {
            continue;
        }
        let wanted = match e.state {
            State::Current => true,
            // When every existing file of the part is its own source, the library
            // wrote none of them, so only a forced uninstall removes them.
            // sokf-implements: KIT-22_AC-24
            State::Stale => opts.force || !run.has_only_own_sources(e),
            State::Edited => opts.force,
            _ => false,
        };
        let id = m.harness.id();
        let is_left = e.state == State::Edited && !wanted;
        let listed = is_left && heirs.keep(&run, &shared, e, id, run.recorded_copy(e).as_ref());
        let (own, forgotten) = if is_left {
            let remaining = (!opts.own_only).then_some(&remaining);
            files_only_there(&run, &plan, &heirs, remaining, e, &left, listed)?
        } else {
            Default::default()
        };
        if !wanted {
            let stays = e.merged.needs_the_record() || !own.is_empty() || !forgotten.is_empty();
            // sokf-implements: KIT-3_AC-10
            let remedy = if stays {
                Remedy::ByHand
            } else {
                Remedy::ForcedUninstall
            };
            warnings.extend(unusable_warning(&run, e, remedy));
        }
        // An uninstall removes the harness's table from the record. So a
        // further uninstall without `force` doesn't repeat these warnings.
        // sokf-implements: KIT-22_AC-22
        let has_value = run.record.value(&m.table, e.part.name()).is_some();
        let behind = if wanted || has_value {
            run.behind_warnings(e, true)
        } else {
            Vec::new()
        };
        // One warning for the part is enough, and the one about a link also
        // gives the place.
        // sokf-implements: KIT-30_AC-25
        let is_unproven = e.merged.unproven && behind.is_empty() && (wanted || has_value);
        if e.merged.unlisted && behind.is_empty() {
            warnings.push(unlisted_warning(id, &e.path, e.part.name()));
        }
        let is_behind = !behind.is_empty();
        warnings.extend(behind);
        let users = if wanted {
            users(&run, (!opts.own_only).then_some(&remaining), e)
        } else {
            Vec::new()
        };
        let sharers = if wanted {
            heirs.sharers(&run, e)?
        } else {
            Vec::new()
        };
        let common = common_with(&sharers);
        if is_left {
            if !is_behind && !listed && is_forgotten(&run, &heirs, e)? {
                warnings.push(forgotten_warning(id, &e.path, e.part.name()));
            }
            if e.unusable.is_none() {
                warnings.extend(own.warnings(id, e));
                left.keep(e, &own);
                warnings.extend(forgotten.forgotten_warnings(id, e));
            }
        }
        let stays = !users.is_empty() || common.is_all_of(&run, e, &now)?;
        // sokf-implements: KIT-30_AC-40
        if is_unproven && !is_used_elsewhere(&run, &remaining, e) {
            warnings.push(unproven_warning(&run, e));
        }
        // The install that follows an uninstall with `own_only` writes what
        // the remaining harnesses need.
        let replaced = wanted && !opts.own_only && heirs.replace(&run, &shared, e, id, stays);
        let mut action = None;
        let mut by = None;
        if wanted && stays {
            action = Some(Action::Kept);
            let mut names: Vec<&str> = users.iter().map(|u| u.name.as_str()).collect();
            for s in &sharers {
                if !names.contains(&s.name.as_str()) {
                    names.push(&s.name);
                }
            }
            by = Some(names.join(", "));
            // The uninstall records the part of each sharer separately.
            let shares = |u: &User| sharers.iter().any(|s| s.table == u.table);
            let users: Vec<User> = users.into_iter().filter(|u| !shares(u)).collect();
            // Where the record says nothing of a merge part, its entries can be
            // the user's own. If this run recorded a value for the part, a
            // later uninstall would take them for the tool's.
            // sokf-implements: KIT-22_AC-4
            let is_merge = matches!(e.part.kind, Kind::Merge { .. });
            if !users.is_empty() && (!is_merge || run.is_recorded(e)) {
                kept.push(Kept {
                    from: m.table.clone(),
                    part: e.part.name().to_string(),
                    found: found_value(&run, e)?,
                    copy: run.recorded_copy(e),
                    places: e.places.clone(),
                    users,
                });
            }
        } else if wanted {
            let removed = if replaced {
                Some(Vec::new())
            } else {
                let own = kept_files(&run, &plan, e, &left, &common);
                warnings.extend(own.warnings(id, e));
                left.keep(e, &own);
                plan_removal(&run, &mut plan, e, &common, &now, &own)?
            };
            if let Some(left) = removed {
                unlinked.extend(left);
                // The uninstall removes nothing when every entry of a merge
                // part is the user's own, or when every file of a file part
                // stays ([`leaves_files`]).
                // sokf-implements: KIT-22_AC-9
                let removes = e.has_own_content() && !leaves_files(&run, &plan, e);
                action = removes.then_some(Action::Removed);
            } else {
                warnings.push(external_warning(id, &e.path, e.part.name()));
            }
        }
        heirs.share(e, sharers);
        let (mut part, more) = left.report(e, action, For::Uninstall, true);
        if by.is_some() {
            part.by = by;
        }
        parts.push((e.member, part));
        notes.extend(more.into_iter().map(|n| (e.member, n)));
    }
    unlinked.extend(left.plan(&run, &mut plan)?);
    remove_needed(&run, &mut plan, &left, &heirs.staying())?;
    if !opts.own_only {
        heirs.restore(&left)?;
    }
    heirs.plan(&mut plan)?;
    warnings.extend(heirs.warnings());
    warnings.extend(run.unlinked_warnings(&plan, &unlinked));
    for i in 0..run.members.len() {
        let (dropped, more) = left.report_dropped(i, For::Uninstall, true);
        parts.extend(dropped.into_iter().map(|p| (i, p)));
        notes.extend(more.into_iter().map(|n| (i, n)));
    }
    warnings.extend(left.warnings(&run, For::Uninstall));
    let mut record = run.record.clone();
    copy_kept(&run.record, kept, &mut record);
    heirs.assume(&mut record);
    left.forget(&run, &mut record);
    for m in run.members.iter().filter(|m| m.named) {
        record.remove(&m.table);
    }
    heirs.record(&plan, &mut record);
    let written = heirs.results();
    left.hand_over(&run, &shared, For::Uninstall, &plan, &mut record);
    remaining.record_versions(&plan, &mut record);
    heirs.end_marks(&plan, &mut record);
    warnings.extend(remaining.forget_old_files(&mut record));
    run.forget_own_sources(&plan, &mut record);
    run.mark_files(&plan, &mut record);
    debug_assert!(run.has_no_new_bare_value(&record), "{record:?}");
    for (i, note) in notes {
        run.members[i].created.push(note);
    }
    if record.harnesses.is_empty() {
        if run.record_path.is_file() {
            plan.record = Some((run.record_path.clone(), None));
        }
    } else if record != run.stored {
        let text = render_record(&record, &tool.record_header());
        plan.record = Some((run.record_path.clone(), Some(text)));
    }
    let others = remaining.finish(&written, &mut plan);
    keep_companions(&mut run, &mut plan, For::Uninstall, &opts.leaving);
    run.check(&plan)?;
    // The warnings of install's run, such as about content loaded twice,
    // don't apply to an uninstall, so the result keeps only the uninstall's
    // warnings.
    run.warnings = warnings;
    // The declined store is the user's, so the plan leaves it as found.
    let mut result = run.result(&parts);
    // Nothing is written yet, so the files on the disk have the earlier texts.
    let earlier = Earlier::default();
    note_lost_blocks(&mut result, &run, &earlier, &plan, &opts.leaving);
    result.harnesses.extend(others);
    result.left_changed = left.leaves_changed();
    Ok((plan, result))
}
