//! The parts that several harnesses write to one place, such as the hooks of
//! two harnesses whose settings files are one file through a symbolic link.
//! The place can have only one version of each file and of each entry, so the
//! version of one harness counts as current for the other harnesses, and a
//! warning gives each harness whose own version isn't there.
//!
//! The library doesn't merge the versions, because no general rule says which
//! fields a harness accepts from another harness's format. An install that isn't
//! forced leaves the other harness's version, because two installs, each for one
//! of the harnesses, would otherwise replace each other's version without end.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use crate::{
    Result,
    fs::read_text,
    harness::{
        Part, State,
        examine::Examined,
        install::{Covered, Member, Run},
        leftover::{Now, entries_of},
        meaning,
        merge::{Doc, Entry, MergeOp},
        part::Kind,
        record::{PartCopy, Record, Recorded, Written},
        state::{Found, Observed, observe, state},
        write::resolved,
    },
};

/// The places of a part's files, in the order of the files, or the place of the
/// one file into which the part merges. Empty for an external part, and for a
/// region, because every harness's instructions have the same text.
fn places(run: &Run, part: &Part) -> Vec<PathBuf> {
    let at = run.cx.path(&part.location());
    match &part.kind {
        Kind::Files { files, .. } => files
            .iter()
            .map(|(rel, _)| resolved(&at.join(rel)))
            .collect(),
        Kind::Merge { .. } => vec![resolved(&at)],
        Kind::Region { .. } | Kind::External(_) => Vec::new(),
    }
}

/// Whether `a` and `b`, two texts of the file `rel` of a file part, such as a
/// skill's, mean the same, so that an install and `status` take a file with the
/// one text as current when the tool's text is the other. Differences such as
/// the line endings and the layout of Markdown don't count. The last component
/// of `rel`, a path with `/` between its components, gives the format.
pub fn same_text(rel: &str, a: &str, b: &str) -> bool {
    meaning::same(&meaning::file(rel, a), &meaning::file(rel, b))
}

/// The files that the tool declares in the file parts of the harnesses of a run,
/// by the name of the part and the place of the file. Each file is given by the
/// index of its member and the file's index in the part.
pub(super) type DeclaredFiles = BTreeMap<(String, PathBuf), Vec<(usize, usize)>>;

/// The files of the part `name` of `m`, or none when `m` has no such file part.
fn files_in<'a>(m: &'a Member, name: &str) -> &'a [(String, String)] {
    match m.profile.part(name).map(|part| &part.kind) {
        Some(Kind::Files { files, .. }) => files,
        _ => &[],
    }
}

impl Run {
    /// The content of [`FilesByPlace::declared`]. Leaves out each part that the
    /// user declined.
    ///
    /// [`FilesByPlace::declared`]: super::found::FilesByPlace::declared
    fn find_declared_files(&self) -> DeclaredFiles {
        let mut out = DeclaredFiles::new();
        for (i, m) in self.members.iter().enumerate() {
            for part in m.profile.parts() {
                let name = part.name();
                if files_in(m, name).is_empty() || m.refused.iter().any(|r| r == name) {
                    continue;
                }
                for (k, place) in places(self, part).into_iter().enumerate() {
                    let there = out.entry((name.to_string(), place)).or_default();
                    there.push((i, k));
                }
            }
        }
        out
    }

    /// Whether the file at `path` has the text that the tool declares for that
    /// place in the file part `name` of any harness of the run.
    pub(super) fn has_declared_text(&self, name: &str, path: &Path) -> bool {
        let Some(found) = read_text(path).ok().flatten() else {
            return false;
        };
        let all = self
            .files
            .declared
            .get_or_init(|| self.find_declared_files());
        let there = all.get(&(name.to_string(), resolved(path)));
        there.into_iter().flatten().any(|&(i, k)| {
            let (rel, text) = &files_in(&self.members[i], name)[k];
            same_text(rel, &found, text)
        })
    }
}

/// A part that a harness writes itself.
struct Writer<'a> {
    member: usize,
    part: &'a Part,
    /// From [`places`].
    places: Vec<PathBuf>,
}

/// Each part that a harness of a run writes itself, and whose name is also that
/// of a part written by another harness.
pub(super) struct Writers<'a>(Vec<Writer<'a>>);

