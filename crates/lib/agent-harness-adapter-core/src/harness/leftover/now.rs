//! What the harnesses of the tool write now. A run compares this with the
//! content that the tool wrote earlier, to find the leftovers. An uninstall
//! also uses it to find the files to leave for the parts that stay.

use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::{Leftover, Leftovers, What, copies, entries_of};
use crate::{
    fs::{links_on, own_place, read_text, real},
    harness::{
        Part,
        elsewhere::Elsewhere,
        install::{Covered, Run},
        merge::Entry,
        part::Kind,
        record::{CopyKind, PartCopy, Recorded, Written},
    },
    integration::{Item, SourceFiles},
};

/// What the harnesses of the tool write now, by the place of each part, with
/// every symbolic link resolved.
#[derive(Default)]
pub(in crate::harness) struct Now {
    /// The files of the file parts.
    files: BTreeSet<PathBuf>,
    /// The paths of these files, with no symbolic link resolved.
    paths: Vec<PathBuf>,
    /// The links on these paths ([`links_on`]), collected at the first use.
    links: OnceCell<BTreeSet<PathBuf>>,
    /// The places of the parts, except external parts and parts whose place
    /// only the record gives.
    parts: Vec<PathBuf>,
    /// The files that contain the tool's block.
    blocks: Vec<PathBuf>,
    /// The files of the merge parts, with their entries.
    merges: Vec<(PathBuf, Vec<Entry>)>,
    /// The places of the parts whose harness loads the source there.
    pub(super) in_place: Vec<PathBuf>,
    /// The sources.
    sources: Vec<PathBuf>,
    /// The files from which the library reads an item.
    source_files: SourceFiles,
    /// The root of the scope.
    root: PathBuf,
    /// The files in the agents' source from which the library reads no agent.
    pub(super) unread_agents: Vec<PathBuf>,
    /// The source of the instructions, when it has no text outside the blocks
    /// of tools.
    pub(super) without_text: Option<PathBuf>,
}

/// Whether the file at `path` contains nothing but whitespace and blocks of
/// tools, even when a block leaves a code fence open or shows a marker in
/// fenced code. `false` when the library can't read the file.
fn has_no_text(run: &Run, path: &Path) -> bool {
    let text = read_text(path).ok().flatten();
    text.is_some_and(|t| run.markers.only_blocks(&t))
}

impl Now {
    /// What every member of `run` and every install in a folder not in use
    /// writes. A shared part writes nothing. A part that the user declined
    /// writes nothing for a named harness, so that the run removes its content.
    /// For any other harness, the part counts as written where the record says,
    /// so that its content stays until a run for that harness. The user's choice
    /// applies to every folder of a harness, and so does this rule.
    pub(in crate::harness) fn of(run: &Run, shared: &BTreeMap<(usize, String), Covered>) -> Self {
        let named = run.members.iter().filter(|m| m.named);
        let named: Vec<&str> = named.map(|m| m.harness.id()).collect();
        Self::with(run, shared, &named, |_| true)
    }

    /// The same as [`Now::of`], for an uninstall from the harnesses with the
    /// ids `named`, which aren't members of `run`. Leaves out each install of
    /// these harnesses whose folder has another path than the folder in use but
    /// is the same directory, because the uninstall removes the files of both
    /// installs.
    pub(in crate::harness) fn without(
        named: &[&str],
        run: &Run,
        shared: &BTreeMap<(usize, String), Covered>,
    ) -> Self {
        let goes = |there: &Elsewhere| there.in_use && named.contains(&there.harness.as_str());
        Self::with(run, shared, named, |there| !goes(there))
    }

    /// What every member of `run` writes, and what each install of
    /// `run.elsewhere` for which `counts` is true writes. `named` are the ids of
    /// the named harnesses.
    fn with(
        run: &Run,
        shared: &BTreeMap<(usize, String), Covered>,
        named: &[&str],
        counts: impl Fn(&Elsewhere) -> bool,
    ) -> Self {
        let source = run.integration.source(Item::Instructions);
        let mut now = Now {
            sources: run.source_paths.iter().map(|p| real(p)).collect(),
            source_files: run.source_files(),
            root: run.cx.root.clone(),
            unread_agents: run.unread_agents(),
            without_text: source
                .map(|s| real(&s.path))
                .filter(|p| has_no_text(run, p)),
            ..Now::default()
        };
        for (i, m) in run.members.iter().enumerate() {
            let covered = |p: &&Part| shared.get(&(i, p.name().to_string()));
            let written = |p: &&Part| covered(p).is_none();
            let in_place = |p: &&Part| covered(p).is_some_and(|c| c.by.is_none());
            let places = m.profile.parts().iter().filter(in_place);
            now.in_place
                .extend(places.map(|p| real(&run.cx.path(&p.location()))));
            let parts = m.profile.parts().iter().filter(written);
            if m.named {
                let parts = parts.filter(|p| !m.declines(p.name()));
                now.add(run, &m.table, &[], Some(parts));
            } else {
                now.add(run, &m.table, &m.refused, Some(parts));
            }
        }
        for there in run.elsewhere.iter().filter(|there| counts(there)) {
            let parts = there.profile.as_ref().map(|p| p.parts().iter());
            match parts {
                Some(parts) if named.contains(&there.harness.as_str()) => {
                    let declines = |p: &&Part| there.declined.iter().any(|d| d == p.name());
                    let parts = parts.filter(|p| !declines(p));
                    now.add(run, &there.table, &[], Some(parts));
                }
                parts => now.add(run, &there.table, &there.declined, parts),
            }
        }
        now
    }

