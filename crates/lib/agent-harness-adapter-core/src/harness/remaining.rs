//! The harnesses that remain after an uninstall: the parts of the named
//! harnesses that they still use, and the parts that they need instead of the
//! removed ones.

use std::{collections::BTreeMap, path::Path};

use crate::{
    Result,
    fs::read_text,
    harness::{
        Action, HarnessResult, InstallOptions, Part, PartResult, State, Tool, UninstallOptions,
        companion::plan_companions,
        examine::Examined,
        install::{Covered, Run, run},
        leftover::{Leftovers, copies, edited_warning, entries_of, forget_old_files},
        merge::Entry,
        one_place::{Common, Writers},
        part::Kind,
        planning::{existing_text, plan_part},
        record::{CopyKind, PartCopy, Record, Recorded, Written},
        state::{Found, holds},
        write::Plan,
    },
};

/// The run of the harnesses that remain, with their shared parts, on the files
/// as they are before the uninstall.
pub(super) struct Remaining {
    pub(super) run: Run,
    pub(super) shared: BTreeMap<(usize, String), Covered>,
}

/// Whether [`Heirs::record`] adds the copy of an edited part `name` to `table`.
/// It doesn't when the table has only a value for the part, because the value is
/// then from a version up to 0.7.1, and the library looks for the part in the
/// files.
fn takes_copies(record: &Record, table: &str, name: &str) -> bool {
    let mut listed = record
        .written(table, name)
        .into_iter()
        .flat_map(Written::copies);
    listed.next().is_some() || record.value(table, name).is_none()
}

/// Whether `part`, of a remaining harness, is the same as `e`, a part of a named
/// one: both write the same content to the same location, or both write the same
/// files, the tool's block, or the same entries to one place through a link.
/// Through a link, their content can differ, such as an MCP server with a
/// `type` in only one of them. The place can then have the version of the named
/// harness, and [`Heirs::share`] says when the uninstall writes that of the
/// remaining one.
// sokf-implements: KIT-22_AC-18
pub(super) fn is_same_part(run: &Run, part: &Part, e: &Examined<'_>) -> bool {
    let at = part.location();
    if at == e.path {
        return part.same_content(e.part);
    }
    run.same_place(&at, &e.path)
        && match (&part.kind, &e.part.kind) {
            (Kind::Files { files: a, .. }, Kind::Files { files: b, .. }) => {
                same_items(a, b, |(a, _), (b, _)| a == b)
            }
            (Kind::Region { .. }, Kind::Region { .. }) => true,
            (Kind::Merge { ops: a, .. }, Kind::Merge { ops: b, .. }) => {
                same_items(&entries_of(a), &entries_of(b), Entry::same_place)
            }
            _ => false,
        }
}

/// Whether each item of `a` is the same as one of `b`, and the reverse.
fn same_items<T>(a: &[T], b: &[T], same: impl Fn(&T, &T) -> bool) -> bool {
    a.iter().all(|x| b.iter().any(|y| same(x, y))) && b.iter().all(|y| a.iter().any(|x| same(x, y)))
}

/// An installed harness that isn't named, or an install in a folder not in use,
/// whose part has something in common with a removed part.
pub(super) struct Sharer {
    /// The harness's id, or its table's name for a folder not in use.
    pub(super) name: String,
    /// The harness's table in the record.
    pub(super) table: String,
    /// The location of the harness's part.
    location: String,
    /// The index of the harness's part in `examined` of [`Heirs`], when the
    /// uninstall writes the part. `None` for a part that the uninstall doesn't
    /// write, because the user edited or declined it, or because it is in a
    /// folder not in use.
    writes: Option<usize>,
    pub(super) common: Common,
}

