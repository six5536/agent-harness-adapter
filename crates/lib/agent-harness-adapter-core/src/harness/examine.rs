//! The examination of a run's parts: the state of each part, from the files
//! under the root and from what the record says of the part, before any
//! write.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Result,
    fs::{is_executable, one_line, read_text},
    harness::{
        Part, State,
        behind_link::{WHOLE, has_content, has_places},
        entries::{Merged, Vouching, examine_entries},
        install::{Covered, Run},
        meaning::{self, Remedy, Unusable, Vouch},
        merge::{Doc, Entry, MergeOp},
        one_place::Writers,
        part::Kind,
        record::{CopyKind, PartCopy, Record, Recorded, Written},
        state::{Found, Observed, expected, hash, observe, state},
        write::resolved,
    },
    integration::Item,
};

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
    /// The files of a file part that have the text of another harness's part,
    /// which only a forced install replaces.
    pub(super) other_files: Vec<String>,
    /// The files of a current file part that lack the permission to execute
    /// ([`Run::lacks_permission`]). The result gives such a part as stale.
    pub(super) not_executable: Vec<String>,
    /// The files of an edited part that are behind a link and can be the
    /// user's, from [`Run::behind`]. Only a forced install replaces them.
    pub(super) behind: Vec<String>,
    /// Whether `behind` has every existing file of a file part, and at least
    /// one.
    pub(super) is_behind: bool,
    /// The places to record for the part's files ([`Run::places`]).
    pub(super) places: BTreeMap<String, String>,
    /// The examination of a merge part's entries. Empty for another part.
    pub(super) merged: Merged,
    /// Why the record couldn't vouch for an edited part.
    pub(super) unusable: Option<Unusable>,
}

impl<'a> Examined<'a> {
    /// The examination of the `part` of `member` in a state for which the run
    /// doesn't read the part's files.
    fn unread(member: usize, part: &'a Part, state: State, path: String) -> Self {
        Examined {
            member,
            part,
            path,
            state,
            existed: false,
            by: None,
            in_place: false,
            other_files: Vec::new(),
            not_executable: Vec::new(),
            behind: Vec::new(),
            is_behind: false,
            places: BTreeMap::new(),
            merged: Merged::default(),
            unusable: None,
        }
    }
}

impl Examined<'_> {
    /// The copy to record after the tool's content is at the part's place.
    /// `after` is the text of the part's file then, which only a part with
    /// ordered rules needs ([`Merged::entries_in`]).
    pub(super) fn written_copy(&self, after: Option<&str>) -> PartCopy {
        let after = after.filter(|_| self.merged.has_rules());
        let doc = after.and_then(|text| Doc::parse(&self.path, text).ok());
        PartCopy {
            kind: self.part.kind.copy_kind(),
            location: self.path.clone(),
            value: hash(&expected(self.part)),
            entries: self.merged.entries_in(doc.as_ref()),
            places: self.places.clone(),
            older: BTreeSet::new(),
            wrote: BTreeMap::new(),
            found: BTreeSet::new(),
        }
    }

    /// Whether an uninstall has anything of the tool's to remove. It has
    /// nothing to remove for a merge part whose entries all were in the file
    /// before the tool, or aren't known to be the tool's because the record has
    /// no value for the part. It also has nothing to remove for a file part
    /// whose every existing file is in `behind`.
    pub(super) fn has_own_content(&self) -> bool {
        match self.part.kind {
            Kind::Merge { .. } => self.merged.removed().next().is_some(),
            _ => !self.is_behind,
        }
    }

    /// The part to observe: the part itself, or a merge part whose
    /// operations also find the entries that the tool's earlier version
    /// wrote.
    pub(super) fn observed_part(&self) -> Part {
        match &self.part.kind {
            Kind::Merge { file, .. } => {
                Part::merge(self.part.name(), file, self.merged.write.clone())
            }
            _ => self.part.clone(),
        }
    }
}

