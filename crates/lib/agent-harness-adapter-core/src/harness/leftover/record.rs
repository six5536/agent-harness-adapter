//! What the record keeps after a run: the parts that the run wrote or found
//! current, and the leftovers that stay, but not those that the run removed.

use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::{Fate, For, Leftover, Leftovers, Piece, What, copies, copies_of};
use crate::{
    fs::real,
    harness::{
        Part, Profile, State,
        behind_link::{WHOLE, has_places},
        examine::Examined,
        found::FilePlaces,
        install::{Covered, Member, Run},
        merge::{Doc, Entry},
        part::Kind,
        planning::existing_text,
        record::{CopyKind, PartCopy, Record, Recorded, Written},
        state::{Found, holds},
        write::Plan,
    },
};

impl Leftover {
    /// The copy with only the leftover pieces that stay after a run, or
    /// `None` when none does. With `used`, the copy also has the pieces that
    /// a harness still uses.
    fn kept(&self, used: bool) -> Option<PartCopy> {
        self.staying(self.forced, used)
    }

    /// [`kept`](Leftover::kept) for a run that forces the part, or, without
    /// `forced`, for one that doesn't.
    fn staying(&self, forced: bool, used: bool) -> Option<PartCopy> {
        let stays = |p: &Piece| match p.fate {
            Fate::Held | Fate::OnlyText | Fate::Unread => true,
            Fate::Changed | Fate::Needed => !forced,
            Fate::Used => used,
            Fate::Gone | Fate::Clean | Fate::Outside(_) | Fate::Behind | Fate::Old => false,
        };
        self.only(stays)
    }

    /// The copy with only the pieces that stay because another harness needs
    /// them, or `None` when none does.
    pub(super) fn held(&self) -> Option<PartCopy> {
        self.only(|p| p.fate == Fate::Held)
    }

    /// The copy with only the pieces for which `stays` is true, or `None` when
    /// there are none.
    fn only(&self, stays: impl Fn(&Piece) -> bool) -> Option<PartCopy> {
        let kept: Vec<&Piece> = self.pieces.iter().filter(|p| stays(p)).collect();
        if kept.is_empty() {
            return None;
        }
        let mut copy = self.copy.clone();
        if let Recorded::Files(files) = &mut copy.value {
            files.retain(|rel, _| {
                kept.iter()
                    .any(|p| matches!(&p.what, What::File(r) if r == rel))
            });
        }
        copy.entries.retain(|e| {
            kept.iter()
                .any(|p| matches!(&p.what, What::Entry(k) if k == e))
        });
        Some(copy)
    }
}

impl Leftovers {
    /// What [`Leftover::kept`] gives for each recorded copy of the part
    /// `name` of `member`: with `here`, for the copies at the part's place,
    /// and else for those at other places.
    fn kept(&self, member: usize, name: &str, here: bool, used: bool) -> Vec<PartCopy> {
        self.of(member, name)
            .filter(|l| l.here == here)
            .filter_map(|l| l.kept(used))
            .collect()
    }

    /// Records the part `name` of `member`, with its leftovers that stay.
    /// `written` is the copy that the run wrote or found current, or `None`
    /// for a part that the harness doesn't write.
    pub(in crate::harness) fn record(
        &self,
        run: &Run,
        record: &mut Record,
        member: usize,
        name: &str,
        written: Option<PartCopy>,
    ) {
        let table = &run.members[member].table;
        let mut copies = Vec::new();
        if let Some(mut copy) = written {
            for kept in self.kept(member, name, true, false) {
                run.join(name, &mut copy, kept);
            }
            copies.push(copy);
        }
        copies.extend(self.kept(member, name, false, false));
        record.put(table, name, copies);
    }