/// The parts that an uninstall writes for the remaining harnesses.
pub(super) struct Heirs<'a> {
    remaining: &'a Remaining,
    examined: Vec<Examined<'a>>,
    /// The indexes in `examined` of the parts to write.
    write: Vec<usize>,
    /// The indexes in `examined` of the parts that have something in common
    /// with a removed part. The uninstall records each one, and first writes
    /// each one that isn't current.
    sharing: Vec<usize>,
    /// For each part that has something in common with a removed part, but that
    /// the uninstall doesn't write, the part's table, name, and location, and
    /// the content that stays.
    adopted: Vec<(String, String, String, Common)>,
    /// The removed copies, by kind and location.
    removed: Vec<(CopyKind, String)>,
    /// The edited parts of named harnesses that the uninstall would otherwise
    /// replace: the index of a member that shared the part, the part's name,
    /// and what the record says of the part.
    kept: Vec<(usize, String, PartCopy)>,
}

impl Remaining {
    /// The run of `tool`'s harnesses without `named`, at the scope and with the
    /// limit of `opts`.
    // sokf-implements: KIT-7_AC-10
    pub(super) fn new<T: Tool + ?Sized>(
        tool: &T,
        named: &[String],
        opts: &UninstallOptions,
    ) -> Result<Self> {
        let options = InstallOptions {
            without: named.to_vec(),
            bounds: opts.bounds.clone(),
            ..InstallOptions::new(Vec::<String>::new(), opts.scope)
        };
        let mut run = run(tool, &options)?;
        let shared = run.share()?;
        Ok(Remaining { run, shared })
    }

    /// Records, for each remaining harness's part, each file and each entry
    /// that `plan` leaves with another remaining harness's version.
    pub(super) fn record_versions(&self, plan: &Plan, record: &mut Record) {
        let read = |path: &Path| existing_text(plan, path).ok().flatten();
        Writers::of(&self.run, &self.shared).record(&self.run, &read, record);
    }

    /// Removes from `record`, for the remaining harnesses, the files that stay
    /// because the stored record is of a version up to 0.7.1, in each table that
    /// the uninstall wrote in the form of the present version. Returns the
    /// warnings about these files.
    pub(super) fn forget_old_files(&self, record: &mut Record) -> Vec<String> {
        forget_old_files(&self.run, &self.shared, record)
    }

    /// Whether the member `i` writes its part `part` itself: the part is
    /// neither declined nor shared.
    fn writes(&self, i: usize, part: &str) -> bool {
        let m = &self.run.members[i];
        !m.refused.iter().any(|r| r == part) && !self.shared.contains_key(&(i, part.to_string()))
    }

    /// Whether `covered` describes the content of `e`: the harness that writes
    /// the content has the same part as `e`, or the content is in the item's
    /// source at `e`'s location. Another part can be at that location too, in a
    /// folder that a variable gives to several harnesses.
    pub(super) fn has_at(&self, covered: &Covered, e: &Examined<'_>) -> bool {
        let by = |id: &String| self.run.members.iter().find(|m| m.harness.id() == id);
        let writer = covered.by.as_ref().and_then(by);
        let part = writer.and_then(|m| m.profile.part(e.part.name()));
        part.map_or(covered.location == e.path, |p| {
            is_same_part(&self.run, p, e)
        })
    }

    /// The [`Heirs`] with no part to write yet, and with the state of each part
    /// of the remaining harnesses.
    pub(super) fn heirs(&self) -> Result<Heirs<'_>> {
        Ok(Heirs {
            remaining: self,
            examined: self.run.examine(&self.shared)?,
            write: Vec::new(),
            sharing: Vec::new(),
            adopted: Vec::new(),
            removed: Vec::new(),
            kept: Vec::new(),
        })
    }
}

