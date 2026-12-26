//! The copies that the library assumes for a part of a record of a version up
//! to 0.7.1, which has the part's value but not its place, and the files that
//! stay because the record doesn't show whether they are the user's.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use same_same::Fingerprint;
use serde_json::Value;

use super::{Fate, Leftover, Leftovers, Now, Piece, What, copies_of, fate::pieces, usual_part};
use crate::{
    eol::normalise,
    fs::{one_line, read_text, real},
    harness::{
        Markers, Part,
        examine::Examined,
        install::{Covered, Member, Run},
        merge::{Doc, Entry, MergeOp},
        one_place::{Common, same_text},
        part::Kind,
        record::{CopyKind, PartCopy, Record, Recorded},
        reference::keep_source,
        state::{Found, hash, holds},
        write::Plan,
    },
    integration::Item,
};

/// The copy of `part` that the library assumes for a record of a version up
/// to 0.7.1, which has only the part's `value`: a copy at the place that the
/// harness gives the part now, with the entries that the part has now. For a
/// reference, the copy has only the entry with the source. `None` for a value
/// that doesn't fit the part, and for an external part.
// sokf-implements: KIT-30_AC-11
pub(super) fn old_copy(run: &Run, part: &Part, value: &Recorded) -> Option<PartCopy> {
    let mut entries = match (&part.kind, value) {
        (Kind::Files { .. }, Recorded::Files(_)) | (Kind::Region { .. }, Recorded::One(_)) => {
            Vec::new()
        }
        // Such a version wrote each ordered rule as a member of an object.
        (Kind::Merge { ops, .. }, Recorded::One(_)) => {
            let had = |op: &&MergeOp| op.as_rule().is_none() || !Entry::of(op).by_value();
            let ops = ops.iter().filter(|op| !op.expects_nothing());
            ops.filter(had).map(Entry::of).collect()
        }
        _ => return None,
    };
    if part.is_reference() {
        let item = part.name().parse::<Item>().ok();
        let source = item.and_then(|i| run.sources.get(&i));
        keep_source(&mut entries, source.map(String::as_str));
    }
    Some(PartCopy {
        kind: part.kind.copy_kind(),
        location: part.location(),
        value: value.clone(),
        entries,
        places: BTreeMap::new(),
        older: match value {
            Recorded::Files(files) => files.keys().cloned().collect(),
            Recorded::One(_) => BTreeSet::new(),
        },
        wrote: BTreeMap::new(),
        found: BTreeSet::new(),
    })
}

/// The copy of the tool's block that the library assumes for a record of a
/// version up to 0.7.1 when the tool no longer declares its instructions.
/// `value` is the value of the part `name` of `m` in the record. The copy is
/// at the place that the harness gives the block now. `None` for another
/// part, and when that file has no block of the tool.
// sokf-implements: KIT-30_AC-11
pub(super) fn old_block(run: &Run, m: &Member, name: &str, value: &Recorded) -> Option<PartCopy> {
    if name != Item::Instructions.as_str() {
        return None;
    }
    let part = usual_part(run, m, Item::Instructions)?;
    let copy = old_copy(run, &part, value).filter(|c| c.kind == CopyKind::Region)?;
    let text = read_text(&run.cx.path(&copy.location)).ok().flatten()?;
    run.markers.find(&text)?;
    Some(copy)
}

/// The copy of the tool's hooks that the library assumes for a record of a
/// version up to 0.7.1 when the harness of `m` leaves all of them out, because
/// they now run in the background. `value` is the value of the part `name` of
/// `m` in the record. The copy has the tool's entries in the file. When they
/// don't match `value`, the library treats the tool's hooks as changed by the
/// user.
// sokf-implements: KIT-30_AC-11
pub(super) fn old_hooks(run: &Run, m: &Member, name: &str, value: &Recorded) -> Option<PartCopy> {
    let part = m.whole_hooks.as_ref().filter(|p| p.name() == name)?;
    let mut copy = old_copy(run, part, value)?;
    if let Kind::Merge { ops, .. } = &part.kind {
        let text = read_text(&run.cx.path(&copy.location)).ok().flatten()?;
        let doc = Doc::parse(&copy.location, &text).ok()?;
        let found: Vec<(&MergeOp, Value)> = ops
            .iter()
            .filter_map(|op| Some((op, doc.extract(op).ok()??)))
            .collect();
        let values = found.iter().map(|(_, v)| v.clone()).collect();
        let ours = holds(value, &Found::Entries(values));
        copy.entries = found
            .iter()
            .map(|(op, v)| match Entry::of(op) {
                e if ours => e.with(v),
                e if !e.is_owned() => e,
                e => e.with(&Value::Null),
            })
            .collect();
    }
    Some(copy)
}