    /// Updates `record` for `e`'s part, which someone edited and the run left
    /// as found: takes out each leftover that the run removed or that is no
    /// longer there, and keeps the rest. A value that a version up to 0.7.1 or
    /// [`Record::renew`] recorded after the copies stays too, because without
    /// it a later run could treat the tool's content as the user's.
    pub(in crate::harness) fn record_edited(
        &self,
        run: &Run,
        record: &mut Record,
        e: &Examined<'_>,
    ) {
        let (member, name) = (e.member, e.part.name());
        let table = &run.members[member].table;
        let mut here = self.kept(member, name, true, true);
        if run.is_in_servers_source(e.part) {
            // Every server in the source is the user's, so each one gets the
            // mark of the user's entries.
            for copy in &mut here {
                run.renew_places(name, copy);
            }
        }
        let others = self.kept(member, name, false, false);
        let last = run.record.written(table, name).map(|w| w.copy.clone());
        let value = run.record.value(table, name);
        if last.is_none() && value.is_some() {
            // A record of a version up to 0.7.1 lists no pieces other than
            // the files of a file part.
            if let Some(copy) = here.into_iter().find(|c| c.kind == CopyKind::Files) {
                record.put_value(table, name, copy.value);
            }
            return;
        }
        let is_last = |c: &PartCopy| last.as_ref().is_some_and(|l| l.location == c.location);
        match here.into_iter().next() {
            Some(copy) if is_last(&copy) => record.change(table, name, |w| {
                w.copy.entries = copy.entries;
                w.copy.places = copy.places;
                w.copy.value = match copy.value {
                    files @ Recorded::Files(_) => files,
                    Recorded::One(_) => w.copy.value.clone(),
                };
                w.earlier = others;
            }),
            here => {
                let copies = here.into_iter().chain(others).collect();
                record.replace(table, name, copies);
            }
        }
    }