impl Run {
    /// Whether the locations `a` and `b` are the same place, with every
    /// symbolic link resolved.
    pub(super) fn same_place(&self, a: &str, b: &str) -> bool {
        a == b || resolved(&self.cx.path(a)) == resolved(&self.cx.path(b))
    }

    /// What `table` of the record says of `part` at `location`. `None` when
    /// it has no value for the part, or when the tool wrote the part in
    /// another place. Leaves out each file and each MCP server that
    /// [`Run::only_listed`] leaves out.
    pub(super) fn vouching_in(&self, table: &str, part: &Part, location: &str) -> Option<Vouching> {
        self.recorded_in(table, part, location)
            .map(|v| self.only_listed(part, location, v))
    }

    /// What [`vouching_in`](Run::vouching_in) gives, with the files and the MCP
    /// servers that it leaves out.
    fn recorded_in(&self, table: &str, part: &Part, location: &str) -> Option<Vouching> {
        let value = self.record.value(table, part.name())?.clone();
        // When the harness has a reference in a settings file, and a version up
        // to 0.7.1 recorded the value of a block for it, that value says
        // nothing of the reference.
        let is_block = matches!(part.kind, Kind::Merge { .. })
            && part.name() == Item::Instructions.as_str()
            && self.is_of_a_block(table, &value);
        let Some(written) = self.record.written(table, part.name()) else {
            return (!is_block).then_some(Vouching { value, copy: None });
        };
        let kind = part.kind.copy_kind();
        let here = |c: &&PartCopy| c.kind == kind && self.same_place(&c.location, location);
        if here(&&written.copy) {
            let copy = written.copy.clone();
            let value = if is_block { copy.value.clone() } else { value };
            let copy = Some(copy);
            return Some(Vouching { value, copy });
        }
        if let Some(copy) = written.earlier.iter().find(here) {
            return Some(Vouching {
                value: copy.value.clone(),
                copy: Some(copy.clone()),
            });
        }
        // When the two values differ, a version up to 0.7.1 wrote the part
        // later, or `Record::renew` recorded another value for it, and the
        // part might be here.
        (written.copy.value != value && !is_block).then_some(Vouching { value, copy: None })
    }

    /// What `table` says of `part`, the block of instructions of another
    /// harness in the file at `location`: the value of a block, recorded in the
    /// table by a version up to 0.7.1, when the install of the table's harness
    /// could have written that block over the other harness's. `None` also
    /// when the file has no block of the tool.
    // sokf-implements: KIT-30_AC-17
    fn old_block_in(&self, table: &str, part: &Part, location: &str) -> Option<Vouching> {
        let name = part.name();
        if name != Item::Instructions.as_str() || !matches!(part.kind, Kind::Region { .. }) {
            return None;
        }
        let value = match self.record.written(table, name) {
            Some(_) => self.record.later(table, name)?,
            None => self.record.value(table, name)?,
        };
        let could = |l: &String| self.same_place(l, location);
        if !self.is_of_a_block(table, value) || !self.earlier(table).iter().any(could) {
            return None;
        }
        let (_, value) = self.old_block_at(location, value)?;
        Some(Vouching { value, copy: None })
    }

    /// What `table` says of `part`, its harness's reference in a settings
    /// file, when the table has no value for the instructions, or has the
    /// value of a block: that none of the entries there are the tool's. `None`
    /// when the record doesn't have the table.
    // sokf-implements: KIT-30_AC-8
    fn no_entries_in(&self, table: &str, part: &Part, location: &str) -> Option<Vouching> {
        let is_merge = matches!(part.kind, Kind::Merge { .. });
        if !is_merge || part.name() != Item::Instructions.as_str() {
            return None;
        }
        let value = match self.record.harnesses.get(table)?.get(part.name()) {
            Some(value) if !self.is_of_a_block(table, value) => return None,
            Some(value) => value.clone(),
            None => hash(&expected(part)),
        };
        let copy = PartCopy {
            kind: CopyKind::Merge,
            location: location.to_string(),
            value: value.clone(),
            entries: Vec::new(),
            places: BTreeMap::new(),
            older: BTreeSet::new(),
            wrote: BTreeMap::new(),
            found: BTreeSet::new(),
        };
        Some(Vouching {
            value,
            copy: Some(copy),
        })
    }