/// Whether `what`, a piece of `copy`, is a file at `path` that can be the
/// user's, because the record doesn't show that the library created it: either
/// [`Run::can_be_the_users`] is true for the file, or only a version up to
/// 0.7.1 recorded it ([`is_of_an_old_record`]). `copy` is a copy of the part
/// `name` of `m`, and `now` is what the harnesses write now.
///
/// The first condition doesn't count for a file of the agents' source that the
/// library doesn't read. The second doesn't count for a file that the part
/// still has at the same path, because it is then an earlier copy of the part's
/// file. The result is also `false` for each of these files:
///
/// - A file of the hooks, because it contains the tool's command.
/// - A file whose text is still in the part of any member of the run, or in the
///   agents' source ([`has_source`]), because the user then doesn't lose the
///   text.
// sokf-implements: KIT-30_AC-30
// sokf-implements: KIT-30_AC-37
pub(super) fn is_old_file(
    run: &Run,
    m: &Member,
    now: &Now,
    name: &str,
    copy: &PartCopy,
    what: &What,
    path: &Path,
) -> bool {
    let What::File(rel) = what else {
        return false;
    };
    if !path.exists() || name == Item::Hooks.as_str() {
        return false;
    }
    let is_old = || !has_file(m, name, rel) && is_of_an_old_record(run, copy, rel, path);
    // For a file of the agents' source that the library doesn't read, `pieces`
    // has a separate rule, whoever wrote the file.
    let is_unread = || now.unread_agents.contains(&real(path));
    if (is_unread() || !run.can_be_the_users(&copy.location, rel)) && !is_old() {
        return false;
    }
    let text = read_text(path).ok().flatten();
    text.is_none_or(|text| !has_source(run, name, rel, &text))
}

/// Whether `text`, the text of the file `rel` of the part `name`, is the text of
/// a file of that part of any member of `run`, or of an agent in the agents'
/// source. Two members can have one file through a link, and each can give the
/// file another form. The part's own file `rel` counts as having the text when
/// both mean the same, such as after a formatter changed the blank lines.
// sokf-implements: KIT-30_AC-41
fn has_source(run: &Run, name: &str, rel: &str, text: &str) -> bool {
    let parts = run.members.iter().filter_map(|m| m.profile.part(name));
    let mut files: Vec<&(String, String)> = Vec::new();
    for part in parts {
        if let Kind::Files { files: own, .. } = &part.kind {
            files.extend(own);
        }
    }
    let mut own = files.iter().filter(|(own, _)| own == rel);
    let text_of = normalise(text);
    own.any(|(_, t)| same_text(rel, t, text))
        || files.iter().any(|(_, t)| normalise(t) == text_of)
        || run.repeats_an_agent(text)
}

/// Whether only a version up to 0.7.1 recorded the file `rel` of `copy`, at
/// `path`. Such a version also recorded a file of the user's that already had
/// the text that the version would write. The file counts as recorded by such a
/// version when it is in [`PartCopy::older`] of `copy`, or of a copy in any
/// table that lists the file with the value of its present text, because such a
/// version can have run for only one of several harnesses that share the file.
/// The result is `false` when a table of a later version lists the file with
/// the value of its present text, because [`Run::can_be_the_users`] then
/// decides. A file in [`PartCopy::older`] doesn't count as listed by that
/// table.
// sokf-implements: KIT-30_AC-30
// sokf-implements: KIT-7_AC-12
fn is_of_an_old_record(run: &Run, copy: &PartCopy, rel: &str, path: &Path) -> bool {
    let is_older = copy.older.contains(rel);
    let Some(text) = read_text(path).ok().flatten() else {
        return is_older;
    };
    let place = real(path);
    // Whether any copy lists the file with the value of `text`: in its `older`
    // files when the argument is `true`, else among its other files.
    let is_listed = |older: bool| {
        let mut there = run.files_listed_at(&place);
        there.any(|f| f.is_older == older && f.has(&text))
    };
    (is_older || is_listed(true)) && !is_listed(false)
}

