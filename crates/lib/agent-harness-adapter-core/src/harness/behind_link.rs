//! The files behind a symbolic link. The user can replace a copy written by the
//! library with a link to the user's own files, which can have the same text.
//! So the record gives the place to which each link led, and lists a file only
//! at that place. This applies to each file of a file part, and to the file of
//! the MCP servers. It doesn't apply to a block or a hook, whose content shows
//! whether it is the tool's. It also doesn't apply to a permission or an entry
//! of a raw part. For these, a mark in the record shows whether the entry is
//! the user's, and the mark in a table whose path has no link is the right one
//! ([`Run::mark_by_path`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use crate::{
    Result,
    fs::{leads_through, one_line, read_text, real, relative, relative_place, shown_whole},
    harness::{
        Part, State,
        entries::Vouching,
        examine::Examined,
        install::Run,
        meaning::{self, Vouch},
        merge::{Doc, Entry, MergeOp},
        one_place::same_text,
        part::Kind,
        planning::{Unlinked, existing_text},
        record::{CopyKind, PartCopy, Record, Recorded, Written},
        write::{Plan, resolved},
    },
    integration::{Item, standard_sources},
};

/// The path in a merge part's copy that stands for the part's one file.
pub(super) const WHOLE: &str = "";

/// Whether the record gives the places of the files of a part with the name
/// `name` and the kind `kind`.
pub(super) fn has_places(name: &str, kind: CopyKind) -> bool {
    kind == CopyKind::Files || (kind == CopyKind::Merge && name == Item::Mcp.as_str())
}

/// The files of the part `part` for which the record gives places, by their
/// paths in the part.
fn files_of(part: &Part) -> Vec<&str> {
    match &part.kind {
        Kind::Files { files, .. } => files.iter().map(|(rel, _)| rel.as_str()).collect(),
        kind if has_places(part.name(), kind.copy_kind()) => vec![WHOLE],
        _ => Vec::new(),
    }
}

/// A file or a directory that a run leaves behind a link.
struct Left {
    /// The path, as a warning gives it.
    path: String,
    /// The place to which the path leads.
    place: PathBuf,
}

/// Whether one of `vouchings` lists the entry that `op` writes. A value without
/// a copy lists no entry, because it is the value of the whole part.
fn lists_entry(vouchings: &[Vouching], op: &MergeOp) -> bool {
    let entry = Entry::of(op);
    let mut listed = vouchings.iter().flat_map(Vouching::lists);
    listed.any(|e| e.same_place(&entry))
}

/// The path of the file `rel` of a part at the path `at`.
fn file_at(at: &Path, rel: &str) -> PathBuf {
    if rel == WHOLE {
        at.to_path_buf()
    } else {
        at.join(rel)
    }
}

/// Whether the file at `path`, which has the path `rel` in its part, has the
/// content of the fingerprint `value`.
pub(super) fn has_content(path: &Path, rel: &str, value: &str) -> bool {
    let text = read_text(path).ok().flatten();
    text.is_some_and(|t| meaning::vouch(value, &meaning::file(rel, &t), None) == Vouch::Holds)
}

impl Run {
    /// The path of the file `rel` of a part at `location`.
    pub(super) fn file(&self, location: &str, rel: &str) -> PathBuf {
        file_at(&self.cx.path(location), rel)
    }

    /// The place to which the file `rel` of a part at `location` leads through
    /// a symbolic link, or `None` when no link on the file's path counts. A
    /// link counts when it is below the scope's root. For a file outside the
    /// root, a link counts when it is at or below a folder that a variable
    /// gives. A link above these, such as `/var` on macOS, doesn't count. A link
    /// before a `..` counts too, although [`Context::path`] leaves it out.
    ///
    /// [`Context::path`]: crate::harness::Context::path
    pub(super) fn linked(&self, location: &str, rel: &str) -> Option<PathBuf> {
        let at = self.cx.path(location);
        let given = self.cx.given_path(location);
        let is_linked = !self.links(&at, rel).is_empty()
            || (given != at && !self.links(&given, rel).is_empty());
        is_linked.then(|| resolved(&self.file(location, rel)))
    }