    /// The copy of `e`'s part at its place, joined from the copies that the
    /// tables of [`Run::vouchings`] list there. When they list no copy, or when
    /// none of the listed files of a file part is there, gives the copy that an
    /// install would record. For an edited part, that copy leaves out each file
    /// that can be the user's and whose content differs from the tool's, and
    /// each missing file behind a link. Gives `None` when none of that copy's
    /// files is there either. Also gives `None` for a merge part that isn't
    /// current and that the record doesn't list there, because nothing says
    /// which of the tool's entries the file contains.
    // sokf-implements: KIT-7_AC-9
    // sokf-implements: KIT-22_AC-14
    pub(super) fn recorded_copy(&self, e: &Examined<'_>) -> Option<PartCopy> {
        let is_there = |rel: &String| self.cx.path(&e.path).join(rel).exists();
        let has_none =
            |c: &PartCopy| matches!(&c.value, Recorded::Files(f) if !f.keys().any(is_there));
        let copies = self.vouchings(e.member, e.part).into_iter();
        let listed = copies
            .filter_map(|v| v.copy)
            .map(|mut copy| {
                self.place_here(e.part.name(), &e.path, &mut copy);
                copy
            })
            .reduce(|mut all, copy| {
                all.join(copy);
                all
            });
        listed.filter(|c| !has_none(c)).or_else(|| {
            let known = e.state == State::Current || e.merged.records_nothing();
            let text = read_text(&self.cx.path(&e.path)).ok().flatten();
            let mut copy = known.then(|| e.written_copy(text.as_deref()))?;
            if let Recorded::Files(files) = &mut copy.value
                && e.state == State::Edited
            {
                let is_missing = |rel: &String| !is_there(rel) && !e.places.contains_key(rel);
                let is_the_tools = |rel: &String| {
                    is_there(rel)
                        && !e.behind.contains(rel)
                        && !self.can_be_the_users(&e.path, rel)
                        && !self.is_unproven_file(e.part.name(), &e.path, rel)
                };
                files.retain(|rel, value| {
                    is_missing(rel)
                        || has_content(&self.file(&e.path, rel), rel, value)
                        || is_the_tools(rel)
                });
            }
            Some(copy).filter(|c| !has_none(c))
        })
    }

    /// What the tables of the record say of the `part` of `member`. The
    /// member's own table comes first. For a part named after an item, the
    /// tables of the other harnesses whose part for that item is at the same
    /// place come next. Last comes every other table that lists a copy of
    /// the part there, such as a copy that an uninstall kept, or that has the
    /// value of a block that a version up to 0.7.1 could have written there.
    fn vouchings(&self, member: usize, part: &Part) -> Vec<Vouching> {
        let at = part.location();
        let own = &self.members[member].table;
        let mut out: Vec<Vouching> = self
            .vouching_in(own, part, &at)
            .or_else(|| self.no_entries_in(own, part, &at))
            .into_iter()
            .collect();
        if part.name().parse::<Item>().is_err() {
            return out;
        }
        let sharing: Vec<&str> = self
            .members
            .iter()
            .filter(|m| {
                let there = m.profile.part(part.name());
                there.is_some_and(|p| self.same_place(&p.location(), &at))
            })
            .map(|m| m.table.as_str())
            .filter(|t| t != own)
            .collect();
        out.extend(
            sharing
                .iter()
                .filter_map(|t| self.vouching_in(t, part, &at)),
        );
        let others = self.record.harnesses.keys().map(String::as_str);
        out.extend(
            others
                .filter(|t| t != own && !sharing.contains(t))
                .filter_map(|t| {
                    self.vouching_in(t, part, &at)
                        .filter(|v| v.copy.is_some())
                        .or_else(|| self.old_block_in(t, part, &at))
                }),
        );
        out
    }