    /// Records each piece that a harness still writes, when the run took the
    /// piece out of the named harnesses' tables and no table still lists it.
    /// The piece goes into the table of a harness that writes it, or else of
    /// one whose shared part is at the same place. Without this, the record
    /// wouldn't show that the piece is the tool's, because the table of the
    /// harness that writes it doesn't list what another harness's install
    /// wrote. `shared` are the run's shared parts. A harness that a run of the
    /// kind `whose` leaves without a table gets no piece. Neither does a part
    /// that a version up to 0.7.1 recorded, because its record doesn't give the
    /// part's place. Such a part counts as listing what [`copies`] assumes for
    /// it.
    ///
    /// Also records a block with the only text of the source of the
    /// instructions ([`Fate::OnlyText`]), which no harness writes, when no
    /// table still lists it. The block goes into the table of the first harness
    /// that keeps a table and for which the user didn't decline the part. A
    /// later run then still warns about the block, and removes it after the
    /// source gets other text. When that table has only a value from a version
    /// up to 0.7.1 for the part, the run also records the copies that
    /// [`copies_of`] assumes for the value, because the library assumes them
    /// only while the table lists no copy.
    ///
    /// Also records what an uninstall leaves of a declined part because another
    /// harness needs it. The table of that harness gets it, so that the
    /// harness's next install, which writes the harness's own copy, removes it.
    ///
    /// A table can list a block with a value other than that of the block in
    /// the file, when the tool wrote the block of a named harness over the
    /// block of the table's harness. When no table has the value of the block
    /// in the file, the run records that value for a harness that writes its
    /// own block there, so that the harness's next install finds the block
    /// stale, not edited. `plan` gives the files as they are after the run.
    pub(in crate::harness) fn hand_over(
        &self,
        run: &Run,
        shared: &BTreeMap<(usize, String), Covered>,
        whose: For,
        plan: &Plan,
        record: &mut Record,
    ) {
        // Each part that the user didn't decline, of the harnesses that keep
        // a table, with whether the part is shared and the table's name. The
        // parts that a harness writes come before the shared ones.
        let mut users: Vec<(bool, &str, &Part)> = Vec::new();
        for (i, m) in run.members.iter().enumerate() {
            let stays = whose == For::Install || !m.named;
            for part in m.profile.parts().iter().filter(|_| stays) {
                if !m.refused.iter().any(|r| r == part.name()) {
                    let reads = shared.contains_key(&(i, part.name().to_string()));
                    users.push((reads, &m.table, part));
                }
            }
        }
        for there in &run.elsewhere {
            for part in there.profile.iter().flat_map(Profile::parts) {
                if !there.declined.iter().any(|d| d == part.name()) {
                    users.push((false, &there.table, part));
                }
            }
        }
        users.sort_by_key(|(reads, ..)| *reads);
        let writers: Vec<(&str, &Part)> = users
            .iter()
            .filter(|(reads, _, part)| !reads && matches!(part.kind, Kind::Region { .. }))
            .map(|(_, table, part)| (*table, *part))
            .collect();
        let mut assumed: Vec<PartCopy> = Vec::new();
        users.retain(|(_, table, part)| {
            let old = record.written(table, part.name()).is_none();
            let value = record.value(table, part.name()).filter(|_| old);
            if let Some(value) = value {
                assumed.extend(copies(run, table, part.name(), value, Some(part)));
            }
            value.is_none()
        });
        let sources: Vec<PathBuf> = run.source_paths.iter().map(|p| real(p)).collect();
        let written = record.all_written().flat_map(Written::copies);
        let mut listed = FilePlaces::of(run, written.chain(&assumed));
        let files = FilesOfUsers::default();
        if whose == For::Uninstall {
            self.hand_over_held(run, record, &mut listed);
        }
        // The harness that uses an external part has its value in its own table.
        let is_external = |l: &&Leftover| l.copy.kind == CopyKind::External;
        for l in self.list.iter().filter(|l| !is_external(l)) {
            let stays = |p: &&Piece| matches!(p.fate, Fate::Used | Fate::OnlyText);
            for piece in l.pieces.iter().filter(stays) {
                let path = real(&l.path(run, piece));
                // An entry that was in the file before the tool belongs to the
                // user, and so do a file in a source and an entry that the
                // library reads there.
                let of_the_user = match &piece.what {
                    What::File(_) => sources.iter().any(|s| path.starts_with(s)),
                    What::Entry(e) => e.found || run.is_read_entry(e, &path),
                    What::Block | What::External => false,
                };
                let is_listed = match piece.what {
                    What::File(_) => listed.has(run, &path),
                    _ => record
                        .all_written()
                        .flat_map(Written::copies)
                        .chain(&assumed)
                        .any(|c| lists(run, c, &l.part, &piece.what, &path)),
                };
                if is_listed && piece.what == What::Block {
                    let writer = writers
                        .iter()
                        .find(|(_, part)| run.same_place(&part.location(), &l.copy.location));
                    if let Some((table, part)) = writer
                        && is_block_of(run, plan, &l.copy.location, &l.copy.value)
                        && !is_vouched(run, plan, record, &assumed, &path)
                    {
                        record.renew(table, part.name(), l.copy.value.clone());
                    }
                }
                if of_the_user || is_listed {
                    continue;
                }
                // No harness writes this block, so any harness's table can list
                // it. Without a table that lists it, a later run wouldn't warn
                // about the block, or remove it after the source gets other
                // text.
                if piece.fate == Fate::OnlyText {
                    let heir = run.members.iter().find(|m| {
                        (whose == For::Install || !m.named) && !m.refused.contains(&l.part)
                    });
                    if let Some(m) = heir {
                        let (to, copy) = ((m.table.as_str(), Some(m)), l.copy.clone());
                        add_to_table(run, record, to, copy, &l.part, &mut listed);
                    }
                    continue;
                }
                // A file or an MCP server that this table doesn't list at the
                // place to which its path leads now can be the user's.
                let rel = match &piece.what {
                    What::File(rel) => rel,
                    _ => WHOLE,
                };
                if has_places(&l.part, l.copy.kind) && !run.is_listed(&l.copy, rel, &path) {
                    continue;
                }
                let mut user = users.iter().enumerate();
                let user = user.find_map(|(k, (_, table, part))| {
                    let own = || files.at(run, &users, k, &path).map(str::to_string);
                    let copy = copy_of(run, part, &piece.what, (&path, &own), &l.copy, plan)?;
                    Some((*table, part.name(), copy))
                });
                if let Some((table, name, copy)) = user {
                    add_copies(run, record, (table, name), vec![copy], &mut listed);
                }
            }
        }
    }

    /// Records each leftover that stays because another harness needs it in the
    /// table of that harness.
    fn hand_over_held(&self, run: &Run, record: &mut Record, listed: &mut FilePlaces) {
        for l in &self.list {
            if let (Some(holder), Some(copy)) = (&l.holder, l.held()) {
                let m = run.members.iter().find(|m| m.table == holder.table);
                add_to_table(run, record, (&holder.table, m), copy, &l.part, listed);
            }
        }
    }