    /// The last link on the path of the part at `location` that counts for
    /// [`Run::linked`], and through which the path `other` doesn't lead. After
    /// a deletion of this link, `other` still leads to the same file. The last
    /// link, because a link earlier on the path gives the harness other files
    /// too.
    pub(super) fn link_apart_from(&self, location: &str, other: &Path) -> Option<PathBuf> {
        let links = self.links(&self.cx.path(location), WHOLE).into_iter();
        links.rev().find(|link| !leads_through(other, link))
    }

    /// The links on the path of the file `rel` of a part at the path `at` that
    /// count for [`Run::linked`], in the order of the path.
    fn links(&self, at: &Path, rel: &str) -> Vec<PathBuf> {
        let path = file_at(at, rel);
        let root = self.cx.root.as_path();
        let mut out = Vec::new();
        let from = if path.starts_with(root) {
            root.to_path_buf()
        } else {
            let folders = self.given.iter().map(PathBuf::as_path);
            let folder = folders.filter(|f| path.starts_with(f)).min();
            let from = folder.unwrap_or(at);
            if from.is_symlink() {
                out.push(from.to_path_buf());
            }
            from.to_path_buf()
        };
        let Ok(rest) = path.strip_prefix(&from) else {
            return out;
        };
        let mut dir = from.clone();
        for name in rest.components() {
            dir.push(name);
            if dir.is_symlink() {
                out.push(dir.clone());
            }
        }
        out
    }

    /// `place`, a path with every link resolved, in the form of the record.
    pub(super) fn recorded_form(&self, place: &Path) -> String {
        relative_place(&real(&self.cx.root), place)
    }

    /// The places to record for `part` at its location: the place of each file
    /// whose path leads through a link, by the file's path in the part. Leaves
    /// out a place outside the limit of a project's config, because the run
    /// can't write there, and because a commit of the record would publish a
    /// path on the user's machine.
    // sokf-implements: KIT-7_AC-9
    // sokf-implements: KIT-7_AC-10
    pub(super) fn places(&self, part: &Part) -> BTreeMap<String, String> {
        let at = part.location();
        let files = files_of(part).into_iter();
        files
            .filter_map(|rel| Some((rel.to_string(), self.recordable(&at, rel)?)))
            .collect()
    }

    /// The place to record for the file `rel` of a part at `location`, or
    /// `None` when [`Run::places`] leaves the file out.
    pub(super) fn recordable(&self, location: &str, rel: &str) -> Option<String> {
        let place = self.linked(location, rel)?;
        let admits = self.bounds.as_ref().is_none_or(|b| b.contains(&place));
        admits.then(|| self.recorded_form(&place))
    }

    /// Whether `copy` lists its file `rel` at the place to which the file's
    /// path leads now. The place of a path without a link always counts as the
    /// recorded one.
    pub(super) fn is_here(&self, copy: &PartCopy, rel: &str) -> bool {
        self.linked(&copy.location, rel)
            .is_none_or(|place| copy.places.get(rel) == Some(&self.recorded_form(&place)))
    }

    /// Whether a run that removes a link to `target`, a file of a file part,
    /// can also delete `target`: whether any table of the record marks the file
    /// there as created by the library, and the file still has the content of
    /// the mark, even in a forced run. `false` for a file outside the limit of
    /// a project's config, and for one that can be the user's own whatever the
    /// record lists ([`Run::limit_at`]). `link` is the path of the link.
    // sokf-implements: KIT-22_AC-26
    pub(super) fn owns_target(&self, link: &Path) -> bool {
        self.limit_at(link, &real(link)).is_none() && self.has_mark(link)
    }