    /// What every table of the record says of the `part` of `member` at
    /// `path`, including a table for a folder that isn't in use, and a table
    /// that lists only some of the part's files.
    fn all_vouchings(&self, member: usize, part: &Part, path: &str) -> Vec<Vouching> {
        let elsewhere = self.elsewhere.iter();
        let elsewhere = elsewhere.filter_map(|e| self.vouching_in(&e.table, part, path));
        let mut out = self.vouchings(member, part);
        out.extend(elsewhere);
        out.extend(self.vouchings_by_file(part, path));
        out
    }

    /// Whether `files` has every existing file of `part` at `path`. Always
    /// `false` when `part` isn't a file part.
    fn is_all(&self, part: &Part, path: &str, files: &[String]) -> bool {
        let Kind::Files { files: all, .. } = &part.kind else {
            return false;
        };
        let at = self.cx.path(path);
        let mut all = all.iter().filter(|(rel, _)| at.join(rel).exists());
        all.all(|(rel, _)| files.contains(rel))
    }

    /// What each recorded copy of a file part says of the files of `part` at
    /// `path`. Compares the files by place, because a symbolic link can lead
    /// from a file of one directory to a file of another. Each result has a
    /// copy with only these files, which shows that the record lists them
    /// there, unlike a value recorded by a version up to 0.7.1. Leaves out each
    /// file that can be the user's own whatever the record lists. The copy has no
    /// places, because this function has already compared them. Empty when
    /// `part` is of another kind.
    fn vouchings_by_file(&self, part: &Part, path: &str) -> Vec<Vouching> {
        let Kind::Files { files, .. } = &part.kind else {
            return Vec::new();
        };
        let at = self.cx.path(path);
        let place = |rel: &String| self.recorded_form(&resolved(&at.join(rel)));
        // sokf-implements: KIT-30_AC-39
        let counts = |rel: &&String| !self.is_unproven_file(part.name(), path, rel);
        let rels = files.iter().map(|(rel, _)| rel).filter(counts);
        let ours: BTreeMap<_, _> = rels.map(|rel| (place(rel), rel)).collect();
        let copies = self.record.all_written().flat_map(Written::copies);
        copies
            .filter_map(|copy| {
                let Recorded::Files(values) = &copy.value else {
                    return None;
                };
                let there = values.iter().filter_map(|(rel, value)| {
                    let places = self.listed_places(copy, rel);
                    let own = places.iter().find_map(|at| ours.get(at))?;
                    Some(((*own).clone(), value.clone()))
                });
                let value: BTreeMap<String, String> = there.collect();
                if value.is_empty() {
                    return None;
                }
                let value = Recorded::Files(value);
                let copy = PartCopy {
                    kind: CopyKind::Files,
                    location: path.to_string(),
                    value: value.clone(),
                    entries: Vec::new(),
                    places: BTreeMap::new(),
                    older: BTreeSet::new(),
                    wrote: BTreeMap::new(),
                    found: BTreeSet::new(),
                };
                let copy = Some(copy);
                Some(Vouching { value, copy })
            })
            .collect()
    }

    /// The entries of the file of `part` at `path` that the record lists as the
    /// tool's, for any harness in any folder. When `part` is the MCP servers,
    /// leaves out each entry that the record doesn't list at the place to which
    /// `path` leads now. In the object from which the library reads the
    /// servers, leaves out every entry, because the servers there are the
    /// user's even where a table lists them as the tool's.
    // sokf-implements: KIT-4_AC-14
    fn listed(&self, part: &Part, path: &str) -> Vec<Entry> {
        if self.is_in_servers_source(part) {
            return Vec::new();
        }
        if !has_places(part.name(), CopyKind::Merge) {
            return self.all_listed(path);
        }
        let place = resolved(&self.cx.path(path));
        self.entries_of(|c| self.is_listed(c, WHOLE, &place))
    }