    /// Takes each removed piece out of every table of `record` other than
    /// those of the named harnesses, because the table of another harness,
    /// or one for another folder, can list the same place. Leaves a file in
    /// these tables when the run removes only a link to it, because the other
    /// harness's own link to that file stays.
    pub(in crate::harness) fn forget(&self, run: &Run, record: &mut Record) {
        let gone: Vec<(&What, PathBuf)> = self
            .list
            .iter()
            .flat_map(|l| {
                let goes = l.pieces.iter().filter(|p| l.goes(p));
                let deleted = goes.filter(|p| !l.is_unowned_link(run, p));
                deleted.map(|p| (&p.what, real(&l.path(run, p))))
            })
            .collect();
        if gone.is_empty() {
            return;
        }
        let is_gone = |what: &What, path: &Path| {
            let path = real(path);
            gone.iter().any(|(w, p)| {
                *p == path
                    && match (w, what) {
                        (What::Entry(a), What::Entry(b)) => a.same_place(b),
                        (What::File(_), What::File(_)) | (What::Block, What::Block) => true,
                        _ => false,
                    }
            })
        };
        let named: Vec<&str> = run
            .members
            .iter()
            .filter(|m| m.named)
            .map(|m| m.table.as_str())
            .collect();
        let parts: Vec<(String, String)> = record
            .harnesses
            .iter()
            .filter(|(table, _)| !named.contains(&table.as_str()))
            .flat_map(|(table, parts)| parts.keys().map(|p| (table.clone(), p.clone())))
            .collect();
        for (table, part) in parts {
            let Some(written) = record.written(&table, &part) else {
                continue;
            };
            let mut copies: Vec<PartCopy> = Vec::new();
            for copy in written.copies() {
                let at = run.cx.path(&copy.location);
                let mut left = copy.clone();
                if let Recorded::Files(files) = &mut left.value {
                    files.retain(|rel, _| !is_gone(&What::File(rel.clone()), &at.join(rel)));
                }
                left.entries
                    .retain(|e| !is_gone(&What::Entry(e.clone()), &at));
                let empty = match (&left.value, left.kind) {
                    (Recorded::Files(files), _) => files.is_empty(),
                    (_, CopyKind::Merge) => left.entries.is_empty(),
                    (_, CopyKind::Region) => is_gone(&What::Block, &at),
                    _ => false,
                };
                if !empty || (left == *copy && left.kind != CopyKind::Region) {
                    copies.push(left);
                }
            }
            if copies.first().map(|c| &c.location) == Some(&written.copy.location) {
                record.change(&table, &part, |w| {
                    w.copy = copies.remove(0);
                    w.earlier = copies;
                });
            } else {
                record.put(&table, &part, copies);
            }
        }
    }
}

/// The files of the parts to which [`Leftovers::hand_over`] can give a file. For
/// each part, in the order of the `users` of [`FilesOfUsers::at`], a map gives
/// the path, in the part, of the first file at each place. The maps are built at
/// the first use, because an install usually hands over no file.
#[derive(Default)]
struct FilesOfUsers<'a>(OnceCell<Vec<BTreeMap<PathBuf, &'a str>>>);

impl<'a> FilesOfUsers<'a> {
    /// The path, in the part of `users[k]`, of the part's first file at `place`,
    /// a path with every link resolved.
    fn at(
        &self,
        run: &Run,
        users: &[(bool, &str, &'a Part)],
        k: usize,
        place: &Path,
    ) -> Option<&'a str> {
        let all = self.0.get_or_init(|| {
            let parts = users.iter().map(|(_, _, part)| *part);
            parts.map(|part| files_by_place(run, part)).collect()
        });
        all[k].get(place).copied()
    }
}

/// The path, in `part`, of the first file at each place. Empty when `part` isn't
/// a file part.
fn files_by_place<'a>(run: &Run, part: &'a Part) -> BTreeMap<PathBuf, &'a str> {
    let mut out = BTreeMap::new();
    if let Kind::Files { files, .. } = &part.kind {
        let at = run.cx.path(&part.location());
        for (rel, _) in files {
            out.entry(real(&at.join(rel))).or_insert(rel.as_str());
        }
    }
    out
}