    /// Whether any table of the record marks the file to which `path` leads as
    /// created by the library, and the file has the content of the mark. `false`
    /// for a file outside the limit of a project's config.
    fn has_mark(&self, path: &Path) -> bool {
        let target = real(path);
        let place = self.recorded_form(&target);
        self.bounds.as_ref().is_none_or(|b| b.contains(&target))
            && self
                .marks()
                .any(|(rel, at, print)| *at == place && has_content(&target, rel, print))
    }

    /// The marks of the run's old record ([`PartCopy::wrote`]), each as the
    /// file's path in its part, its place, and the fingerprint of the content
    /// that the library last wrote there.
    pub(super) fn marks(&self) -> impl Iterator<Item = (&String, &String, &String)> {
        let copies = self.record.all_written().flat_map(Written::copies);
        copies.flat_map(|c| {
            let marks = c.wrote.iter();
            marks.filter_map(|(rel, print)| Some((rel, c.places.get(rel)?, print)))
        })
    }

    /// Sets the marks in `record`, the run's new record, and removes every
    /// other mark. A file behind a link gets a mark in each of these cases:
    ///
    /// - `plan` creates the file, or changes the content ([`same_text`]) of a
    ///   file for which [`Run::has_mark`] is true. The mark then has the
    ///   fingerprint of the new content.
    /// - The old record has a mark for the place of the file, and either the
    ///   file still has the content of the mark, or the new record gives that
    ///   content, as for an edited file that the run leaves, or one to which a
    ///   forced run writes that content again. The mark then stays.
    ///
    /// Any other file can be the user's, so it gets no mark, even when the run
    /// changes its content.
    // sokf-implements: KIT-7_AC-14
    pub(super) fn mark_written(&self, plan: &Plan, record: &mut Record) {
        let written = |path: &Path, rel: &str| {
            let text = existing_text(plan, path).ok().flatten()?;
            let found = read_text(path).ok().flatten();
            let is_new =
                found.is_none_or(|found| !same_text(rel, &found, &text) && self.has_mark(path));
            is_new.then(|| meaning::file(rel, &text).to_string())
        };
        for copy in record.copies_mut() {
            let Recorded::Files(files) = &copy.value else {
                continue;
            };
            let mark = |rel: &String, place: &String| {
                let path = self.file(&copy.location, rel);
                let new = self.is_here(copy, rel).then(|| written(&path, rel));
                new.flatten().or_else(|| {
                    let mut old = self.marks().filter(|(_, at, _)| *at == place);
                    let stays = |rel: &str, print: &String| {
                        files.get(rel) == Some(print) || has_content(&path, rel, print)
                    };
                    old.find_map(|(_, _, print)| stays(rel, print).then(|| print.clone()))
                })
            };
            let places = copy.places.iter();
            let marks = places.filter_map(|(rel, at)| Some((rel.clone(), mark(rel, at)?)));
            copy.wrote = marks.collect();
        }
    }

    /// The places at which `copy` lists its file `rel`, in the form of the
    /// record: the recorded place, and the present place when the file's path
    /// has no link now.
    pub(super) fn listed_places(&self, copy: &PartCopy, rel: &str) -> Vec<String> {
        let own = self.linked(&copy.location, rel).is_none();
        let own = own.then(|| self.recorded_form(&resolved(&self.file(&copy.location, rel))));
        copy.places
            .get(rel)
            .cloned()
            .into_iter()
            .chain(own)
            .collect()
    }

    /// Whether `copy` lists its file `rel` at `place`, a path with every link
    /// resolved.
    pub(super) fn is_listed(&self, copy: &PartCopy, rel: &str, place: &Path) -> bool {
        self.listed_places(copy, rel)
            .contains(&self.recorded_form(place))
    }