/// Whether the file part `name` of `m` now has a file at the path `rel` in the
/// part. `false` when `m` has no such file part.
fn has_file(m: &Member, name: &str, rel: &str) -> bool {
    match m.profile.part(name).map(|p| &p.kind) {
        Some(Kind::Files { files, .. }) => files.iter().any(|(own, _)| own == rel),
        _ => false,
    }
}

/// The directory of the skill that has the file `what` of the part `name`
/// ([`skill_of`]). `None` for a piece of another kind.
fn dir_of<'a>(name: &str, what: &'a What) -> Option<&'a str> {
    match what {
        What::File(rel) => skill_of(name, rel),
        _ => None,
    }
}

/// The directory of the skill that has the file `rel` of the part `name`.
/// `None` when the part isn't the skills, because a directory in any other part
/// can also contain unrelated files.
fn skill_of<'a>(name: &str, rel: &'a str) -> Option<&'a str> {
    let (dir, _) = rel.split_once('/')?;
    (name == Item::Skills.as_str()).then_some(dir)
}

/// Gives [`Fate::Old`] to each file of `pieces` that is in the same skill
/// ([`dir_of`]) as a file with that fate, and is [`Fate::Clean`],
/// [`Fate::Changed`], or [`Fate::Held`]. When a skill is the user's, all its
/// files are, even one whose text another skill also contains, such as a
/// license. Leaves out each file that the part `name` of `m` still has at the
/// same path.
// sokf-implements: KIT-30_AC-30
// sokf-implements: KIT-30_AC-37
pub(super) fn keep_whole(m: &Member, name: &str, pieces: &mut [Piece]) {
    let old = pieces.iter().filter(|p| p.fate == Fate::Old);
    let dirs: Vec<String> = old
        .filter_map(|p| dir_of(name, &p.what).map(str::to_string))
        .collect();
    for piece in pieces {
        let is_in = dir_of(name, &piece.what).is_some_and(|d| dirs.iter().any(|o| o == d));
        let is_dropped = matches!(&piece.what, What::File(rel) if !has_file(m, name, rel));
        if is_in && is_dropped && matches!(piece.fate, Fate::Clean | Fate::Changed | Fate::Held) {
            piece.fate = Fate::Old;
        }
    }
}

/// The recorded copies, for every member of `run`, that contain a file that stays
/// because the record is of a version up to 0.7.1 ([`is_of_an_old_record`]).
/// `shared` are the shared parts of `run`. Leaves out each part that the user
/// declined.
fn with_old_files(run: &Run, shared: &BTreeMap<(usize, String), Covered>) -> Vec<Leftover> {
    let now = Now::of(run, shared);
    let mut out = Vec::new();
    for (i, m) in run.members.iter().enumerate() {
        let recorded = run.record.harnesses.get(&m.table).into_iter().flatten();
        for (name, value) in recorded.filter(|(name, _)| !m.refused.contains(name)) {
            for copy in copies_of(run, m, name, value) {
                out.push(Leftover {
                    member: i,
                    part: name.clone(),
                    declared: m.profile.part(name).is_some(),
                    here: false,
                    forced: false,
                    pieces: pieces(run, m, &now, name, &copy, false),
                    copy,
                });
            }
        }
    }
    // Keeps only the copies with a file that only a version up to 0.7.1
    // recorded. For any other file that can be the user's, the record still
    // shows this to a later run.
    let is_old = |l: &Leftover, p: &Piece| match &p.what {
        What::File(rel) => {
            p.fate == Fate::Old && is_of_an_old_record(run, &l.copy, rel, &l.path(run, p))
        }
        _ => false,
    };
    out.retain(|l| l.pieces.iter().any(|p| is_old(l, p)));
    out
}

/// Removes from `record` the files that stay because the stored record is of a
/// version up to 0.7.1, in each table that an uninstall wrote in the form of the
/// present version. Otherwise, the next run would treat such a file as one that
/// the library wrote. Returns the warnings about the files, because no later run
/// can give them. `run` is the run of the harnesses that remain, and `shared`
/// are its shared parts.
// sokf-implements: KIT-30_AC-30
pub(in crate::harness) fn forget_old_files(
    run: &Run,
    shared: &BTreeMap<(usize, String), Covered>,
    record: &mut Record,
) -> Vec<String> {
    let mut out = Vec::new();
    for l in with_old_files(run, shared) {
        let m = &run.members[l.member];
        if record.written(&m.table, &l.part).is_some() {
            l.forget_old_files(run, record);
            out.extend(l.old_file_warnings(m.harness.id()));
        }
    }
    out
}