impl<'a> Writers<'a> {
    /// The parts of the harnesses of `run` that are neither declined nor in
    /// `shared`.
    pub(super) fn of(run: &'a Run, shared: &BTreeMap<(usize, String), Covered>) -> Self {
        let mut by_name: BTreeMap<&str, Vec<(usize, &Part)>> = BTreeMap::new();
        for (i, m) in run.members.iter().enumerate() {
            for part in m.profile.parts() {
                let name = part.name();
                if !m.refused.iter().any(|r| r == name)
                    && !shared.contains_key(&(i, name.to_string()))
                {
                    by_name.entry(name).or_default().push((i, part));
                }
            }
        }
        let several = by_name.into_values().filter(|all| all.len() > 1).flatten();
        let writer = |(member, part)| Writer {
            member,
            part,
            places: places(run, part),
        };
        Writers(several.map(writer).collect())
    }

    /// The part `name` of `member`, and the parts of the same name of the other
    /// harnesses. `None` when no other harness writes such a part.
    fn split(
        &self,
        member: usize,
        name: &'a str,
    ) -> Option<(&Writer<'a>, impl Iterator<Item = &Writer<'a>>)> {
        let own = self
            .0
            .iter()
            .find(|w| w.member == member && w.part.name() == name)?;
        let others = self
            .0
            .iter()
            .filter(move |w| w.member != member && w.part.name() == name);
        Some((own, others))
    }

    /// The files of the part `name` of `member` for which another harness has
    /// another text at the same place, each with that text.
    fn other_files(&self, member: usize, name: &'a str) -> Vec<(usize, &'a str, &'a str)> {
        let mut out = Vec::new();
        for (own, other) in self.pairs(member, name) {
            let (Kind::Files { files: ours, .. }, Kind::Files { files: theirs, .. }) =
                (&own.part.kind, &other.part.kind)
            else {
                continue;
            };
            for ((rel, text), at) in ours.iter().zip(&own.places) {
                let there = other.places.iter().position(|p| p == at);
                if let Some((_, their)) = there.map(|k| &theirs[k])
                    && !same_text(rel, text, their)
                {
                    out.push((other.member, rel.as_str(), their.as_str()));
                }
            }
        }
        out
    }

    /// The operations with which other harnesses write another value to an
    /// entry of the part `name` of `member`. Leaves out ordered rules, which
    /// have the same value for every harness, and operations that only remove
    /// old entries.
    fn other_ops(&self, member: usize, name: &'a str) -> Vec<(usize, &'a MergeOp)> {
        let mut out = Vec::new();
        for (own, other) in self.pairs(member, name) {
            let (Kind::Merge { ops: ours, .. }, Kind::Merge { ops: theirs, .. }) =
                (&own.part.kind, &other.part.kind)
            else {
                continue;
            };
            if own.places != other.places {
                continue;
            }
            let plain = |op: &&MergeOp| op.as_rule().is_none() && !op.expects_nothing();
            for their in theirs.iter().filter(plain) {
                let entry = Entry::of(their);
                let differs =
                    |op: &MergeOp| op.value() != their.value() && Entry::of(op).same_place(&entry);
                if ours.iter().filter(plain).any(differs) {
                    out.push((other.member, their));
                }
            }
        }
        out
    }

    fn pairs(
        &self,
        member: usize,
        name: &'a str,
    ) -> impl Iterator<Item = (&Writer<'a>, &Writer<'a>)> {
        let split = self.split(member, name).into_iter();
        split.flat_map(|(own, others)| others.map(move |other| (own, other)))
    }