    /// Keeps in `copy`, a copy of the part `name`, only the files and the MCP
    /// servers that it lists at the places to which their paths lead now. Then
    /// renews the places of `copy` ([`Run::renew_places`]).
    pub(super) fn settle(&self, name: &str, copy: &mut PartCopy) {
        if !has_places(name, copy.kind) {
            return;
        }
        let from = copy.clone();
        match &mut copy.value {
            Recorded::Files(files) => files.retain(|rel, _| self.is_here(&from, rel)),
            Recorded::One(_) if !self.is_here(&from, WHOLE) => copy.entries.clear(),
            Recorded::One(_) => {}
        }
        self.renew_places(name, copy);
    }

    /// Adds the content of `other` to `to`. Both are copies of the part `name`
    /// at the same place, but their paths can differ. Leaves out each file and
    /// each MCP server that `other` doesn't list at the place to which its path
    /// leads now ([`Run::settle`]).
    pub(super) fn join(&self, name: &str, to: &mut PartCopy, mut other: PartCopy) {
        self.settle(name, &mut other);
        other.location.clone_from(&to.location);
        self.renew_places(name, &mut other);
        to.join(other);
    }

    /// Changes `copy`, which [`Run::only_listed`] gave for the part `name`, to
    /// a copy at `location` that lists each file and each MCP server at its
    /// present place. When `copy` lists one at another place, and it isn't at
    /// the present place, a file keeps its recorded place, and a server is left
    /// out. Otherwise, a later run would treat what the user adds at the
    /// present place as the tool's.
    pub(super) fn place_here(&self, name: &str, location: &str, copy: &mut PartCopy) {
        if !has_places(name, copy.kind) {
            return;
        }
        let from = copy.clone();
        copy.location = location.to_string();
        self.renew_places(name, copy);
        match &from.value {
            Recorded::Files(files) => {
                for rel in files.keys() {
                    let is_there = || self.file(location, rel).exists();
                    if !self.is_here(&from, rel) && !is_there() {
                        match from.places.get(rel) {
                            Some(place) => copy.places.insert(rel.clone(), place.clone()),
                            None => copy.places.remove(rel),
                        };
                    }
                }
            }
            Recorded::One(_) if !self.is_here(&from, WHOLE) => {
                let doc = self.doc_at(location);
                let is_there = |e: &Entry| doc.as_ref().is_some_and(|doc| e.find(doc).is_some());
                copy.entries.retain(is_there);
            }
            Recorded::One(_) => {}
        }
    }

    /// The parsed file at `location`, or `None` when no file is there, or when
    /// the library can't read or parse it.
    pub(super) fn doc_at(&self, location: &str) -> Option<Doc> {
        let text = read_text(&self.cx.path(location)).ok().flatten()?;
        Doc::parse(location, &text).ok()
    }

    /// Corrects the run's record for the links that the user changed since the
    /// last install. Removes the place of each file whose path has no link now,
    /// because the user replaced the link with a file, which then counts at its
    /// path. When the part is a file part, marks this file as found
    /// ([`PartCopy::found`]), because the user can have moved their own file to
    /// the path. Sets no such mark when the copy marks the file behind the link
    /// as created by the library ([`PartCopy::wrote`]). Also corrects the marks
    /// of the entries for which the record gives no place
    /// ([`Run::mark_by_path`]). Keeps the uncorrected record in `stored`, so
    /// that an install or an uninstall saves the corrections even when it
    /// changes nothing else.
    // sokf-implements: KIT-7_AC-16
    pub(super) fn drop_old_places(&mut self) {
        let mut record = self.record.clone();
        let listed = self.listed_entries();
        for (table, parts) in &self.record.harnesses {
            for name in parts.keys() {
                record.change(table, name, |w| {
                    for copy in w.all_mut() {
                        let (location, places) = (&copy.location, &mut copy.places);
                        places.retain(|rel, _| {
                            let is_linked = self.linked(location, rel).is_some();
                            if !is_linked
                                && copy.kind == CopyKind::Files
                                && !copy.wrote.contains_key(rel)
                            {
                                copy.found.insert(rel.clone());
                            }
                            is_linked
                        });
                        if !has_places(name, copy.kind) {
                            self.mark_by_path(copy, &listed);
                        }
                    }
                });
            }
        }
        self.stored = std::mem::replace(&mut self.record, record);
    }

