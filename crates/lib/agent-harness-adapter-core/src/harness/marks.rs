//! The marks of the entries in settings files. The record marks each entry that
//! counts as the user's. A mark in a table applies to the file that was at the
//! table's path at the last install. After the user puts a link there, the path
//! leads to another file, where the same entry can have another owner. For an
//! MCP server, the recorded place shows which marks are right
//! ([`Run::mark_the_users`]). For every other entry, such as a permission, the
//! marks of a table whose path has no link are right ([`Run::mark_by_path`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use crate::{
    harness::{
        behind_link::{WHOLE, has_places},
        install::Run,
        merge::{Doc, Entry, MergeOp},
        record::{CopyKind, PartCopy, Record, Recorded, Written},
        state::{Found, holds},
        write::resolved,
    },
    integration::SERVERS,
};

/// The entries that a copy in the record lists, with the settings file to which
/// the copy's path leads now.
pub(super) struct Listed<'a> {
    /// The file, with every link in its path resolved.
    place: PathBuf,
    /// Whether the path leads to the file through a link.
    is_linked: bool,
    entries: &'a [Entry],
}

/// Whether the file `doc` has `entry` with its recorded value.
fn is_in(doc: &Doc, entry: &Entry) -> bool {
    entry.find(doc).is_some_and(|value| entry.matches(&value))
}