    /// Adds what the harness of `table` writes: each of its `parts` that the
    /// user didn't decline, and the recorded copies of each part that the
    /// user declined. Without `parts`, adds every recorded copy.
    pub(in crate::harness) fn add<'a>(
        &mut self,
        run: &Run,
        table: &str,
        declined: &[String],
        parts: Option<impl Iterator<Item = &'a Part>>,
    ) {
        let recorded = run.record.harnesses.get(table).into_iter().flatten();
        for (name, _) in recorded {
            if parts.is_none() || declined.contains(name) {
                for copy in run
                    .record
                    .written(table, name)
                    .into_iter()
                    .flat_map(Written::copies)
                {
                    self.add_copy(run, copy);
                }
            }
        }
        for part in parts.into_iter().flatten() {
            if !declined.iter().any(|d| d == part.name()) {
                self.add_part(run, part);
            } else if let Some(value) = run.record.value(table, part.name())
                && run.record.written(table, part.name()).is_none()
            {
                for copy in copies(run, table, part.name(), value, Some(part)) {
                    self.add_copy(run, &copy);
                }
            }
        }
    }

    /// Adds what `part` has at its place.
    pub(in crate::harness) fn add_part(&mut self, run: &Run, part: &Part) {
        let at = run.cx.path(&part.location());
        if !matches!(part.kind, Kind::External(_)) {
            self.parts.push(real(&at));
        }
        match &part.kind {
            Kind::Files { files, .. } => {
                self.add_files(files.iter().map(|(rel, _)| at.join(rel)));
            }
            Kind::Region { .. } => self.blocks.push(real(&at)),
            Kind::Merge { ops, .. } => self.merges.push((real(&at), entries_of(ops))),
            Kind::External(_) => {}
        }
    }

    /// Adds the leftovers that stay because another harness needs them.
    pub(in crate::harness) fn add_held(&mut self, run: &Run, left: &Leftovers) {
        for copy in left.list.iter().filter_map(Leftover::held) {
            self.add_copy(run, &copy);
        }
    }

    fn add_copy(&mut self, run: &Run, copy: &PartCopy) {
        let at = run.cx.path(&copy.location);
        match (&copy.kind, &copy.value) {
            (CopyKind::Files, Recorded::Files(files)) => {
                self.add_files(files.keys().map(|rel| at.join(rel)));
            }
            (CopyKind::Region, _) => self.blocks.push(real(&at)),
            (CopyKind::Merge, _) => self.merges.push((real(&at), copy.entries.clone())),
            _ => {}
        }
    }

    fn add_files(&mut self, paths: impl Iterator<Item = PathBuf>) {
        for path in paths {
            self.files.insert(real(&path));
            self.paths.push(path);
        }
        self.links.take();
    }

    /// Whether one of these parts writes to the file at `place`, a path with
    /// every symbolic link resolved, or the file is in a source.
    pub(in crate::harness) fn has(&self, place: &PathBuf) -> bool {
        self.has_file(place, place)
    }

    /// Whether the path of a file of these file parts leads through the
    /// symbolic link at `link`.
    pub(in crate::harness) fn leads_through(&self, link: &Path) -> bool {
        let all = || self.paths.iter().flat_map(|path| links_on(path)).collect();
        own_place(link).is_some_and(|link| self.links.get_or_init(all).contains(&link))
    }

    /// Whether a harness writes the piece `what` of the file at `path` now, or
    /// `what` is the user's own content in a source: a file, or an entry that
    /// the library reads there ([`Run::is_read_entry`]). The tool's block in a
    /// source isn't the user's own content, and
    /// [`pieces`](super::fate::pieces) decides whether it stays. `at` is the
    /// path before the library resolves its symbolic links.
    pub(super) fn uses(&self, run: &Run, what: &What, at: &Path, path: &PathBuf) -> bool {
        match what {
            What::File(_) => self.has_file(at, path),
            What::Block => self.files.contains(path) || self.blocks.contains(path),
            What::Entry(entry) => {
                let is_written = |(at, now): &(PathBuf, Vec<Entry>)| {
                    at == path && now.iter().any(|e| e.same_place(entry))
                };
                run.is_read_entry(entry, path)
                    || self.files.contains(path)
                    || self.merges.iter().any(is_written)
            }
            What::External => false,
        }
    }

    /// Whether one of these parts writes to the file at `path`, or the file is
    /// in a source. A file of a dropped file part also stays when a region or a
    /// merge part writes to it. `at` is the path before the library resolves
    /// its symbolic links.
    fn has_file(&self, at: &Path, path: &PathBuf) -> bool {
        self.is_in_source(at, path)
            || self.files.contains(path)
            || self.blocks.contains(path)
            || self.merges.iter().any(|(at, _)| at == path)
    }

    /// Whether `path` is a source, a file of one, or in the directory of one,
    /// and isn't a second file for an agent that another file gives.
    fn is_in_source(&self, at: &Path, path: &PathBuf) -> bool {
        let roots = std::slice::from_ref(&self.root);
        let is_file = || self.source_files.is_at(roots, at, path);
        (self.sources.iter().any(|s| path.starts_with(s)) || is_file())
            && !self.unread_agents.contains(path)
    }

    /// Whether a part that a harness renders now is at `path`, or `path` is in a
    /// file part's directory. A part that the user declined doesn't count,
    /// because only the record gives its place.
    pub(super) fn is_at(&self, path: &Path) -> bool {
        self.parts.iter().any(|at| path.starts_with(at))
    }
}