    /// Changes the places of `copy`, a copy of the part `name`, to the places
    /// to which the paths of its files lead now. In a copy of the MCP servers,
    /// also sets the marks of the servers for the present place
    /// ([`Run::mark_the_users`]).
    pub(super) fn renew_places(&self, name: &str, copy: &mut PartCopy) {
        if !has_places(name, copy.kind) {
            return;
        }
        let rels: Vec<String> = match &copy.value {
            Recorded::Files(files) => files.keys().cloned().collect(),
            Recorded::One(_) => vec![WHOLE.to_string()],
        };
        let places = rels.into_iter().filter_map(|rel| {
            let place = self.recordable(&copy.location, &rel)?;
            Some((rel, place))
        });
        copy.places = places.collect();
        self.mark_the_users(name, copy);
    }

    /// Whether `place` is in the standard source of the item `name`, while the
    /// item has another source.
    fn is_in_former_source(&self, name: &str, place: &Path) -> bool {
        let Ok(item) = name.parse::<Item>() else {
            return false;
        };
        let mut standard = standard_sources(self.cx.scope).into_iter();
        let standard = standard.find(|(i, _)| *i == item);
        let Some(((_, standard), source)) = standard.zip(self.integration.source(item)) else {
            return false;
        };
        let standard = resolved(&self.cx.root.join(standard));
        place.starts_with(&standard) && resolved(&source.path) != standard
    }

    /// Whether the file `rel` of the file part `name` at `location` can be the
    /// user's own, whatever the record lists. A file with a text that the tool
    /// declares for the place, for any harness of the run, isn't such a file,
    /// because the integration gives that text, and not only the record.
    // sokf-implements: KIT-30_AC-39
    pub(super) fn is_unproven_file(&self, name: &str, location: &str, rel: &str) -> bool {
        self.limit_of_file(name, location, rel).is_some()
            && !self.has_declared_text(name, &self.file(location, rel))
    }