/// Adds `copy`, a copy of `part` that no harness writes, to `table`, the table of
/// `member`, or, when `member` is `None`, of a harness in a folder not in use.
/// When the table has only a value for the part, it also gets the copies that
/// the library assumes for that value, so that a later run still finds them.
fn add_to_table(
    run: &Run,
    record: &mut Record,
    (table, member): (&str, Option<&Member>),
    copy: PartCopy,
    part: &str,
    listed: &mut FilePlaces,
) {
    let old = record.written(table, part).is_none();
    let value = record.value(table, part).filter(|_| old);
    let assumed = member.zip(value).map(|(m, v)| copies_of(run, m, part, v));
    let mut copies = assumed.unwrap_or_default();
    copies.push(copy);
    add_copies(run, record, (table, part), copies, listed);
}

/// Adds `copies` to those that `record` lists for `part` in `table`, and the
/// places of their files to `listed`.
fn add_copies(
    run: &Run,
    record: &mut Record,
    (table, part): (&str, &str),
    copies: Vec<PartCopy>,
    listed: &mut FilePlaces,
) {
    let of_files = copies.iter().filter_map(|c| match &c.value {
        Recorded::Files(files) => Some(files.keys().cloned()),
        Recorded::One(_) => None,
    });
    let added: BTreeSet<String> = of_files.flatten().collect();
    let written = record.written(table, part).into_iter();
    let before = written.flat_map(Written::copies).cloned();
    let copies = before.chain(copies).collect();
    record.replace(table, part, copies);
    // The record keeps the place that it already has for the same path, so
    // `listed` gets the places from the record, not from the added copies.
    let written = record.written(table, part).into_iter();
    for copy in written.flat_map(Written::copies) {
        if let Recorded::Files(files) = &copy.value {
            listed.add(run, copy, added.iter().filter(|r| files.contains_key(*r)));
        }
    }
}

/// Whether `value` is that of the tool's block in the file at `location`, as
/// `plan` leaves the file.
fn is_block_of(run: &Run, plan: &Plan, location: &str, value: &Recorded) -> bool {
    let text = existing_text(plan, &run.cx.path(location)).ok().flatten();
    let block = text.and_then(|t| run.markers.find(&t));
    block.is_some_and(|text| {
        let file = location.to_string();
        holds(value, &Found::Block { file, text })
    })
}

/// Whether a table of `record`, or a copy of `assumed`, lists the tool's
/// block at `path` with the value of the block that is there after `plan`.
fn is_vouched(run: &Run, plan: &Plan, record: &Record, assumed: &[PartCopy], path: &Path) -> bool {
    let ours = |copy: &PartCopy, value: &Recorded| {
        copy.kind == CopyKind::Region
            && real(&run.cx.path(&copy.location)) == path
            && is_block_of(run, plan, &copy.location, value)
    };
    let tables = record.harnesses.iter();
    let mut parts = tables.flat_map(|(table, parts)| parts.iter().map(move |p| (table, p)));
    assumed.iter().any(|copy| ours(copy, &copy.value))
        || parts.any(|(table, (name, value))| {
            let written = record.written(table, name);
            // For the last copy, the value in the harness's own table counts,
            // because it can be later than the copy's value.
            written.is_some_and(|w| {
                ours(&w.copy, value) || w.earlier.iter().any(|copy| ours(copy, &copy.value))
            })
        })
}

/// Whether `copy` lists the piece `what` of the part `name` at `path`, whose
/// symbolic links are resolved. `false` for a file, because the caller looks up
/// a file in [`FilePlaces`] instead.
fn lists(run: &Run, copy: &PartCopy, name: &str, what: &What, path: &Path) -> bool {
    let at = run.cx.path(&copy.location);
    match (what, &copy.value) {
        (What::Block, _) => copy.kind == CopyKind::Region && real(&at) == path,
        (What::Entry(entry), _) => {
            let is_here = if has_places(name, copy.kind) {
                run.is_listed(copy, WHOLE, path)
            } else {
                real(&at) == path
            };
            is_here && copy.entries.iter().any(|e| e.same_place(entry))
        }
        _ => false,
    }
}