    /// The entries that the record lists as the tool's in the file at `path`,
    /// for any part and for any harness in any folder. Unlike [`Run::listed`],
    /// includes the MCP servers recorded at another place behind a link.
    pub(super) fn all_listed(&self, path: &str) -> Vec<Entry> {
        self.entries_of(|c| self.same_place(&c.location, path))
    }

    /// The entries that the record lists as the tool's in the copies of merge
    /// parts for which `is_here` is true.
    fn entries_of(&self, is_here: impl Fn(&PartCopy) -> bool) -> Vec<Entry> {
        self.record
            .all_written()
            .flat_map(Written::copies)
            .filter(|c| c.kind == CopyKind::Merge && is_here(c))
            .flat_map(|c| c.entries.iter().filter(|e| !e.found).cloned())
            .collect()
    }

    /// Whether a table of the record has a value of the merge part `e` in the
    /// part's file, or lists an entry of the part there. In the table of a
    /// folder that isn't in use, a value without a place counts only when the
    /// install in that folder has its own part in the file. Also `true` where
    /// [`Run::no_entries_in`] gives a result, which lists no entry.
    pub(super) fn is_recorded(&self, e: &Examined<'_>) -> bool {
        let mut elsewhere = self.elsewhere.iter();
        !self.vouchings(e.member, e.part).is_empty()
            || elsewhere.any(|there| {
                let vouching = self.vouching_in(&there.table, e.part, &e.path);
                vouching.is_some_and(|v| {
                    v.copy.is_some() || there.uses(&self.record, e.part, &e.path) == Some(true)
                })
            })
    }

    /// Whether each part for which `record`, the run's new record, has a value
    /// without the entries to which it belongs also has such a value in the
    /// run's earlier record, in any table. Every entry of such a part counts as
    /// the tool's, so after a new value of this kind, a later run could remove
    /// the user's entries. Compares the parts by name, and ignores the value of
    /// a block, which has no entries.
    // sokf-implements: KIT-7_AC-15
    pub(super) fn has_no_new_bare_value(&self, record: &Record) -> bool {
        let earlier = self.bare_values(&self.stored);
        self.bare_values(record).is_subset(&earlier)
    }