    /// What a table of the record says of `part` at `location`, which is
    /// `vouching`, without some of its files and MCP servers. Leaves out each
    /// one that the table doesn't list at the place to which its path leads
    /// now, unless it has the tool's content or isn't there. Keeps one that
    /// isn't there, because the user might have removed it. A value recorded by
    /// a version up to 0.7.1 has no place, so it counts at every place except
    /// one in the item's former source, and except the file from which the
    /// library reads the MCP servers. No table counts as listing a file that
    /// can be the user's own whatever the record says
    /// ([`Run::is_unproven_file`]). Where a table marks a server in the file as
    /// the user's, with its present content, the value counts only for the
    /// other servers, and [`Run::copy_of_value`] sets the marks. In every other
    /// copy of the servers, [`Run::mark_the_users`] sets the marks for the
    /// present place.
    // sokf-implements: KIT-3_AC-16
    // sokf-implements: KIT-3_AC-17
    pub(super) fn only_listed(
        &self,
        part: &Part,
        location: &str,
        mut vouching: Vouching,
    ) -> Vouching {
        let is_former = |rel: &str| {
            let place = self.linked(location, rel);
            place.is_some_and(|p| self.is_in_former_source(part.name(), &p))
        };
        let in_source = self.is_in_servers_source(part);
        let counts = |copy: Option<&PartCopy>, rel: &str| match copy {
            Some(copy) => self.is_here(copy, rel),
            None => !in_source && !is_former(rel),
        };
        // sokf-implements: KIT-30_AC-39
        let can_be_users = |rel: &str| self.is_unproven_file(part.name(), location, rel);
        match &part.kind {
            Kind::Files { files, .. } => {
                let copy = vouching.copy.clone();
                let keeps = |rel: &String, value: &mut String| {
                    if counts(copy.as_ref(), rel) && !can_be_users(rel) {
                        return true;
                    }
                    let Ok(Some(text)) = read_text(&self.file(location, rel)) else {
                        return true;
                    };
                    let Some((_, want)) = files.iter().find(|(r, _)| r == rel) else {
                        return false;
                    };
                    let print = meaning::file(rel, want);
                    *value = print.to_string();
                    meaning::same(&meaning::file(rel, &text), &print)
                };
                if let Recorded::Files(values) = &mut vouching.value {
                    values.retain(keeps);
                }
                if let Some(copy) = &mut vouching.copy
                    && let Recorded::Files(values) = &mut copy.value
                {
                    values.retain(keeps);
                }
            }
            Kind::Merge { ops, .. } if has_places(part.name(), CopyKind::Merge) => {
                let copy = vouching.copy.as_ref().filter(|c| c.value == vouching.value);
                if counts(copy, WHOLE) {
                    // A version up to 0.7.1 changes the value, but keeps the
                    // copy that an earlier install recorded. Such a copy counts
                    // only when the value gives no copy, and when the earlier
                    // one lists the file at its present place.
                    if copy.is_none()
                        && let Some(copy) =
                            self.copy_of_value(part.name(), ops, location, &vouching.value)
                    {
                        vouching.copy = Some(copy);
                        return vouching;
                    }
                    vouching.copy = vouching.copy.filter(|c| self.is_here(c, WHOLE));
                } else {
                    let entries = copy.map(|c| self.equal_entries(ops, location, &c.entries));
                    let places = copy.map(|c| c.places.clone());
                    vouching.copy = Some(PartCopy {
                        kind: CopyKind::Merge,
                        location: location.to_string(),
                        value: vouching.value.clone(),
                        entries: entries.unwrap_or_default(),
                        places: places.unwrap_or_default(),
                        older: BTreeSet::new(),
                        wrote: BTreeMap::new(),
                        found: BTreeSet::new(),
                    });
                }
                if let Some(copy) = &mut vouching.copy {
                    self.mark_the_users(part.name(), copy);
                }
            }
            _ => {}
        }
        vouching
    }

    /// Keeps in `ops` only the operations whose entries are the tool's. An
    /// entry is the tool's when it has the operation's value in the file at
    /// `location`, or when one of `vouchings` lists it.
    pub(super) fn keep_ours(&self, location: &str, ops: &mut Vec<MergeOp>, vouchings: &[Vouching]) {
        let doc = self.doc_at(location);
        ops.retain(|op| {
            let found = doc.as_ref().and_then(|doc| doc.extract(op).ok().flatten());
            found.as_ref() == Some(op.value()) || lists_entry(vouchings, op)
        });
    }

    /// The members of `entries` that aren't in the file at `location`, or are
    /// there with the value that one of `ops` writes.
    fn equal_entries(&self, ops: &[MergeOp], location: &str, entries: &[Entry]) -> Vec<Entry> {
        let mut equal = ops.to_vec();
        self.keep_ours(location, &mut equal, &[]);
        let doc = self.doc_at(location);
        let is_there = |e: &Entry| doc.as_ref().is_some_and(|doc| e.find(doc).is_some());
        let is_equal = |e: &Entry| equal.iter().any(|op| Entry::of(op).same_place(e));
        let stays = |e: &&Entry| is_equal(e) || !is_there(e);
        entries.iter().filter(stays).cloned().collect()
    }

