//! The files that can be the user's. An install lists a file in the record only
//! after it wrote the file or found the tool's text in it, so a file that no
//! table lists can be the user's. A listed file can be the user's too, because
//! an install records a file with the tool's text as its own, whether it
//! created the file or only found it. For a file that the record lists only
//! behind a link, the marks in [`PartCopy::wrote`] show whether the library
//! created it. For any other listed file, the marks in [`PartCopy::found`] show
//! whether an install only found it. At a path without a link, the record marks
//! the found files, not the created ones, because no earlier version marked a
//! file that it created there.
//!
//! The module also contains indexes in which a run looks up a file by its
//! place.
//!
//! [`PartCopy::wrote`]: crate::harness::record::PartCopy::wrote
//! [`PartCopy::found`]: crate::harness::record::PartCopy::found

use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use crate::{
    fs::{read_text, real},
    harness::{
        install::Run,
        leftover::every_copy,
        meaning::{self, Vouch},
        one_place::{DeclaredFiles, same_text},
        planning::existing_text,
        record::{PartCopy, Record, Recorded},
        write::Plan,
    },
};

/// A file that a table of the record lists at a place.
#[derive(Debug)]
pub(super) struct Listed {
    /// The file's path in its part.
    rel: String,
    /// The fingerprint of the file's content.
    value: String,
    /// Whether the path of the file leads through a link.
    is_linked: bool,
    /// Whether the table marks the file as found.
    is_found: bool,
    /// Whether the file is in [`PartCopy::older`] of the table's copy, because a
    /// version up to 0.7.1 might have recorded it.
    pub(super) is_older: bool,
    /// Whether the record leaves out this place, so that
    /// [`Run::is_listed`] is false for it.
    is_left_out: bool,
}

impl Listed {
    /// Whether the table lists the file with the content `text`.
    pub(super) fn has(&self, text: &str) -> bool {
        has(&self.rel, text, &self.value)
    }
}

/// The files that a run looks up by their places, because a search through every
/// file for each file would be slow for a part with many files. The run builds
/// each map only once, at its first use.
#[derive(Debug, Default)]
pub(super) struct FilesByPlace {
    /// The files that the tables of the run's old record list, by their places
    /// in the form of the record.
    listed: OnceCell<BTreeMap<String, Vec<Listed>>>,
    /// The files that the tool declares for the harnesses of the run.
    pub(super) declared: OnceCell<DeclaredFiles>,
}

/// The places at which the tables of a run's new record list files, in the form
/// of the record. When the planning adds a file to the record, it also adds the
/// file's places here.
#[derive(Debug, Default)]
pub(super) struct FilePlaces(BTreeSet<String>);

impl FilePlaces {
    /// The places of every file of `copies`.
    pub(super) fn of<'a>(run: &Run, copies: impl Iterator<Item = &'a PartCopy>) -> Self {
        let mut out = FilePlaces::default();
        for copy in copies {
            if let Recorded::Files(files) = &copy.value {
                out.add(run, copy, files.keys());
            }
        }
        out
    }

    /// Adds the places of the files `rels` of `copy`.
    pub(super) fn add<'a>(
        &mut self,
        run: &Run,
        copy: &PartCopy,
        rels: impl Iterator<Item = &'a String>,
    ) {
        self.0
            .extend(rels.flat_map(|rel| run.listed_places(copy, rel)));
    }

    /// Whether a table lists a file at `place`, a path with every link resolved.
    pub(super) fn has(&self, run: &Run, place: &Path) -> bool {
        self.0.contains(&run.recorded_form(place))
    }
}

/// Whether `text`, the content of a file with the path `rel` in its part, has
/// the fingerprint `value`.
fn has(rel: &str, text: &str, value: &str) -> bool {
    meaning::vouch(value, &meaning::file(rel, text), None) == Vouch::Holds
}

impl Run {
    /// The files that the tables of the run's old record list at `place`, a
    /// path with every link resolved. A file whose place the record leaves out
    /// is among them when its path leads to `place` now.
    fn listed_at(&self, place: &Path) -> &[Listed] {
        let all = self.files.listed.get_or_init(|| self.find_listed_files());
        let there = all.get(&self.recorded_form(place));
        there.map_or(&[], Vec::as_slice)
    }

    /// The files for which [`Run::is_listed`] is true at `place`, a path with
    /// every link resolved, in all the tables of the run's old record.
    pub(super) fn files_listed_at(&self, place: &Path) -> impl Iterator<Item = &Listed> {
        self.listed_at(place).iter().filter(|f| !f.is_left_out)
    }

    /// Whether the path of the file `rel` of a part at `location` leads through
    /// a link to a place that the record leaves out ([`Run::places`]).
    fn is_left_out(&self, location: &str, rel: &str) -> bool {
        self.linked(location, rel).is_some() && self.recordable(location, rel).is_none()
    }