/// The copy of `part` that contains only the piece `what` at `path`, whose
/// symbolic links are resolved. `own` gives the path of the part's file there,
/// relative to the part. The copy has the value of `from`, or, for a file, the
/// value that `from` has for that file. `None` when `part` doesn't write the
/// piece, or when the piece is an ordered rule that the file no longer has after
/// `plan`, because the rule moved or gave way to the user's.
fn copy_of(
    run: &Run,
    part: &Part,
    what: &What,
    (path, own): (&Path, &dyn Fn() -> Option<String>),
    from: &PartCopy,
    plan: &Plan,
) -> Option<PartCopy> {
    let at = run.cx.path(&part.location());
    let mut older = BTreeSet::new();
    let (value, entries) = match (what, &part.kind, &from.value) {
        (What::File(rel), Kind::Files { .. }, Recorded::Files(values)) => {
            let own = own()?;
            let value = values.get(rel)?.clone();
            if from.older.contains(rel) {
                older.insert(own.clone());
            }
            (Recorded::Files([(own, value)].into()), Vec::new())
        }
        (What::Block, Kind::Region { .. }, value) if real(&at) == path => {
            (value.clone(), Vec::new())
        }
        (What::Entry(entry), Kind::Merge { ops, .. }, value) if real(&at) == path => {
            let mut ops = ops.iter().filter(|op| !op.expects_nothing());
            let op = ops.find(|op| Entry::all_of(op).iter().any(|e| e.same_place(entry)))?;
            if op.as_rule().is_some() {
                let text = existing_text(plan, &at).ok().flatten()?;
                entry.find(&Doc::parse(&part.location(), &text).ok()?)?;
            }
            (value.clone(), vec![entry.clone()])
        }
        _ => return None,
    };
    let places = match &value {
        Recorded::Files(files) => {
            let place = |rel: &String| Some((rel.clone(), run.recordable(&part.location(), rel)?));
            files.keys().filter_map(place).collect()
        }
        Recorded::One(_) => run.places(part),
    };
    Some(PartCopy {
        kind: from.kind,
        location: part.location(),
        value,
        entries,
        places,
        older,
        wrote: BTreeMap::new(),
        found: BTreeSet::new(),
    })
}

/// Copies to the table of a named harness, for its shared part `e`, what the
/// record has for the harness that writes the part, so that a later install
/// into either harness finds the part current or stale, not edited. Does so
/// only when the record already has a value for `e`, and both harnesses
/// have the part at the same place. When the writer's table has a value later
/// than its last copy ([`Record::later`]), this harness gets that value too.
/// When the writer's table lists no copy, this harness keeps what stays of
/// the copies that its own table lists at that place, which are in `left`.
/// When there is no copy to record at all, this harness gets the writer's
/// value. If the writer has none, this harness keeps its own value, except that
/// a merge part whose entries its table listed is removed from the table.
/// Nothing is left of those entries, and with only a value in the table, every
/// entry in the file would count as the tool's.
pub(in crate::harness) fn record_shared(
    run: &Run,
    examined: &[Examined<'_>],
    left: &Leftovers,
    e: &Examined<'_>,
    record: &mut Record,
) {
    let (m, name) = (&run.members[e.member], e.part.name());
    let written_here = run.same_place(&e.part.location(), &e.path);
    let Some(own) = run.record.value(&m.table, name) else {
        return;
    };
    if !m.named || !written_here {
        return;
    }
    let writer = examined.iter().find(|w| {
        w.part.name() == name
            && w.state != State::Shared
            && Some(run.members[w.member].harness.id()) == e.by.as_deref()
    });
    let Some(from) = writer.map(|w| run.members[w.member].table.as_str()) else {
        return;
    };
    let old = run.record.written(&m.table, name).is_none();
    let mut copies: Vec<PartCopy> = match record.written(from, name) {
        Some(w) => vec![w.copy.clone()],
        None if old => Vec::new(),
        None => left
            .of(e.member, name)
            .filter(|l| run.same_place(&l.copy.location, &e.path))
            .filter_map(|l| l.staying(false, true))
            .collect(),
    };
    let kept = record.written(&m.table, name).into_iter();
    copies.extend(kept.flat_map(Written::copies).cloned());
    if copies.is_empty() {
        let is_merge = matches!(e.part.kind, Kind::Merge { .. });
        match record.value(from, name).cloned() {
            Some(value) => record.put_value(&m.table, name, value),
            None if is_merge && !old => record.forget(&m.table, name),
            None => record.put_value(&m.table, name, own.clone()),
        }
    } else {
        record.put(&m.table, name, copies);
        if let Some(later) = record.later(from, name).cloned() {
            record.renew(&m.table, name, later);
        }
    }
}