/// The files of one file part that an uninstall leaves, or that no later
/// uninstall removes, by their paths in the part.
#[derive(Debug, Default)]
pub(in crate::harness) struct KeptFiles(BTreeSet<String>);

impl KeptFiles {
    pub(in crate::harness) fn has(&self, rel: &str) -> bool {
        self.0.contains(rel)
    }

    pub(in crate::harness) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The path of each skill with one of the files, and of each other file, in
    /// the form that a warning about the part `e` shows.
    fn places(&self, e: &Examined<'_>) -> Vec<String> {
        let files = self.0.iter();
        let places = files.map(|rel| skill_of(e.part.name(), rel).unwrap_or(rel));
        let places: BTreeSet<&str> = places.collect();
        let shown = |place| one_line(&format!("{}/{place}", e.path));
        places.into_iter().map(shown).collect()
    }

    /// The warnings about the files, which are files of the part `e` of
    /// `harness` that can be the user's: one for each skill, and one for each
    /// other file.
    // sokf-implements: KIT-22_AC-30
    pub(in crate::harness) fn warnings(&self, harness: &str, e: &Examined<'_>) -> Vec<String> {
        let part = e.part.name();
        let text = |place| {
            format!(
                "{harness}: {place} ({part}) is left: it has a text that isn't in your sources, and the record doesn't show that the tool created it, so it might be your own; delete it by hand if you don't need it"
            )
        };
        self.places(e).into_iter().map(text).collect()
    }

    /// The warnings about the files, which are files of the edited part `e` of
    /// `harness` that no later uninstall removes, because the present uninstall
    /// takes the harness out of the record: one for each skill, and one for each
    /// other file.
    // sokf-implements: KIT-22_AC-31
    pub(in crate::harness) fn forgotten_warnings(
        &self,
        harness: &str,
        e: &Examined<'_>,
    ) -> Vec<String> {
        let part = e.part.name();
        let text = |place| {
            format!(
                "{harness}: {place} ({part}) is left: it has a text that isn't in your sources, and no later uninstall removes it, not even with --force; delete it by hand if you don't need it"
            )
        };
        self.places(e).into_iter().map(text).collect()
    }
}

/// The files in [`removable_files`] whose text the sources don't have
/// ([`has_source`]), or that the library can't read as text.
fn only_copies<'a>(run: &Run, plan: &Plan, e: &'a Examined<'_>, common: &Common) -> Vec<&'a str> {
    let is_lost = |rel: &&str| {
        let text = read_text(&run.file(&e.path, rel)).ok().flatten();
        text.is_none_or(|text| !has_source(run, e.part.name(), rel, &text))
    };
    removable_files(run, plan, e, common)
        .into_iter()
        .filter(is_lost)
        .collect()
}

/// The files of the part `e` that an uninstall with `plan` would remove if it
/// left none for the user. The result leaves out the source files, those in
/// [`Examined::behind`], and those in `common`. It is empty for the hooks, whose
/// files belong to the tool.
fn removable_files<'a>(
    run: &Run,
    plan: &Plan,
    e: &'a Examined<'_>,
    common: &Common,
) -> Vec<&'a str> {
    let Kind::Files { files, .. } = &e.part.kind else {
        return Vec::new();
    };
    if e.part.name() == Item::Hooks.as_str() {
        return Vec::new();
    }
    let goes = |rel: &&str| {
        let path = run.file(&e.path, rel);
        let stays = common.has_file(rel) || e.behind.iter().any(|b| b == rel);
        !stays && path.exists() && !plan.is_source_file(&path)
    };
    let all = files.iter().map(|(rel, _)| rel.as_str());
    all.filter(goes).collect()
}