    /// The names of the parts for which a table of `record` has a value, but
    /// not the entries to which it belongs. Leaves out file parts and blocks,
    /// which have no entries.
    fn bare_values<'a>(&self, record: &'a Record) -> BTreeSet<&'a str> {
        let tables = record.harnesses.iter();
        let values = tables.flat_map(|(table, parts)| parts.iter().map(move |p| (table, p)));
        let is_bare = |table: &str, name: &str, value: &Recorded| {
            let is_listed = |w: &Written| w.copy.value == *value;
            matches!(value, Recorded::One(_))
                && !record.written(table, name).is_some_and(is_listed)
                && !self.is_of_a_block(table, value)
        };
        values
            .filter(|(table, (name, value))| is_bare(table, name, value))
            .map(|(_, (name, _))| name.as_str())
            .collect()
    }

    /// Whether every existing file of the stale file part `e` is its own source.
    /// This is so when no table of the record lists a file of the part, because
    /// the part is then stale only for the files that are missing.
    pub(super) fn has_only_own_sources(&self, e: &Examined<'_>) -> bool {
        matches!(e.part.kind, Kind::Files { .. })
            && self.all_vouchings(e.member, e.part, &e.path).is_empty()
    }

    /// Whether a file of `part` at `path` exists. A file part exists when any of
    /// its files exists, because its directory can contain the files of other
    /// parts. A region or a merge exists when its file exists.
    fn has_file(&self, part: &Part, path: &str) -> bool {
        let at = self.cx.path(path);
        match &part.kind {
            Kind::Files { files, .. } => files.iter().any(|(rel, _)| at.join(rel).exists()),
            Kind::Region { .. } | Kind::Merge { .. } => at.exists(),
            Kind::External(_) => false,
        }
    }

    /// Examines every part of every member and gives it a state: skipped
    /// for a declined part, shared for a part covered by another harness's
    /// part or by a source, and otherwise the state that its content has.
    // sokf-implements: KIT-8_AC-2
    pub(super) fn examine(
        &self,
        shared: &BTreeMap<(usize, String), Covered>,
    ) -> Result<Vec<Examined<'_>>> {
        let mut out = Vec::new();
        let writers = Writers::of(self, shared);
        for (i, m) in self.members.iter().enumerate() {
            for part in m.profile.parts() {
                let path = part.location();
                // The library never reads a declined part, so that a broken
                // file into which the part would merge doesn't block the
                // other parts.
                if m.declined.iter().any(|d| d == part.name()) {
                    out.push(Examined::unread(i, part, State::Skipped, path));
                    continue;
                }
                if let Some(c) = shared.get(&(i, part.name().to_string())) {
                    out.push(Examined {
                        by: c.by.clone(),
                        in_place: c.by.is_none(),
                        ..Examined::unread(i, part, State::Shared, c.location.clone())
                    });
                    continue;
                }
                // A copy of a source differs from its recorded hash after the
                // source changes, and so is stale.
                // sokf-implements: KIT-23_AC-4
                let look = self.looker(m.harness.id(), part, &path, writers.ops(i, part.name()))?;
                let mut seen = look(&self.vouchings(i, part))?;
                // An install in another folder might have written the part
                // after the last install in the folder in use.
                // sokf-implements: KIT-29_AC-9
                if seen.0 == State::Edited {
                    for there in &self.elsewhere {
                        if there.uses(&self.record, part, &path) != Some(true) {
                            continue;
                        }
                        if let Some(v) = self.vouching_in(&there.table, part, &path) {
                            let other = look(&[v])?;
                            if other.0 != State::Edited {
                                seen = other;
                                break;
                            }
                        }
                    }
                }
                if seen.0 == State::Edited {
                    let more = self.vouchings_by_file(part, &path);
                    if !more.is_empty() {
                        let own = self.vouchings(i, part).into_iter();
                        seen = look(&own.chain(more).collect::<Vec<_>>())?;
                    }
                }
                let (mut st, unusable, mut merged) = seen;
                let mut other_files = Vec::new();
                if st == State::Stale {
                    (st, other_files) = writers.state_of_files(self, i, part, &path)?;
                }
                // Another harness's version makes a part current only when the
                // record has a value of the part for this harness too.
                let is_theirs = !merged.others.is_empty() || !other_files.is_empty();
                if is_theirs
                    && st == State::Current
                    && self.record.value(&m.table, part.name()).is_none()
                {
                    st = State::Stale;
                }
                let in_source = self.is_in_servers_source(part);
                if in_source {
                    merged.is_the_users();
                }
                let own = self.vouchings(i, part);
                if !merged.undo.is_empty()
                    && !has_places(part.name(), CopyKind::Merge)
                    && own.iter().any(Vouching::is_old)
                {
                    merged.marked = self.marked_among(&path, &merged.undo);
                }
                // The servers in their source aren't content behind a link. An
                // install and a status give another warning about them
                // ([`Run::source_warning`]), and an uninstall gives none.
                // sokf-implements: KIT-22_AC-25
                let mut behind = Vec::new();
                if st == State::Edited && !in_source {
                    let all = self.all_vouchings(i, part, &path);
                    behind = self.behind(part, &path, &all)?;
                    if !behind.is_empty() {
                        self.keep_ours(&path, &mut merged.undo, &all);
                    }
                }
                let existed = st != State::Absent || self.has_file(part, &path);
                let is_behind = !behind.is_empty() && self.is_all(part, &path, &behind);
                let not_executable = self.not_executable(part, &path, st, &other_files);
                out.push(Examined {
                    member: i,
                    part,
                    path,
                    state: st,
                    existed,
                    by: None,
                    in_place: false,
                    other_files,
                    not_executable,
                    is_behind,
                    behind,
                    places: self.places(part),
                    merged,
                    unusable,
                });
            }
        }
        Ok(out)
    }

    /// The files of a current file part at `path` that lack the permission to
    /// execute, without `other_files`, which have the content of other
    /// harnesses' parts. Empty for a part whose state `st` isn't current.
    fn not_executable(
        &self,
        part: &Part,
        path: &str,
        st: State,
        other_files: &[String],
    ) -> Vec<String> {
        let (Kind::Files { files, .. }, State::Current) = (&part.kind, st) else {
            return Vec::new();
        };
        let rels = files.iter().map(|(rel, _)| rel);
        rels.filter(|rel| !other_files.contains(rel))
            .filter(|rel| self.lacks_permission(part, path, rel))
            .cloned()
            .collect()
    }

    /// Whether the file `rel` of `part` at `path` came from an executable file
    /// and isn't executable itself. False for a file outside the limit of the
    /// setup, whose permissions the run may not change.
    // sokf-implements: KIT-3_AC-19
    // sokf-implements: KIT-32_AC-14
    pub(super) fn lacks_permission(&self, part: &Part, path: &str, rel: &str) -> bool {
        let file = self.cx.path(path).join(rel);
        part.is_executable(rel)
            && !is_executable(&file)
            && self.bounds.as_ref().is_none_or(|b| b.holds(&file))
    }

    /// Reads the content of `part` at `path`, and returns a function that
    /// gives the part's state from what the tables of the record say of the
    /// part, in the order of [`Run::vouchings`]. The part is edited only when
    /// no table vouches for its content. The function doesn't read the content
    /// again, so the caller can call it for several sets of tables. `theirs`
    /// are the operations with which other harnesses write other values to
    /// entries of the part.
    #[expect(
        clippy::type_complexity,
        reason = "the state, why the record can't vouch, and the entries come from one look"
    )]
    // sokf-implements: KIT-3_AC-12
    pub(super) fn looker<'a>(
        &'a self,
        harness: &str,
        part: &'a Part,
        path: &str,
        theirs: Vec<&'a MergeOp>,
    ) -> Result<impl Fn(&[Vouching]) -> Result<(State, Option<Unusable>, Merged)> + 'a> {
        let (doc, listed, observed) = if let Kind::Merge { .. } = &part.kind {
            let text = read_text(&self.cx.path(path))?;
            let doc = text.map(|t| Doc::parse(path, &t)).transpose()?;
            (doc, self.listed(part, path), Observed::Absent)
        } else {
            let observed = observe(&self.cx, part, path, &self.markers)?;
            (None, Vec::new(), observed)
        };
        let want = expected(part);
        let at = self.cx.path(path);
        let can_be_users = self.limit_at(&at, &resolved(&at)).is_some();
        let own_sources = self.own_sources(harness, part);
        let examine = move |ops: &[MergeOp], vouching: Option<&Vouching>| {
            examine_entries(doc.as_ref(), ops, vouching, &listed, &theirs, can_be_users)
        };
        Ok(move |vouchings: &[Vouching]| {
            let own = vouchings.first();
            if let Kind::Merge { ops, .. } = &part.kind {
                let first = examine(ops, own)?;
                // This call compares the part with the entries that every
                // table lists, but not with the value of a table for which a
                // version up to 0.7.1 wrote the part last, so the loop
                // compares each such value. When the first table is such a
                // table, the call compares only its value, so the loop
                // compares every other table.
                if first.0 == State::Edited {
                    let old = own.is_some_and(Vouching::is_old);
                    let others = vouchings.iter().skip(1);
                    for other in others.filter(|v| old || v.is_old()) {
                        let seen = examine(ops, Some(other))?;
                        if seen.0 != State::Edited {
                            return Ok(seen);
                        }
                    }
                }
                return Ok(first);
            }
            let joined = joined_files(vouchings, &observed, &own_sources);
            let values = own.map(|v| &v.value).into_iter().chain(&joined);
            let values = values.chain(vouchings.iter().skip(1).map(|v| &v.value));
            let mut first = None;
            for value in values {
                let (st, unusable) = state(&observed, &want, Some(value), false);
                if st != State::Edited {
                    return Ok((st, None, Merged::default()));
                }
                first.get_or_insert((st, unusable));
            }
            let (st, unusable) = first.unwrap_or_else(|| state(&observed, &want, None, false));
            Ok((st, unusable, Merged::default()))
        })
    }
}