impl Heirs<'_> {
    /// The indexes of the remaining members that share `e`, a part of the
    /// named harness `by`, but use no part like it at its place when the named
    /// harnesses are gone. [`is_same_part`] says which part is like `e`.
    /// `shared` are the shared parts of `run`, the run with the named
    /// harnesses. A harness whose own block an earlier version wrote at the
    /// place of `e` counts as sharing `e`.
    fn movers(
        &self,
        run: &Run,
        shared: &BTreeMap<(usize, String), Covered>,
        e: &Examined<'_>,
        by: &str,
    ) -> Vec<usize> {
        let name = e.part.name();
        let covered = |c: &Covered| c.by.as_deref() == Some(by) && c.location == e.path;
        let shares = |table: &str| {
            let before = run.members.iter().position(|m| m.table == table);
            before.is_some_and(|i| shared.get(&(i, name.to_string())).is_some_and(covered))
                || self.has_block_of(table, e)
        };
        let members = self.remaining.run.members.iter().enumerate();
        members
            .filter(|(_, m)| !m.refused.iter().any(|r| r == name) && shares(&m.table))
            .filter(|(i, m)| {
                let after = self.remaining.shared.get(&(*i, name.to_string()));
                let own = m.profile.part(name);
                match after {
                    Some(c) => !self.remaining.has_at(c, e),
                    None => own.is_none_or(|p| !is_same_part(run, p, e)),
                }
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Whether the block at the place of `e`, a region, is the one that
    /// `table`, a table of a remaining harness, lists there.
    fn has_block_of(&self, table: &str, e: &Examined<'_>) -> bool {
        let run = &self.remaining.run;
        let name = e.part.name();
        let Some(value) = run.record.value(table, name) else {
            return false;
        };
        if !matches!(e.part.kind, Kind::Region { .. }) {
            return false;
        }
        let found = read_text(&run.cx.path(&e.path)).ok().flatten();
        let block = found.and_then(|t| run.markers.find(&t));
        let listed = copies(run, table, name, value, None);
        block.is_some_and(|text| {
            let file = e.path.clone();
            let block = Found::Block { file, text };
            listed.iter().any(|c| {
                c.kind == CopyKind::Region
                    && run.same_place(&c.location, &e.path)
                    && holds(&c.value, &block)
            })
        })
    }

    /// The parts of the remaining harnesses.
    pub(super) fn staying(&self) -> Vec<&Examined<'_>> {
        self.examined.iter().collect()
    }

    /// The other installs whose part of the same name has something in common
    /// with `e`, a part of a named harness of `run`. For a part that the user
    /// declined, only the content that the record lists for that part counts. A
    /// part with the same path and the same content doesn't count, because the
    /// uninstall then keeps the whole of `e` for its users.
    // sokf-implements: KIT-22_AC-20
    pub(super) fn sharers(&self, run: &Run, e: &Examined<'_>) -> Result<Vec<Sharer>> {
        let name = e.part.name();
        let after = &self.remaining.run;
        let here = self
            .examined
            .iter()
            .enumerate()
            .filter(|(_, n)| n.part.name() == name && n.state != State::Shared);
        let here = here.map(|(k, n)| {
            let m = &after.members[n.member];
            let declined = n.state == State::Skipped;
            (m.harness.id(), &m.table, Some(k), n.part, declined)
        });
        let elsewhere = run.elsewhere.iter().filter_map(|there| {
            let part = there.linked_part(&run.record, name)?;
            let declined = there.declined.iter().any(|d| d == name);
            Some((there.table.as_str(), &there.table, None, part, declined))
        });
        let mut out = Vec::new();
        for (id, table, examined, part, declined) in here.chain(elsewhere) {
            if part.same_content(e.part) {
                continue;
            }
            let mut common = Common::of(run, e, part)?;
            let written = run.record.written(table, name);
            if declined {
                let written = written.into_iter();
                let copies: Vec<&PartCopy> = written.flat_map(Written::copies).collect();
                common.retain_recorded(run, &copies, &part.location());
            }
            if !common.is_empty() {
                // A record of a version up to 0.7.1 can't list the content that
                // stays, so the uninstall also writes a part that counts as
                // edited only because of the content of `e`, unless the user
                // edited `e`.
                let is_old = written.is_none() && run.record.value(table, name).is_some();
                let writes = match examined.map(|k| self.examined[k].state) {
                    Some(State::Skipped) | None => false,
                    Some(State::Edited) => {
                        is_old && e.state != State::Edited && common.explains(run, part)?
                    }
                    Some(_) => true,
                };
                out.push(Sharer {
                    name: id.to_string(),
                    table: table.clone(),
                    location: part.location(),
                    writes: examined.filter(|_| writes),
                    common,
                });
            }
        }
        Ok(out)
    }

    /// Adds the part of each of `sharers`, which have something in common with
    /// `e`, so that the uninstall writes the harness's own version of the part.
    /// For a part that the user edited or declined, or that is in a folder not
    /// in use, the uninstall only records the content that stays, and when the
    /// user edited `e`, it doesn't record that content either.
    // sokf-implements: KIT-22_AC-21
    pub(super) fn share(&mut self, e: &Examined<'_>, sharers: Vec<Sharer>) {
        for s in sharers {
            if let Some(k) = s.writes {
                if !self.sharing.contains(&k) {
                    self.sharing.push(k);
                }
            } else if e.state != State::Edited {
                let name = e.part.name().to_string();
                self.adopted.push((s.table, name, s.location, s.common));
            }
        }
    }

    /// Adds the parts that the remaining harnesses need instead of `e`, a part
    /// of the named harness `by` that the uninstall removes, or, when `stays`
    /// is true, keeps for another install that uses it. Returns whether one of
    /// the added parts is a block at the place of `e`, so that its write
    /// replaces `e`. No block replaces one that stays.
    // sokf-implements: KIT-22_AC-13
    pub(super) fn replace(
        &mut self,
        run: &Run,
        shared: &BTreeMap<(usize, String), Covered>,
        e: &Examined<'_>,
        by: &str,
        stays: bool,
    ) -> bool {
        if !stays {
            self.removed.push((e.part.kind.copy_kind(), e.path.clone()));
        }
        let mut here = false;
        for i in self.movers(run, shared, e, by) {
            let new = self.examined.iter().position(|n| {
                n.member == i
                    && n.part.name() == e.part.name()
                    && self.remaining.writes(i, n.part.name())
            });
            let Some(k) = new else { continue };
            let at = matches!(e.part.kind, Kind::Region { .. })
                && run.same_place(&self.examined[k].path, &e.path);
            if at && stays {
                continue;
            }
            // When the user edited the harness's own part, the part stays,
            // unless it is at the place of `e`, whose content the uninstall
            // removes.
            if (at || self.examined[k].state != State::Edited) && !self.write.contains(&k) {
                self.write.push(k);
            }
            here |= at;
        }
        here
    }

    /// Lists `e`, an edited part of the named harness `by` that stays, for each
    /// harness that would need another part if the uninstall removed `e`.
    /// `copy` is what the record says of `e`. Without it, the function lists
    /// nothing. It also lists nothing for MCP servers in their source, because
    /// they are the user's. The function returns `true` when [`takes_copies`]
    /// does for the table of at least one of those harnesses, because the
    /// record then still lists `e` after the uninstall.
    // sokf-implements: KIT-22_AC-14
    // sokf-implements: KIT-22_AC-25
    pub(super) fn keep(
        &mut self,
        run: &Run,
        shared: &BTreeMap<(usize, String), Covered>,
        e: &Examined<'_>,
        by: &str,
        copy: Option<&PartCopy>,
    ) -> bool {
        if run.is_in_servers_source(e.part) {
            return false;
        }
        let movers = self.movers(run, shared, e, by);
        let Some(copy) = copy.filter(|_| !movers.is_empty()) else {
            return false;
        };
        let name = e.part.name();
        let members = &self.remaining.run.members;
        let mut is_listed = false;
        for i in movers {
            is_listed |= takes_copies(&run.record, &members[i].table, name);
            self.kept.push((i, name.to_string(), copy.clone()));
        }
        is_listed
    }

    /// Adds each block of a remaining harness over which an earlier version
    /// wrote the block of a named harness. `left` has the recorded copies of
    /// the named harnesses' parts, which show whose block is in the file.
    // sokf-implements: KIT-30_AC-17
    pub(super) fn restore(&mut self, left: &Leftovers) -> Result<()> {
        let run = &self.remaining.run;
        for (k, e) in self.examined.iter().enumerate() {
            let is_block = matches!(e.part.kind, Kind::Region { .. });
            if !is_block || e.state != State::Stale || self.write.contains(&k) {
                continue;
            }
            let text = read_text(&run.cx.path(&e.path))?;
            let Some(text) = text.and_then(|t| run.markers.find(&t)) else {
                continue;
            };
            let file = e.path.clone();
            let block = Found::Block { file, text };
            let holds = |v: &Recorded| holds(v, &block);
            let own = run
                .record
                .value(&run.members[e.member].table, e.part.name());
            let theirs = left.list.iter().any(|l| {
                l.copy.kind == CopyKind::Region
                    && l.part == e.part.name()
                    && run.same_place(&l.copy.location, &e.path)
                    && holds(&l.copy.value)
            });
            if theirs && !own.is_some_and(holds) {
                self.write.push(k);
            }
        }
        Ok(())
    }

    /// Plans the write of each part added. Refuses instructions with a line
    /// that the library would read as a marker, as an install does.
    // sokf-implements: KIT-22_AC-15
    pub(super) fn plan(&self, plan: &mut Plan) -> Result<()> {
        let run = &self.remaining.run;
        if !self.write.is_empty() {
            run.check_handed()?;
        }
        for &k in &self.write {
            plan_part(run, plan, &self.examined[k], false)?;
        }
        for &k in self.sharing.iter().filter(|k| !self.write.contains(k)) {
            let e = &self.examined[k];
            if e.state != State::Current {
                plan_part(run, plan, e, false)?;
            }
        }
        Ok(())
    }

    /// Records the copies that the library assumes for a value from a version
    /// up to 0.7.1. Does so for each remaining harness that gets another part,
    /// or whose part has something in common with a removed part, when the
    /// harness's table has only such a value. Otherwise,
    /// [`record`](Heirs::record) would replace the value, and the record would
    /// no longer show those copies.
    pub(super) fn assume(&self, record: &mut Record) {
        let run = &self.remaining.run;
        for &k in self.write.iter().chain(&self.sharing) {
            let e = &self.examined[k];
            let (table, name) = (&run.members[e.member].table, e.part.name());
            if record.written(table, name).is_some() {
                continue;
            }
            if let Some(value) = record.value(table, name).cloned() {
                let assumed = copies(run, table, name, &value, Some(e.part));
                if !assumed.is_empty() {
                    record.put(table, name, assumed);
                }
            }
        }
    }

    /// Records each part written as the harness's last copy, followed by the
    /// copies that the harness's table lists and that the uninstall doesn't
    /// remove. Also records each part that has something in common with a
    /// removed part, and, where [`takes_copies`] returns `true`, each edited
    /// part that stays. `plan` has the writes of the parts.
    pub(super) fn record(&self, plan: &Plan, record: &mut Record) {
        let run = &self.remaining.run;
        for (table, name, location, common) in &self.adopted {
            common.adopt(run, record, table, name, location);
        }
        for &k in self.sharing.iter().filter(|k| !self.write.contains(k)) {
            let e = &self.examined[k];
            let (table, name) = (&run.members[e.member].table, e.part.name());
            let after = existing_text(plan, &run.cx.path(&e.path));
            let mut copy = e.written_copy(after.ok().flatten().as_deref());
            let mut others = Vec::new();
            for listed in record
                .written(table, name)
                .into_iter()
                .flat_map(Written::copies)
            {
                if listed.kind == copy.kind && run.same_place(&listed.location, &copy.location) {
                    run.join(name, &mut copy, listed.clone());
                } else {
                    others.push(listed.clone());
                }
            }
            let copies = std::iter::once(copy).chain(others).collect();
            record.put(table, name, copies);
        }
        for &k in &self.write {
            let e = &self.examined[k];
            let (table, name) = (&run.members[e.member].table, e.part.name());
            let gone = |c: &PartCopy| {
                let mut removed = self.removed.iter();
                removed.any(|(kind, at)| *kind == c.kind && run.same_place(at, &c.location))
            };
            let earlier: Vec<PartCopy> = record
                .written(table, name)
                .into_iter()
                .flat_map(Written::copies)
                .filter(|c| !gone(c))
                .cloned()
                .collect();
            let after = existing_text(plan, &run.cx.path(&e.path));
            let copy = e.written_copy(after.ok().flatten().as_deref());
            let copies = std::iter::once(copy).chain(earlier).collect();
            record.put(table, name, copies);
        }
        for (i, name, copy) in &self.kept {
            let table = &run.members[*i].table;
            if takes_copies(record, table, name) {
                let listed: Vec<PartCopy> = record
                    .written(table, name)
                    .into_iter()
                    .flat_map(Written::copies)
                    .cloned()
                    .collect();
                let copies = listed.into_iter().chain([copy.clone()]).collect();
                record.replace(table, name, copies);
            }
        }
    }

    /// A warning for each remaining harness that shared an edited part, which
    /// stays. Gives none for a file part that is neither at the harness's own
    /// place nor recorded for the harness ([`takes_copies`]), because a forced
    /// install of the harness doesn't remove such a part.
    // sokf-implements: KIT-22_AC-14
    pub(super) fn warnings(&self) -> Vec<String> {
        let run = &self.remaining.run;
        let warning = |(i, name, copy): &(usize, String, PartCopy)| {
            let m = &run.members[*i];
            let own = m.profile.part(name).map(Part::location);
            let here = own.is_some_and(|own| run.same_place(&own, &copy.location));
            let is_known =
                copy.kind != CopyKind::Files || takes_copies(&run.record, &m.table, name);
            (here || is_known).then(|| edited_warning(m.harness.id(), &copy.location, name, here))
        };
        self.kept.iter().filter_map(warning).collect()
    }

    /// Ends the marks of the entries that the uninstall writes
    /// ([`Run::end_marks`]). `plan` contains the new text of each file that
    /// the uninstall changes, from which the function reads the ordered rules.
    pub(super) fn end_marks(&self, plan: &Plan, record: &mut Record) {
        let run = &self.remaining.run;
        for &k in self.write.iter().chain(&self.sharing) {
            let e = &self.examined[k];
            let after = existing_text(plan, &run.cx.path(&e.path));
            let copy = e.written_copy(after.ok().flatten().as_deref());
            run.end_marks(record, e.part.name(), &copy);
        }
    }

    /// The result of each part written, by member.
    pub(super) fn results(&self) -> Vec<(usize, PartResult)> {
        let result = |&k: &usize| {
            let e = &self.examined[k];
            let action = match e.part.kind {
                _ if !e.existed => Action::Created,
                Kind::Files { .. } => Action::Rewrote,
                _ => Action::Updated,
            };
            // When the part's content is already the one that the harness
            // needs, the uninstall only records the part.
            let written = e.state != State::Current;
            let part = PartResult {
                part: e.part.name().to_string(),
                state: e.state,
                action: Some(action),
                path: e.path.clone(),
                by: None,
                in_place: false,
            };
            written.then_some((e.member, part))
        };
        let sharing = self.sharing.iter().filter(|k| !self.write.contains(k));
        let all = self.write.iter().chain(sharing);
        all.filter_map(result).collect()
    }
}

impl Remaining {
    /// The result of each harness of `parts`, the parts that the uninstall
    /// writes, by member. Also plans the companion files that these harnesses
    /// need.
    // sokf-implements: KIT-22_AC-9
    pub(super) fn finish(
        &mut self,
        parts: &[(usize, PartResult)],
        plan: &mut Plan,
    ) -> Vec<HarnessResult> {
        for (i, m) in self.run.members.iter_mut().enumerate() {
            m.named = parts.iter().any(|(j, _)| *j == i);
        }
        plan_companions(&mut self.run, plan);
        let mut out = Vec::new();
        for (i, m) in self.run.members.iter().enumerate().filter(|(_, m)| m.named) {
            let parts: Vec<PartResult> = parts
                .iter()
                .filter(|(j, _)| *j == i)
                .map(|(_, p)| p.clone())
                .collect();
            let notes = m.harness.notes(&self.run.context(m), &parts);
            out.push(HarnessResult {
                harness: m.harness.id().to_string(),
                notes: m.created.iter().cloned().chain(notes).collect(),
                parts,
                unsupported: Vec::new(),
                pending: Vec::new(),
            });
        }
        out
    }
}