    /// The content of [`FilesByPlace::listed`]. A file whose place the record
    /// leaves out counts as listed at the place to which its path leads now.
    fn find_listed_files(&self) -> BTreeMap<String, Vec<Listed>> {
        let mut out: BTreeMap<String, Vec<Listed>> = BTreeMap::new();
        for copy in every_copy(self) {
            let Recorded::Files(files) = &copy.value else {
                continue;
            };
            for (rel, value) in files {
                let is_linked = self.linked(&copy.location, rel).is_some();
                let places = self.listed_places(&copy, rel).into_iter();
                let left_out = self.is_left_out(&copy.location, rel);
                let left_out =
                    left_out.then(|| self.recorded_form(&real(&self.file(&copy.location, rel))));
                let places = places.map(|place| (place, false));
                for (place, is_left_out) in places.chain(left_out.map(|place| (place, true))) {
                    out.entry(place).or_default().push(Listed {
                        rel: rel.clone(),
                        value: value.clone(),
                        is_linked,
                        is_found: copy.found.contains(rel),
                        is_older: copy.older.contains(rel),
                        is_left_out,
                    });
                }
            }
        }
        out
    }

    /// Sets every mark for a file in `record`, the run's new record
    /// ([`Run::mark_written`], [`Run::mark_found`]).
    pub(super) fn mark_files(&self, plan: &Plan, record: &mut Record) {
        self.mark_written(plan, record);
        self.mark_found(plan, record);
    }

    /// Sets the marks for the files that the library found
    /// ([`PartCopy::found`]) in `record`, the run's new record, and removes
    /// every other such mark. A file gets a mark when it was there before the
    /// run, `plan` doesn't change its content ([`same_text`]), and one of these
    /// is true:
    ///
    /// - Its path has no link, the old record lists a file at that place, and
    ///   the file can be the user's ([`Run::can_be_the_users`]).
    /// - Its path has no link, no table of the old record lists a file at that
    ///   place, and the file has the content that `record` lists for it.
    /// - Its path leads through a link to a place that the record leaves out
    ///   ([`Run::places`]), and the old record marks the file as found. The same
    ///   applies when the old record doesn't list the file, and the file has the
    ///   content that `record` lists for it. The mark counts after the user
    ///   replaces the link with the file.
    ///
    /// A missing file keeps the mark of the old record when `plan` doesn't write
    /// the file, because the user can put it back.
    ///
    /// [`PartCopy::found`]: crate::harness::record::PartCopy::found
    // sokf-implements: KIT-7_AC-16
    // sokf-implements: KIT-7_AC-17
    fn mark_found(&self, plan: &Plan, record: &mut Record) {
        for copy in record.copies_mut() {
            let Recorded::Files(files) = &copy.value else {
                continue;
            };
            let is_found = |rel: &str, value: &str| {
                let path = self.file(&copy.location, rel);
                let there = self.listed_at(&real(&path));
                let before = read_text(&path).ok().flatten();
                let after = existing_text(plan, &path).ok().flatten();
                let (Some(before), Some(after)) = (&before, &after) else {
                    let stays = before.is_none() && after.is_none();
                    return stays && there.iter().any(|f| f.is_found);
                };
                if !same_text(rel, before, after) {
                    return false;
                }
                let is_left_out = self.is_left_out(&copy.location, rel);
                if self.linked(&copy.location, rel).is_some() && !is_left_out {
                    false
                } else if there.is_empty() {
                    has(rel, before, value)
                } else if is_left_out {
                    there.iter().any(|f| f.is_found)
                } else {
                    self.can_be_the_users(&copy.location, rel)
                }
            };
            let found = files.iter().filter(|(rel, value)| is_found(rel, value));
            copy.found = found.map(|(rel, _)| rel.clone()).collect();
        }
    }

    /// Whether the file `rel` of a file part at `location` can be the user's.
    /// `false` for a file whose own path is a link, because the removal of such
    /// a file leaves the file to which the link leads ([`Run::owns_target`]).
    ///
    /// For any other file, the first of these cases that applies gives the
    /// result:
    ///
    /// - `true` when a table marks the file as found.
    /// - `true` when no table lists it and `location` leads to it without a
    ///   link.
    /// - `false` when a table lists it at a path without a link.
    /// - `true` when no table marks it as created by the library.
    /// - `false` when the file has the content of such a mark, or has content
    ///   that no table lists, which means that someone changed the file.
    /// - `true` otherwise, because the user can have written the file's present
    ///   content both there and in the source.
    // sokf-implements: KIT-30_AC-36
    pub(super) fn can_be_the_users(&self, location: &str, rel: &str) -> bool {
        let path = self.file(location, rel);
        if path.is_symlink() {
            return false;
        }
        let there = self.listed_at(&real(&path));
        if there.iter().any(|f| f.is_found) {
            return true;
        }
        if there.is_empty() && self.linked(location, rel).is_none() {
            return true;
        }
        if there.iter().any(|f| !f.is_linked) {
            return false;
        }
        let text = read_text(&path).ok().flatten();
        let has = |rel: &str, value: &str| text.as_ref().is_some_and(|t| has(rel, t, value));
        let place = self.recorded_form(&real(&path));
        let mut marks = self.marks().filter(|(_, at, _)| **at == place).peekable();
        marks.peek().is_none()
            || (!marks.any(|(rel, _, print)| has(rel, print))
                && there.iter().any(|f| has(&f.rel, &f.value)))
    }
}