/// The files of the part `e` that an uninstall with `plan` leaves even when it
/// removes the rest of the part. A file stays when the sources don't have its
/// text ([`only_copies`]) and it can be the user's, either by the record
/// ([`Run::can_be_the_users`]) or whatever the record lists
/// ([`Run::is_unproven_file`]). When such a file of a skill stays, or a leftover
/// of the skill in `left` with the fate [`Fate::Old`], the skill's other files
/// stay too.
// sokf-implements: KIT-22_AC-30
pub(in crate::harness) fn kept_files(
    run: &Run,
    plan: &Plan,
    e: &Examined<'_>,
    left: &Leftovers,
    common: &Common,
) -> KeptFiles {
    let mut kept = only_copies(run, plan, e, common);
    let part = e.part.name();
    kept.retain(|rel| {
        run.can_be_the_users(&e.path, rel) || run.is_unproven_file(part, &e.path, rel)
    });
    let here = left.of(e.member, part).filter(|l| l.here);
    let old = here.flat_map(|l| l.pieces.iter().filter(|p| p.fate == Fate::Old));
    let skills = kept.iter().filter_map(|rel| skill_of(part, rel));
    let skills: BTreeSet<&str> = skills
        .chain(old.filter_map(|p| dir_of(part, &p.what)))
        .collect();
    let is_kept = |rel: &&str| skill_of(part, rel).is_some_and(|skill| skills.contains(skill));
    let whole = removable_files(run, plan, e, common);
    kept.extend(whole.into_iter().filter(is_kept));
    KeptFiles(kept.into_iter().map(str::to_string).collect())
}

/// The files of the edited part `e`, other than those in `kept` and `common`,
/// that no later uninstall removes, after the uninstall with `plan` leaves the
/// part. These are the files whose text the sources don't have
/// ([`only_copies`]), because no record then shows that the library wrote them.
/// `kept` contains the files that can be the user's, with the rest of their
/// skills.
// sokf-implements: KIT-22_AC-31
pub(in crate::harness) fn forgotten_files(
    run: &Run,
    plan: &Plan,
    e: &Examined<'_>,
    kept: &KeptFiles,
    common: &Common,
) -> KeptFiles {
    let files = only_copies(run, plan, e, common);
    let other = files.into_iter().filter(|rel| !kept.has(rel));
    KeptFiles(other.map(str::to_string).collect())
}

impl Leftovers {
    /// Takes out the leftovers of the part `e` in each skill of which `kept`
    /// has a file. The whole skill then stays, and the warning about `kept`
    /// gives it.
    // sokf-implements: KIT-22_AC-30
    pub(in crate::harness) fn keep(&mut self, e: &Examined<'_>, kept: &KeptFiles) {
        let part = e.part.name();
        let skills = kept.0.iter().filter_map(|rel| skill_of(part, rel));
        let skills: Vec<&str> = skills.collect();
        for l in &mut self.list {
            if l.member == e.member && l.part == part && l.here {
                l.pieces
                    .retain(|p| dir_of(part, &p.what).is_none_or(|dir| !skills.contains(&dir)));
            }
        }
    }

    /// Removes from the tables of the named harnesses in `record` the files that
    /// stay because they can be the user's ([`Fate::Old`]), even where the run
    /// otherwise keeps the recorded value of the part, such as for an edited
    /// part.
    // sokf-implements: KIT-30_AC-30
    // sokf-implements: KIT-30_AC-37
    pub(in crate::harness) fn forget_old_files(&self, run: &Run, record: &mut Record) {
        for l in self.list.iter().filter(|l| l.has(Fate::Old)) {
            l.forget_old_files(run, record);
        }
    }
}

impl Leftover {
    /// Removes the files with the fate [`Fate::Old`] from the harness's table in
    /// `record`.
    fn forget_old_files(&self, run: &Run, record: &mut Record) {
        let (table, name) = (&run.members[self.member].table, self.part.as_str());
        let old = self.pieces.iter().filter(|p| p.fate == Fate::Old);
        let old: Vec<What> = old.map(|p| p.what.clone()).collect();
        // Removes the old files from `value`, and returns whether it still lists
        // anything.
        let take = |value: &mut Recorded| match value {
            Recorded::Files(files) => {
                files.retain(|rel, _| !old.contains(&What::File(rel.clone())));
                !files.is_empty()
            }
            Recorded::One(_) => true,
        };
        if let Some(written) = record.written(table, name) {
            let mut copies: Vec<PartCopy> = written.copies().cloned().collect();
            copies.retain_mut(|c| {
                !run.same_place(&c.location, &self.copy.location) || take(&mut c.value)
            });
            record.replace(table, name, copies);
            record.drop_forgotten(table, name, |location, rel| {
                run.same_place(location, &self.copy.location)
                    && old.contains(&What::File(rel.to_string()))
            });
        } else if let Some(mut value) = record.value(table, name).cloned() {
            if take(&mut value) {
                record.put_value(table, name, value);
            } else {
                record.forget(table, name);
            }
        }
    }