/// The value of a file part, joined from every table of `vouchings`, because
/// several harnesses can write the part's files. Each file found gets the
/// first value that matches it, in the order of the tables, and a file with
/// no such value keeps the one from the first table. Each file in `own`, the
/// files that are their own sources, gets the value of its present content,
/// because the library doesn't record such a file. `None` for a part of another
/// kind, when no file is found, and when no table has a value for the files and
/// `own` is empty.
// sokf-implements: KIT-3_AC-18
fn joined_files(vouchings: &[Vouching], observed: &Observed, own: &[String]) -> Option<Recorded> {
    let Observed::Present(Found::Files(found)) = observed else {
        return None;
    };
    let tables: Vec<_> = vouchings
        .iter()
        .filter_map(|v| match &v.value {
            Recorded::Files(files) => Some(files),
            Recorded::One(_) => None,
        })
        .collect();
    let first = tables.first().map(|files| (*files).clone());
    let mut joined = first.or_else(|| (!own.is_empty()).then(BTreeMap::new))?;
    for (rel, text) in found {
        let print = meaning::file(rel, text);
        if own.contains(rel) {
            joined.insert(rel.clone(), print.to_string());
            continue;
        }
        let mut values = tables.iter().filter_map(|files| files.get(rel));
        if let Some(value) = values.find(|v| meaning::vouch(v, &print, None) == Vouch::Holds) {
            joined.insert(rel.clone(), value.clone());
        }
    }
    Some(Recorded::Files(joined))
}