    /// The operations of [`other_ops`](Writers::other_ops), for the examination
    /// of the part's entries.
    pub(super) fn ops(&self, member: usize, name: &'a str) -> Vec<&'a MergeOp> {
        let ops = self.other_ops(member, name).into_iter();
        ops.map(|(_, op)| op).collect()
    }

    /// The state of the stale file part `part` of `member` at `path`, and the
    /// files of the part that have another harness's text. The part is current
    /// when all its other files have the text that `member` writes.
    pub(super) fn state_of_files(
        &self,
        run: &Run,
        member: usize,
        part: &'a Part,
        path: &str,
    ) -> Result<(State, Vec<String>)> {
        let others = self.other_files(member, part.name());
        let Kind::Files { files, .. } = &part.kind else {
            return Ok((State::Stale, Vec::new()));
        };
        if others.is_empty() {
            return Ok((State::Stale, Vec::new()));
        }
        let observed = observe(&run.cx, part, path, &run.markers)?;
        let Observed::Present(Found::Files(found)) = &observed else {
            return Ok((State::Stale, Vec::new()));
        };
        let mut want = files.clone();
        let mut theirs = Vec::new();
        for (rel, text) in &mut want {
            let Some((_, there)) = found.iter().find(|(r, _)| r == rel) else {
                continue;
            };
            let mut others = others.iter().filter(|(_, r, _)| r == rel);
            if let Some((.., their)) = others.find(|(.., their)| same_text(rel, there, their)) {
                *text = (*their).to_string();
                theirs.push(rel.clone());
            }
        }
        let (st, _) = state(&observed, &Found::Files(want), None, false);
        Ok(if st == State::Current {
            (st, theirs)
        } else {
            (State::Stale, theirs)
        })
    }

    /// The harnesses given by [`versions`](Writers::versions), and the files
    /// and entries that have their versions. `read` gives the text of a file.
    fn found(
        &self,
        run: &Run,
        member: usize,
        name: &'a str,
        read: &dyn Fn(&Path) -> Option<String>,
    ) -> (Vec<usize>, Common) {
        let (mut out, mut common) = (Vec::new(), Common::default());
        let Some((own, _)) = self.split(member, name) else {
            return (out, common);
        };
        let location = own.part.location();
        let at = run.cx.path(&location);
        for (other, rel, their) in self.other_files(member, name) {
            if let Some(text) = read(&at.join(rel)).filter(|text| same_text(rel, text, their)) {
                let value = meaning::file(rel, &text).to_string();
                common.files.push((rel.to_string(), rel.to_string(), value));
                out.push(other);
            }
        }
        let ops = self.other_ops(member, name);
        if !ops.is_empty()
            && let Some(doc) = read(&at).and_then(|text| Doc::parse(&location, &text).ok())
        {
            for (other, op) in ops {
                let found = doc.extract(op).ok().flatten();
                if found.as_ref() == Some(op.value()) {
                    common.entries.push((op.clone(), Entry::of(op)));
                    out.push(other);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        (out, common)
    }

    /// The other harnesses whose version, different from the version of
    /// `member`, is in a file or an entry of the part `name` of `member`.
    /// `read` gives the text of a file.
    pub(super) fn versions(
        &self,
        run: &Run,
        member: usize,
        name: &'a str,
        read: &dyn Fn(&Path) -> Option<String>,
    ) -> Vec<usize> {
        self.found(run, member, name, read).0
    }

    /// For each file and each entry of a part that has another harness's
    /// version, changes the value in `record` to the value of that version.
    /// When the user then replaces the link between the two harnesses' files
    /// with a separate file, a later run doesn't treat the version as an edit.
    /// An entry that was in the file before the tool stays the user's, so its
    /// value isn't recorded. `read` gives the text of a file.
    pub(super) fn record(
        &self,
        run: &Run,
        read: &dyn Fn(&Path) -> Option<String>,
        record: &mut Record,
    ) {
        for w in &self.0 {
            let (name, table) = (w.part.name(), &run.members[w.member].table);
            let (_, mut found) = self.found(run, w.member, name, read);
            if found.is_empty() {
                continue;
            }
            let location = w.part.location();
            let users: Vec<Entry> = record
                .all_written()
                .flat_map(Written::copies)
                .filter(|c| run.same_place(&c.location, &location))
                .flat_map(|c| c.entries.iter().filter(|e| e.found).cloned())
                .collect();
            let is_users = |e: &Entry| users.iter().any(|u| u.is_equal(e));
            found.entries.retain(|(_, entry)| !is_users(entry));
            found.adopt(run, record, table, name, &location);
        }
    }

    /// A warning for each part of a harness of `run` that has another harness's
    /// version at its place, when the run names at least one of the two
    /// harnesses. Leaves out MCP servers in the object from which the library
    /// reads them, because they get another warning ([`Run::source_warning`]).
    /// `read` gives the text of a file.
    pub(super) fn warnings(
        &self,
        run: &Run,
        read: &dyn Fn(&Path) -> Option<String>,
    ) -> Vec<String> {
        let mut out = Vec::new();
        for w in self.0.iter().filter(|w| !run.is_in_servers_source(w.part)) {
            let name = w.part.name();
            let m = &run.members[w.member];
            for other in self.versions(run, w.member, name, read) {
                let o = &run.members[other];
                if m.named || o.named {
                    let (id, by) = (m.harness.id(), o.harness.id());
                    let location = w.part.location();
                    let theirs = o.profile.part(name).map(Part::location);
                    let step = if theirs.as_ref() == Some(&location) {
                        let variables = [m, o].map(|m| m.harness.folder_variables().first());
                        let names: Vec<&str> = variables.iter().flatten().map(|v| v.name).collect();
                        let names = names.join(" or ");
                        format!("set {names} so that each agent has its own folder")
                    } else {
                        "replace the link between them with a separate file".to_string()
                    };
                    out.push(format!(
                        "{id}: {location} ({name}) has the version of {by}, because both agents use one file, and {id} might not be able to read it: to give each agent its own file, run uninstall for both agents, {step}, and run install again"
                    ));
                }
            }
        }
        out
    }
}

/// Files and entries of a part that another harness's part also has at the same
/// place, with the values found.
#[derive(Default)]
pub(super) struct Common {
    /// For each file, its path in the part, its path in the part whose record
    /// gets the value, and the value to record for its text.
    files: Vec<(String, String, String)>,
    /// The operation of each entry, and the entry with the value found.
    entries: Vec<(MergeOp, Entry)>,
}

impl Common {
    /// The files and entries that belong to both `e`, a part removed by an
    /// uninstall, and `other`, with their values on disk. The uninstall leaves
    /// them.
    pub(super) fn of(run: &Run, e: &Examined<'_>, other: &Part) -> Result<Self> {
        let mut out = Common::default();
        let (ours, theirs) = (places(run, e.part), places(run, other));
        match (&e.part.kind, &other.kind) {
            (Kind::Files { files, .. }, Kind::Files { files: others, .. }) => {
                let there = |at: &PathBuf| theirs.iter().position(|p| p == at);
                for ((rel, _), at) in files.iter().zip(&ours) {
                    if let Some(k) = there(at)
                        && let Some(text) = read_text(at)?
                    {
                        let name = &others[k].0;
                        let value = meaning::file(name, &text).to_string();
                        out.files.push((rel.clone(), name.clone(), value));
                    }
                }
            }
            (Kind::Merge { .. }, Kind::Merge { ops, .. }) if ours == theirs => {
                let Some(text) = read_text(&run.cx.path(&e.path))? else {
                    return Ok(out);
                };
                let doc = Doc::parse(&e.path, &text)?;
                let theirs = entries_of(ops);
                for op in &e.merged.undo {
                    let has = |entry: &Entry| theirs.iter().any(|t| t.same_place(entry));
                    if Entry::all_of(op).iter().any(has)
                        && let Some(value) = doc.extract(op)?
                    {
                        out.entries.push((op.clone(), Entry::of(op).with(&value)));
                    }
                }
            }
            _ => {}
        }
        Ok(out)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.files.is_empty() && self.entries.is_empty()
    }

    /// Adds what `other` has and this doesn't.
    pub(super) fn join(&mut self, other: &Common) {
        for file in &other.files {
            if !self.has_file(&file.0) {
                self.files.push(file.clone());
            }
        }
        for entry in &other.entries {
            if !self.has_op(&entry.0) {
                self.entries.push(entry.clone());
            }
        }
    }

    /// Keeps only the files and entries that the record lists with the same
    /// content for the other part, which is at `location`. `copies` are the
    /// recorded copies of that part, and those at other places don't count.
    pub(super) fn retain_recorded(&mut self, run: &Run, copies: &[&PartCopy], location: &str) {
        let here = copies
            .iter()
            .filter(|c| run.same_place(&c.location, location));
        let here: Vec<&&PartCopy> = here.collect();
        self.files.retain(|(_, rel, value)| {
            let is_file = |c: &&&PartCopy| matches!(&c.value, Recorded::Files(files) if files.get(rel) == Some(value));
            here.iter().any(is_file)
        });
        self.entries.retain(|(_, entry)| {
            let mut entries = here.iter().flat_map(|c| &c.entries);
            entries.any(|e| e.is_equal(entry))
        });
    }

    /// Whether each file and each entry of `part`, the other part, is absent,
    /// has the content that the part's harness writes, or is one of the files
    /// and entries of `self`. The user then edited nothing else in the part.
    /// Always `false` when `part` is neither a file part nor a merge part.
    pub(super) fn explains(&self, run: &Run, part: &Part) -> Result<bool> {
        let location = part.location();
        let at = run.cx.path(&location);
        match &part.kind {
            Kind::Files { files, .. } => {
                for (rel, own) in files {
                    if !self.files.iter().any(|(_, name, _)| name == rel)
                        && read_text(&at.join(rel))?.is_some_and(|text| !same_text(rel, &text, own))
                    {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Kind::Merge { ops, .. } => {
                let Some(text) = read_text(&at)? else {
                    return Ok(true);
                };
                let doc = Doc::parse(&location, &text)?;
                for op in ops {
                    let entry = Entry::of(op);
                    if let Some(value) = doc.extract(op)?
                        && value != *op.value()
                        && !self.entries.iter().any(|(_, e)| e.same_place(&entry))
                    {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Whether the file `rel` of the removed part stays.
    pub(super) fn has_file(&self, rel: &str) -> bool {
        self.files.iter().any(|(own, ..)| own == rel)
    }

    /// Whether the entry that `op` removes stays.
    pub(super) fn has_op(&self, op: &MergeOp) -> bool {
        self.entries.iter().any(|(o, _)| o == op)
    }

    /// Whether everything of `e` in the files stays, including each link at the
    /// path of a file. `now` has the parts that stay.
    pub(super) fn is_all_of(&self, run: &Run, e: &Examined<'_>, now: &Now) -> Result<bool> {
        if self.is_empty() {
            return Ok(false);
        }
        let at = run.cx.path(&e.path);
        match &e.part.kind {
            Kind::Files { files, .. } => Ok(files.iter().all(|(rel, _)| {
                let path = at.join(rel);
                let goes = || path.is_symlink() && !now.leads_through(&path);
                (self.has_file(rel) && !goes()) || !path.exists()
            })),
            Kind::Merge { .. } => {
                let doc = read_text(&at)?
                    .map(|t| Doc::parse(&e.path, &t))
                    .transpose()?;
                let gone = |op: &MergeOp| match &doc {
                    Some(doc) => doc.extract(op).map(|found| found.is_none()),
                    None => Ok(true),
                };
                for op in &e.merged.undo {
                    if !self.has_op(op) && !gone(op)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// In the copy of the part `name` that `table` lists at `location` in
    /// `record`, changes the values of these files and entries to the values
    /// found, which another harness might have written. A later run of the
    /// table's harness then doesn't treat the content as an edit.
    ///
    /// A changed entry keeps its mark [`Entry::found`], so that an entry of the
    /// user's stays the user's. For the MCP servers, [`Run::renew_places`] then
    /// sets the marks for the present place.
    pub(super) fn adopt(
        &self,
        run: &Run,
        record: &mut Record,
        table: &str,
        name: &str,
        location: &str,
    ) {
        record.change(table, name, |w| {
            if !run.same_place(&w.copy.location, location) {
                return;
            }
            // The copy no longer lists what it listed at another place behind a
            // link. If that was every server, the copy lists the servers found.
            let had_entries = !w.copy.entries.is_empty();
            run.settle(name, &mut w.copy);
            if had_entries && w.copy.entries.is_empty() {
                let entries = self.entries.iter().map(|(_, entry)| entry.clone());
                w.copy.entries = entries.collect();
            }
            if let Recorded::Files(files) = &mut w.copy.value {
                for (_, rel, value) in &self.files {
                    files.insert(rel.clone(), value.clone());
                }
            }
            for (_, entry) in &self.entries {
                for own in &mut w.copy.entries {
                    if own.same_place(entry) && !own.has_value_of(entry) {
                        let found = own.found;
                        *own = entry.clone();
                        own.found = found;
                    }
                }
            }
            run.renew_places(name, &mut w.copy);
        });
    }
}