impl Run {
    /// What each copy of a merge part in the record lists ([`Run::listed_by`]).
    pub(super) fn listed_entries(&self) -> Vec<Listed<'_>> {
        let copies = self.record.all_written().flat_map(Written::copies);
        let merges = copies.filter(|c| c.kind == CopyKind::Merge);
        merges.map(|c| self.listed_by(c)).collect()
    }

    /// What `copy`, a copy of a merge part, lists in the file to which its path
    /// leads now.
    fn listed_by<'a>(&self, copy: &'a PartCopy) -> Listed<'a> {
        Listed {
            place: resolved(&self.cx.path(&copy.location)),
            is_linked: self.linked(&copy.location, WHOLE).is_some(),
            entries: &copy.entries,
        }
    }

    /// Corrects the mark [`Entry::found`] of each entry in `copy`, a copy of
    /// entries for which the record gives no place, such as permissions. `all`
    /// is what each copy of a merge part in the record lists
    /// ([`Run::listed_entries`]).
    ///
    /// A table whose path has no link still describes the file at that path, so
    /// its mark replaces the mark of a table whose path leads there through a
    /// link. The function removes a mark only where both tables list the same
    /// value, because the user might have replaced the tool's file with their
    /// own. Where the tables list different values, it sets the mark only while
    /// the file has the marked value, because the user might also have replaced
    /// their own file with the tool's. A denied command gets the mark where any
    /// table marks it in the same file with the same value, because the agent
    /// could otherwise run what the user denied.
    // sokf-implements: KIT-30_AC-27
    // sokf-implements: KIT-30_AC-28
    pub(super) fn mark_by_path(&self, copy: &mut PartCopy, all: &[Listed<'_>]) {
        if copy.entries.is_empty() {
            return;
        }
        let Listed {
            place, is_linked, ..
        } = self.listed_by(copy);
        let here: Vec<&Listed<'_>> = all.iter().filter(|l| l.place == place).collect();
        let direct = here.iter().filter(|l| !l.is_linked);
        let direct: Vec<&Entry> = direct.flat_map(|l| l.entries).collect();
        let doc = is_linked.then(|| self.doc_at(&copy.location)).flatten();
        let applies = |e: &Entry, to: &Entry| {
            e.is_equal(to) || (e.same_place(to) && doc.as_ref().is_some_and(|doc| is_in(doc, e)))
        };
        for entry in &mut copy.entries {
            if is_linked {
                let is_marked = direct.iter().any(|e| e.found && applies(e, entry));
                let is_the_tools = direct.iter().any(|e| !e.found && e.is_equal(entry));
                entry.found = is_marked || (entry.found && !is_the_tools);
            }
            if entry.is_denied() {
                let mut equal = here.iter().flat_map(|l| l.entries);
                entry.found |= equal.any(|e| e.found && e.is_equal(entry));
            }
        }
    }

    /// The operations of `ops` whose entries a table marks as the user's in the
    /// file at `location`. `ops` are those whose entries an uninstall would
    /// remove because of a value that a version up to 0.7.1 recorded for a
    /// whole part. Such a value doesn't show which of the entries the user
    /// wrote.
    ///
    /// The record gives no place for these entries, so a mark counts only in a
    /// table whose path has no link, or for a denied command, as in
    /// [`Run::mark_by_path`]. It also counts only while the file has the entry
    /// with the marked value.
    // sokf-implements: KIT-30_AC-31
    pub(super) fn marked_among(&self, location: &str, ops: &[MergeOp]) -> Vec<MergeOp> {
        let Some(doc) = self.doc_at(location) else {
            return Vec::new();
        };
        let place = resolved(&self.cx.path(location));
        let all = self.listed_entries();
        let here = all.iter().filter(|l| l.place == place);
        let marked = here.flat_map(|l| l.entries.iter().map(move |e| (e, l.is_linked)));
        let counts = |(e, is_linked): &(&Entry, bool)| {
            e.found && (!is_linked || e.is_denied()) && is_in(&doc, e)
        };
        let marked: Vec<&Entry> = marked.filter(counts).map(|(e, _)| e).collect();
        let is_marked = |op: &&MergeOp| {
            let places = Entry::all_of(op);
            marked
                .iter()
                .any(|e| places.iter().any(|p| e.same_place(p)))
        };
        ops.iter().filter(is_marked).cloned().collect()
    }

    /// Sets the mark [`Entry::found`] of each MCP server in `copy`, a copy of
    /// the part `name`, for the file to which the copy's path leads now:
    ///
    /// - In the source of the servers, every server in the object from which
    ///   the library reads the servers gets the mark.
    /// - In another object or another file, a server gets the mark if a table
    ///   of the record lists it there with the mark. If no table does, but a
    ///   table lists it there with the same value, the function removes the
    ///   mark.
    /// - In every other case, the mark stays as it is, because the user might
    ///   have moved their own file there.
    // sokf-implements: KIT-30_AC-22
    // sokf-implements: KIT-30_AC-24
    pub(super) fn mark_the_users(&self, name: &str, copy: &mut PartCopy) {
        if !has_places(name, copy.kind) || copy.kind != CopyKind::Merge {
            return;
        }
        let in_source = self.is_servers_source(name, &copy.location);
        let there = self.entries_at(&copy.location);
        for entry in &mut copy.entries {
            let is_marked = there.iter().any(|e| e.found && e.same_place(entry));
            let is_the_tools = there.iter().any(|e| !e.found && e.is_equal(entry));
            entry.found = (in_source && entry.is_in_object(SERVERS))
                || is_marked
                || (entry.found && !is_the_tools);
        }
    }

    /// The entries that the tables of the record list in the file to which the
    /// path `location` leads now.
    fn entries_at(&self, location: &str) -> Vec<&Entry> {
        let copies = self.record.all_written().flat_map(Written::copies);
        copies
            .filter(|c| c.kind == CopyKind::Merge && self.is_here(c, WHOLE))
            .filter(|c| self.same_place(&c.location, location))
            .flat_map(|c| &c.entries)
            .collect()
    }

    /// A copy of the MCP servers, the part `name`, made from `value`, which a
    /// version up to 0.7.1 recorded for all the servers together. `ops` are the
    /// servers declared by the tool. The copy lists each of them that the file
    /// at `location` has. A server gets the mark [`Entry::found`] only where a
    /// table lists it there with the mark and with its present content. A mark
    /// with other content doesn't count, because a version up to 0.7.1 might
    /// have written the tool's server over the marked one. So `value` counts
    /// for the tool's servers, but not for the user's.
    ///
    /// Gives `None` when `value` isn't the value of these servers in the file,
    /// or when no table marks a server there with its present content.
    pub(super) fn copy_of_value(
        &self,
        name: &str,
        ops: &[MergeOp],
        location: &str,
        value: &Recorded,
    ) -> Option<PartCopy> {
        let there = self.entries_at(location);
        let doc = self.doc_at(location)?;
        if !there.iter().any(|e| e.found && is_in(&doc, e)) {
            return None;
        }
        let found = ops.iter().filter_map(|op| {
            let found = doc.extract(op).ok().flatten()?;
            Some((Entry::of(op).with(&found), found))
        });
        let (entries, found) = found.unzip();
        if !holds(value, &Found::Entries(found)) {
            return None;
        }
        let mut copy = PartCopy {
            kind: CopyKind::Merge,
            location: location.to_string(),
            value: value.clone(),
            entries,
            places: BTreeMap::new(),
            older: BTreeSet::new(),
            wrote: BTreeMap::new(),
            found: BTreeSet::new(),
        };
        self.renew_places(name, &mut copy);
        for entry in &mut copy.entries {
            entry.found = there.iter().any(|e| e.found && e.is_equal(entry));
        }
        Some(copy)
    }

    /// Ends the mark [`Entry::found`] of each entry that this run wrote, such
    /// as an MCP server or a permission. Where a table of `record` lists the
    /// entry in the same file with the mark, replaces that entry with the
    /// written one, which has no mark. The value changes too, because the
    /// earlier value is that of the user's entry, which the user might restore.
    ///
    /// `written` is the copy of the part `name` that the run wrote. An entry
    /// with the mark in `written` is the user's, and keeps its marks. An entry
    /// that the file had with the same value before the run also keeps them,
    /// because the run didn't write it. Every other entry in `written` is the
    /// tool's from then on, even where a table still lists what the user had
    /// there before.
    // sokf-implements: KIT-30_AC-8
    // sokf-implements: KIT-30_AC-24
    pub(super) fn end_marks(&self, record: &mut Record, name: &str, written: &PartCopy) {
        if written.kind != CopyKind::Merge {
            return;
        }
        let has_places = has_places(name, written.kind);
        let doc = self.doc_at(&written.location);
        let wrote = |w: &&Entry| !w.found && !doc.as_ref().is_some_and(|doc| is_in(doc, w));
        let ours: Vec<&Entry> = written.entries.iter().filter(wrote).collect();
        let tables: Vec<String> = record.harnesses.keys().cloned().collect();
        for table in tables {
            record.change(&table, name, |w| {
                let copies = std::iter::once(&mut w.copy).chain(&mut w.earlier);
                let there = copies.filter(|c| {
                    c.kind == CopyKind::Merge
                        && (!has_places || self.is_here(c, WHOLE))
                        && self.same_place(&c.location, &written.location)
                });
                for entry in there.flat_map(|c| &mut c.entries) {
                    let mut ours = ours.iter().filter(|w| w.same_place(entry));
                    if let Some(own) = ours.next().filter(|_| entry.found) {
                        *entry = (*own).clone();
                    }
                }
            });
        }
    }
}