    /// The files of `part`, an edited part at `location`, that can be the
    /// user's. The path of such a file leads through a link, none of
    /// `vouchings` lists the file, and its content differs from the tool's. For
    /// a merge part, gives [`WHOLE`] when the part's file has an MCP server
    /// that none of `vouchings` lists and whose value differs from the tool's.
    /// A value without a copy, such as one recorded by a version up to 0.7.1,
    /// lists a file only when the value matches the file's content, and never
    /// lists an MCP server. In a file that can be the user's own whatever the
    /// record says ([`Run::limit_at`]), no server counts as listed.
    pub(super) fn behind(
        &self,
        part: &Part,
        location: &str,
        vouchings: &[Vouching],
    ) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for rel in files_of(part) {
            if self.linked(location, rel).is_none() {
                continue;
            }
            let Some(text) = read_text(&self.file(location, rel))? else {
                continue;
            };
            let is_behind = match &part.kind {
                Kind::Files { files, .. } => {
                    let print = meaning::file(rel, &text);
                    let lists = |v: &Vouching| match &v.value {
                        Recorded::Files(files) => files.get(rel).is_some_and(|value| {
                            v.copy.is_some() || meaning::vouch(value, &print, None) == Vouch::Holds
                        }),
                        Recorded::One(_) => false,
                    };
                    let is_ours = |want: &String| meaning::same(&meaning::file(rel, want), &print);
                    !vouchings.iter().any(lists)
                        && !files.iter().any(|(r, want)| r == rel && is_ours(want))
                }
                Kind::Merge { ops, .. } => {
                    let doc = Doc::parse(location, &text)?;
                    let at = self.cx.path(location);
                    let can_be_users = self.limit_at(&at, &resolved(&at)).is_some();
                    let mut other = false;
                    for op in ops {
                        other |= (can_be_users || !lists_entry(vouchings, op))
                            && doc.extract(op)?.is_some_and(|found| found != *op.value());
                    }
                    other
                }
                _ => false,
            };
            if is_behind {
                out.push(rel.to_string());
            }
        }
        Ok(out)
    }

    /// The warnings about the files of the edited part `e` that are behind a
    /// link ([`Run::behind`]). `uninstall` says whether the run is an
    /// uninstall.
    // sokf-implements: KIT-3_AC-16
    pub(super) fn behind_warnings(&self, e: &Examined<'_>, uninstall: bool) -> Vec<String> {
        if e.state != State::Edited {
            return Vec::new();
        }
        let (id, part) = (self.members[e.member].harness.id(), e.part.name());
        let files = files_of(e.part);
        let all = files.iter().filter(|rel| self.file(&e.path, rel).exists());
        let all: Vec<&str> = all.copied().collect();
        // For a skill with one file, the warning gives the file, not the skill,
        // because the user's skill there can have other files, which an install
        // leaves.
        let left = self.left(&e.path, &all, &e.behind, 2);
        let text = |l: Left| {
            let (path, place) = (one_line(&l.path), self.shown_place(&l.place));
            if uninstall {
                format!(
                    "{id}: {path} ({part}) is left, even with --force: it leads to {place}, where the content differs from what the tool writes; delete it by hand if you don't need it"
                )
            } else {
                format!(
                    "{id}: {path} ({part}) leads to {place}, where the content differs from what the tool writes, and might be your own; install --force {part} replaces it"
                )
            }
        };
        left.into_iter().map(text).collect()
    }

    /// The warnings about the files of `unlinked`, except about a file that
    /// `plan` deletes, such as for the removal of another harness's part.
    // sokf-implements: KIT-22_AC-27
    pub(super) fn unlinked_warnings(&self, plan: &Plan, unlinked: &[Unlinked]) -> Vec<String> {
        let stays = |u: &&Unlinked| plan.pending(&u.place) != Some(None);
        let text = |u: &Unlinked| {
            format!(
                "{}: {} ({}) is removed, but it was a link to {}, which is left: the record doesn't show that the tool created that file and that nobody has changed it since, so it might be your own; delete the file by hand if you don't need it",
                self.members[u.member].harness.id(),
                u.path,
                u.part,
                self.shown_place(&u.place)
            )
        };
        unlinked.iter().filter(stays).map(text).collect()
    }

    /// The warning about a leftover that a run leaves behind a link to `place`,
    /// because the record doesn't list the leftover there. `path` gives the
    /// leftover: a file, a skill's directory, or an entry with its file.
    // sokf-implements: KIT-30_AC-21
    fn left_warning(&self, id: &str, part: &str, path: &str, place: &Path) -> String {
        format!(
            "{id}: {} ({part}) is left: the tool no longer writes it, and it leads to {}, where the content might be your own; delete it by hand if you don't need it",
            one_line(path),
            self.shown_place(place)
        )
    }

    /// The warnings about the files `behind` of a leftover of the part `part`
    /// at `location`, whose files are `all`.
    pub(super) fn left_files_warnings(
        &self,
        id: &str,
        part: &str,
        location: &str,
        all: &[&str],
        behind: &[String],
    ) -> Vec<String> {
        let left = self.left(location, all, behind, 1).into_iter();
        left.map(|l| self.left_warning(id, part, &l.path, &l.place))
            .collect()
    }

    /// The warning about an entry of a leftover, which `entry` gives, in the
    /// file at `location`.
    pub(super) fn left_entry_warning(
        &self,
        id: &str,
        part: &str,
        location: &str,
        entry: &str,
    ) -> String {
        let place = resolved(&self.cx.path(location));
        self.left_warning(id, part, entry, &place)
    }

    /// What the warnings give for the files `behind` of the part at `location`,
    /// whose files are `all`. A skill with at least `least` files, all of them
    /// behind the same link, is given once, by its directory. Every other file
    /// is given by its own path.
    fn left(&self, location: &str, all: &[&str], behind: &[String], least: usize) -> Vec<Left> {
        let place = |rel: &str| resolved(&self.file(location, rel));
        let is_whole = |skill: &str| {
            let is_in = |r: &&&str| r.split('/').next() == Some(skill);
            let files: Vec<&&str> = all.iter().filter(is_in).collect();
            let dir = place(skill);
            let is_left = |r: &&&str| behind.iter().any(|b| b == **r) && place(r).starts_with(&dir);
            files.len() >= least
                && files.iter().all(is_left)
                && self.linked(location, skill).is_some()
        };
        // For each skill, whether it is given by its directory. The map keeps
        // the answer, so that the files of a skill are checked only once.
        let mut skills: BTreeMap<&str, bool> = BTreeMap::new();
        let mut out: Vec<Left> = Vec::new();
        for rel in behind {
            let skill = rel.split_once('/').map(|(skill, _)| skill);
            let whole = skill.filter(|s| *skills.entry(s).or_insert_with(|| is_whole(s)));
            let rel = whole.unwrap_or(rel);
            let path = if rel == WHOLE {
                location.to_string()
            } else {
                format!("{location}/{rel}")
            };
            if !out.iter().any(|l| l.path == path) {
                let place = place(rel);
                out.push(Left { path, place });
            }
        }
        out
    }

    /// `place` as a warning gives it: relative to the root when it is below
    /// the root, or else in the form of [`shown_whole`].
    pub(super) fn shown_place(&self, place: &Path) -> String {
        let home = self.cx.user_root.as_deref().unwrap_or(&self.cx.root);
        relative(&self.cx.root, place)
            .map_or_else(|| shown_whole(home, place), |rel| one_line(&rel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // sokf-tests: KIT-7_AC-9
    #[test]
    fn a_copy_takes_no_server_from_another_place() {
        let op = MergeOp::array_entry(["servers"], "docs");
        let copy = |place: &str, entries| PartCopy {
            kind: CopyKind::Merge,
            location: "mcp.json".into(),
            value: Recorded::One("v".into()),
            entries,
            places: BTreeMap::from([(WHOLE.to_string(), place.to_string())]),
            older: BTreeSet::new(),
            wrote: BTreeMap::new(),
            found: BTreeSet::new(),
        };
        for (place, count) in [("lib/a.json", 1), ("lib/b.json", 0)] {
            let mut to = copy("lib/a.json", Vec::new());
            to.join(copy(place, vec![Entry::of(&op)]));
            assert_eq!(to.entries.len(), count, "{place}");
        }
    }
}