    /// The warnings about the files of a part of `harness` that stay because
    /// they can be the user's ([`is_old_file`]). When all the recorded files of
    /// a skill stay, one warning gives the skill's directory. Otherwise, each
    /// file gets a warning.
    // sokf-implements: KIT-30_AC-30
    // sokf-implements: KIT-30_AC-37
    pub(super) fn old_file_warnings(&self, harness: &str) -> Vec<String> {
        let mut places: Vec<String> = Vec::new();
        for piece in self.pieces.iter().filter(|p| p.fate == Fate::Old) {
            let whole = dir_of(&self.part, &piece.what).filter(|own| {
                let mut there = self.pieces.iter().filter(|p| p.fate != Fate::Gone);
                there.all(|p| p.fate == Fate::Old || dir_of(&self.part, &p.what) != Some(own))
            });
            let place = match whole {
                Some(dir) => format!("{}/{dir}", self.copy.location),
                None => self.place(piece),
            };
            if !places.contains(&place) {
                places.push(place);
            }
        }
        let part = &self.part;
        places
            .iter()
            .map(|place| {
                format!(
                    "{harness}: {} ({part}) is left, even with --force: the tool no longer writes it, but the record doesn't show that the tool created it, so it might be your own; delete it by hand if you don't need it",
                    one_line(place)
                )
            })
            .collect()
    }
}

impl Run {
    /// Whether `value`, the value of the instructions in `table`, is that of
    /// a block and not of the entries of a merge part. The library records a
    /// block by its meaning, and entries by the hash of their bytes. A value
    /// in the form of version 0.4 or earlier doesn't say which it is, but a
    /// harness with a choice of files for its block had a block.
    pub(in crate::harness) fn is_of_a_block(&self, table: &str, value: &Recorded) -> bool {
        let Recorded::One(value) = value else {
            return false;
        };
        match value.parse::<Fingerprint>() {
            Ok(print) => print.method() != "bytes",
            Err(_) => !self.earlier(table).is_empty(),
        }
    }

    /// The tool's block in the file at `location`, and the value to compare it
    /// with. This is `value`, which a version up to 0.7.1 recorded for a block.
    /// When the library can't read `value`, and the block is the text that the
    /// tool now gives its harnesses, it is the value of that text. `None` when
    /// the file has no block of the tool.
    pub(in crate::harness) fn old_block_at(
        &self,
        location: &str,
        value: &Recorded,
    ) -> Option<(Found, Recorded)> {
        let text = read_text(&self.cx.path(location)).ok().flatten()?;
        let found = |text| Found::Block {
            file: location.to_string(),
            text,
        };
        let block = found(self.markers.find(&text)?);
        let is_unreadable = matches!(value, Recorded::One(v) if v.parse::<Fingerprint>().is_err());
        let own = self.instructions.as_deref().filter(|_| is_unreadable);
        let own = own.map(|text| hash(&found(Markers::body(text))));
        let own = own.filter(|own| holds(own, &block));
        Some((block, own.unwrap_or_else(|| value.clone())))
    }
}

/// The copies of the tool's block that the library assumes for `value`, the
/// value of the part `name` in `table`, when the harness of the table could
/// choose among several files for the block: a copy in each of those files
/// whose block matches the value. When none matches, someone changed the block,
/// or another harness's install replaced it, and the result is one copy in the
/// first file with a block of the tool.
// sokf-implements: KIT-30_AC-11
pub(super) fn old_blocks(run: &Run, table: &str, name: &str, value: &Recorded) -> Vec<PartCopy> {
    if name != Item::Instructions.as_str() || !run.is_of_a_block(table, value) {
        return Vec::new();
    }
    let found: Vec<(bool, PartCopy)> = run
        .earlier(table)
        .iter()
        .filter_map(|at| {
            let (block, value) = run.old_block_at(at, value)?;
            let copy = PartCopy {
                kind: CopyKind::Region,
                location: at.clone(),
                value,
                entries: Vec::new(),
                places: BTreeMap::new(),
                older: BTreeSet::new(),
                wrote: BTreeMap::new(),
                found: BTreeSet::new(),
            };
            Some((holds(&copy.value, &block), copy))
        })
        .collect();
    let any = found.iter().any(|(ours, _)| *ours);
    let all = found.into_iter();
    if any {
        all.filter(|(ours, _)| *ours).map(|(_, c)| c).collect()
    } else {
        all.take(1).map(|(_, c)| c).collect()
    }
}