/// The warning for an edited part for which the record couldn't vouch
/// (`KIT-3_AC-10`), with the remedy `remedy`.
pub(super) fn unusable_warning(run: &Run, e: &Examined<'_>, remedy: Remedy) -> Option<String> {
    let why = e.unusable.as_ref()?;
    let harness = run.members[e.member].harness.id();
    Some(why.warning(harness, e.part.name(), &e.path, remedy))
}

/// The warning of a status about the files of `e` that lack the permission to
/// execute.
// sokf-implements: KIT-3_AC-19
pub(super) fn permission_warning(run: &Run, e: &Examined<'_>) -> Option<String> {
    let files: Vec<String> = e.not_executable.iter().map(|f| one_line(f)).collect();
    (!files.is_empty()).then(|| {
        format!(
            "{}: these files in {} lack the permission to execute that their sources have, and an install adds it ({}): {}",
            run.members[e.member].harness.id(),
            one_line(&e.path),
            one_line(e.part.name()),
            files.join(", ")
        )
    })
}

/// The warnings that an install or a status gives about an edited part left by
/// the run. MCP servers in their source get only the warning of
/// [`Run::source_warning`]. Every other part gets the warning that the record
/// couldn't vouch for it, if that is so, and the warnings about its files
/// behind a link ([`Run::behind_warnings`]).
pub(super) fn edited_warnings(run: &Run, e: &Examined<'_>) -> Vec<String> {
    if let Some(warning) = run.source_warning(e) {
        return vec![warning];
    }
    let unusable = unusable_warning(run, e, Remedy::ForcedInstall).into_iter();
    unusable.chain(run.behind_warnings(e, false)).collect()
}
