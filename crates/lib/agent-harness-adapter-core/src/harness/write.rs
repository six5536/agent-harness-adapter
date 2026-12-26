//! The writing of a plan: the external parts, then the parts' files (the
//! writes, then the deletions and the directories that they leave empty),
//! then the record.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    Error, Result,
    fs::{make_executable, own_place, place, read_text, real, replace, replace_with, same_dir},
    harness::{Access, Bounds, ExternalPart, FilePermissions, MergeOp, Role},
    integration::SourceFiles,
};

// sokf:begin plan
/// Everything `install` or `uninstall` will write, computed before any
/// write. The plan compares files by their places, because two paths can lead
/// to one file through a symbolic link.
#[derive(Debug, Clone, Default)]
pub(crate) struct Plan {
    /// Each file's full new text, in the order of the profile.
    pub(crate) files: Vec<Write>,
    /// The files that need the permission to execute after the writes.
    pub(crate) executable: Vec<Executable>,
    /// The files to delete.
    pub(crate) deletes: Vec<Deletion>,
    /// The places of the files that the removal of a block or an entry left
    /// with no content, and that the plan doesn't delete, such as the target
    /// of a link.
    pub(crate) emptied: Vec<PathBuf>,
    /// The removals of members and of array entries that other content of their
    /// files might still need after the plan removes a part's entries. Each has
    /// the file's path, the path as a refusal shows it, and the operation.
    pub(crate) needed: Vec<(PathBuf, String, MergeOp)>,
    /// The root, and each folder given by a variable. The directories left
    /// empty by the deletions are removed when they are below the root or
    /// one of these folders. The root and the folders themselves stay.
    pub(crate) prune_roots: Vec<PathBuf>,
    /// The external parts to write, in the order of the profile.
    pub(crate) externals: Vec<Arc<dyn ExternalPart>>,
    /// The external parts to remove, in the order of the profile.
    pub(crate) removals: Vec<Arc<dyn ExternalPart>>,
    /// The record file and its new text, or `None` to delete the file, when
    /// the record changes.
    pub(crate) record: Option<(PathBuf, Option<String>)>,
    /// The limit of a setup from a project's config, or `None` for a plan that
    /// follows every link.
    pub(crate) bounds: Option<Bounds>,
    /// The files from which the library reads an item. The plan deletes none of
    /// them.
    pub(crate) source_files: SourceFiles,
}
// sokf:end plan

/// One write of a [`Plan`].
#[derive(Debug, Clone)]
pub(crate) struct Write {
    /// The path of the first write planned for the file. The run writes the
    /// file through this path.
    pub(crate) path: PathBuf,
    /// The file's place, from [`resolved`].
    place: PathBuf,
    /// The file's full new text.
    pub(crate) text: String,
}

/// One file of a [`Plan`] that needs the permission to execute.
#[derive(Debug, Clone)]
pub(crate) struct Executable {
    path: PathBuf,
    /// The file's place, from [`resolved`].
    place: PathBuf,
}

/// One deletion of a [`Plan`].
#[derive(Debug, Clone)]
pub(crate) struct Deletion {
    pub(crate) path: PathBuf,
    /// The place of the file or the link at the path itself, from [`own`].
    place: PathBuf,
}

/// The place of the file to which `path` leads, or `path` itself when the
/// place can't be resolved.
pub(super) fn resolved(path: &Path) -> PathBuf {
    place(path).unwrap_or_else(|| path.to_path_buf())
}

/// The place of the file or the link at `path` itself, or `path` when the place
/// can't be resolved.
pub(super) fn own(path: &Path) -> PathBuf {
    own_place(path).unwrap_or_else(|| path.to_path_buf())
}

impl Plan {
    /// The planned content of `path`, when a part planned it already:
    /// `Some(None)` for a planned deletion.
    #[expect(
        clippy::option_option,
        reason = "the three states are not planned, a planned deletion, and a planned text"
    )]
    pub(crate) fn pending(&self, path: &Path) -> Option<Option<&str>> {
        if self.deletes.is_empty() && self.files.is_empty() {
            return None;
        }
        let (place, own) = (resolved(path), own(path));
        let mut deletes = self.deletes.iter();
        if deletes.any(|d| d.place == place || d.place == own) {
            return Some(None);
        }
        let write = self.files.iter().find(|w| w.place == place);
        write.map(|w| Some(w.text.as_str()))
    }

    /// The path of each file that the plan writes or deletes.
    pub(crate) fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        let writes = self.files.iter().map(|w| &w.path);
        writes.chain(self.deletes.iter().map(|d| &d.path))
    }

    /// Whether the plan changes nothing.
    pub(crate) fn is_empty(&self) -> bool {
        self.record.is_none()
            && self.files.is_empty()
            && self.executable.is_empty()
            && self.deletes.is_empty()
            && self.externals.is_empty()
            && self.removals.is_empty()
    }

    /// Plans a write, which replaces an earlier plan for the same place.
    // sokf-implements: KIT-7_AC-1
    pub(crate) fn set(&mut self, path: PathBuf, text: String) {
        let (place, own) = (resolved(&path), own(&path));
        self.deletes.retain(|d| d.place != place && d.place != own);
        self.emptied.retain(|p| *p != place);
        match self.files.iter_mut().find(|w| w.place == place) {
            Some(write) => write.text = text,
            None => self.files.push(Write { path, place, text }),
        }
    }

    /// Plans to make the file at `path` executable.
    pub(crate) fn make_executable(&mut self, path: PathBuf) {
        let place = resolved(&path);
        self.executable.push(Executable { path, place });
    }

    /// Drops the plan to make the file at `path` executable.
    pub(crate) fn keep_permissions(&mut self, path: &Path) {
        let place = resolved(path);
        self.executable.retain(|e| e.place != place);
    }

    /// Whether the library reads an item or its text from the file at `path`.
    pub(super) fn is_source_file(&self, path: &Path) -> bool {
        let to = real(path);
        self.source_files.is_at(&self.prune_roots, path, &to)
    }

    /// Plans a deletion, which replaces an earlier plan for the same place. A
    /// file from which the library reads an item or its text stays, and so does
    /// a link to one.
    // sokf-implements: KIT-22_AC-19
    pub(crate) fn delete(&mut self, path: PathBuf) {
        if self.is_source_file(&path) {
            return;
        }
        let place = own(&path);
        let replaced = self
            .files
            .extract_if(.., |w| w.place == place || w.path == path);
        let written = replaced.map(|w| w.path).filter(|w| own(w) == place);
        let mut paths: Vec<PathBuf> = written.collect();
        paths.push(path);
        self.emptied.retain(|p| *p != place);
        // The plan keeps each path to the same file, including the path of a
        // write that the deletion replaces, because the run also removes the
        // empty directories above each of these paths.
        for path in paths {
            if !self.deletes.iter().any(|d| d.path == path) {
                let place = place.clone();
                self.deletes.push(Deletion { path, place });
            }
        }
    }

    /// Plans the deletion of a file that contains nothing after the removal of
    /// a block or an entry, which replaces an earlier plan for the same place.
    /// If the file is a link, the link stays, and the plan writes `left`, the
    /// text left by the removal, to the link's target, because the deletion of
    /// the link would leave the block or the entry in the target. The plan also
    /// writes `left` to a file from which the library reads an item or its text.
    // sokf-implements: KIT-22_AC-2
    // sokf-implements: KIT-22_AC-17
    // sokf-implements: KIT-32_AC-7
    pub(crate) fn empty(&mut self, path: PathBuf, left: String) {
        if path.is_symlink() || self.is_source_file(&path) {
            let place = resolved(&path);
            self.set(path, left);
            self.emptied.push(place);
        } else {
            self.delete(path);
        }
    }

    /// Plans the deletion of the file at `path` when an earlier removal through
    /// another path left the file with no content, or planned its deletion, and
    /// `path` itself isn't a link. The run then leaves each link to the file,
    /// and also removes the empty directories above `path`.
    // sokf-implements: KIT-22_AC-2
    // sokf-implements: KIT-22_AC-17
    pub(crate) fn delete_emptied(&mut self, path: PathBuf) {
        let place = resolved(&path);
        let is_empty =
            self.emptied.contains(&place) || self.deletes.iter().any(|d| d.place == place);
        if is_empty && !path.is_symlink() {
            self.delete(path);
        }
    }
}

/// Whether the file at `path` already contains exactly `text`.
pub(crate) fn is_unchanged(path: &Path, text: &str) -> bool {
    read_text(path).ok().flatten().as_deref() == Some(text)
}

/// Writes `text` to `path` with [`replace`], unless the file already
/// contains exactly `text`. With `bounds`, the function writes to the place
/// that they give for `path`, a file in the role `role`. A file that doesn't
/// exist yet gets the permissions that `permissions` lists for it, if any.
// sokf-implements: KIT-4_AC-16
// sokf-implements: KIT-7_AC-1
// sokf-implements: KIT-32_AC-8
fn write_if_changed(
    bounds: Option<&Bounds>,
    permissions: &FilePermissions,
    path: &Path,
    text: &str,
    role: Role,
) -> Result<()> {
    if is_unchanged(path, text) {
        return Ok(());
    }
    let place = match bounds {
        Some(b) => b.admit(path, Access::Content, role)?,
        None => resolved(path),
    };
    match permissions.get(&place).filter(|_| !place.exists()) {
        Some(given) => replace_with(&place, text.as_bytes(), Some(given.clone())),
        None => replace(&place, text.as_bytes()),
    }
}

/// Writes the plan: first the external parts, then the files in order, then
/// the record. The external parts come first because they run other
/// programs, which are the likeliest to fail, so that a failure leaves
/// every file as found. A file that already contains its text stays as it
/// is. For a plan with bounds, the function checks the place of each file
/// again, because a link can change after the first check. `permissions` lists
/// the permissions of the files that the plan creates.
// sokf-implements: KIT-6_AC-2
// sokf-implements: KIT-22_AC-8
pub(crate) fn apply_plan(plan: &Plan, permissions: &FilePermissions) -> Result<()> {
    let bounds = plan.bounds.as_ref();
    for ext in &plan.externals {
        ext.write()?;
    }
    for ext in &plan.removals {
        ext.remove()?;
    }
    for write in &plan.files {
        write_if_changed(bounds, permissions, &write.path, &write.text, Role::Part)?;
    }
    for Executable { path, .. } in &plan.executable {
        match bounds {
            Some(b) => make_executable(&b.admit(path, Access::Content, Role::Part)?)?,
            None => make_executable(path)?,
        }
    }
    for deletion in &plan.deletes {
        delete(bounds, &deletion.path, Role::Part)?;
    }
    for deletion in &plan.deletes {
        prune(plan, &deletion.path);
    }
    match &plan.record {
        Some((path, Some(text))) => {
            write_if_changed(bounds, permissions, path, text, Role::Record)?;
        }
        Some((path, None)) => {
            delete(bounds, path, Role::Record)?;
            prune(plan, path);
        }
        None => {}
    }
    Ok(())
}

/// Deletes the file at `path`, and succeeds when the file is already gone. The
/// deletion of a link leaves the link's target. With `bounds`, the function
/// first checks the place that they give for `path`.
fn delete(bounds: Option<&Bounds>, path: &Path, role: Role) -> Result<()> {
    if let Some(b) = bounds
        && path.symlink_metadata().is_ok()
    {
        b.admit(path, Access::Whole, role)?;
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::io(path, e)),
    }
}

/// Removes each empty directory above `path`, a file deleted by `plan`. The
/// function stops at the first directory that isn't empty, is a link, is
/// outside the plan's bounds, or is one of the plan's roots or outside all of
/// them.
// sokf-implements: KIT-22_AC-1
// sokf-implements: KIT-29_AC-10
fn prune(plan: &Plan, path: &Path) {
    let roots = &plan.prune_roots;
    let mut dir = path.parent();
    while let Some(d) = dir {
        if !d.symlink_metadata().is_ok_and(|m| m.is_dir())
            || !plan.bounds.as_ref().is_none_or(|b| b.holds(d))
            || !roots.iter().any(|r| d.starts_with(r))
            || roots.iter().any(|r| same_dir(d, r))
            || fs::remove_dir(d).is_err()
        {
            return;
        }
        dir = d.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Error, test_support::temp_dir};

    #[test]
    fn a_plan_replaces_an_earlier_write_to_the_same_path() {
        let mut plan = Plan::default();
        plan.set("/a".into(), "1".into());
        plan.set("/b".into(), "2".into());
        plan.set("/a".into(), "3".into());
        assert_eq!(plan.pending(Path::new("/a")), Some(Some("3")));
        assert_eq!(plan.pending(Path::new("/c")), None);
        assert_eq!(plan.files.len(), 2);
        // A deletion replaces a write, and a write a deletion.
        plan.delete("/a".into());
        plan.delete("/a".into());
        assert_eq!(plan.pending(Path::new("/a")), Some(None));
        assert_eq!((plan.files.len(), plan.deletes.len()), (1, 1));
        plan.set("/a".into(), "4".into());
        assert_eq!(plan.pending(Path::new("/a")), Some(Some("4")));
        assert!(plan.deletes.is_empty(), "{:?}", plan.deletes);
    }

    // Two paths can lead to one file through a link, even when the file doesn't
    // exist yet.
    // sokf-tests: KIT-7_AC-1
    // sokf-tests: KIT-22_AC-17
    #[cfg(unix)]
    #[test]
    fn a_plan_compares_the_places_of_files() {
        let dir = temp_dir("write-places");
        let (link, file) = (dir.join("link"), dir.join("file"));
        std::os::unix::fs::symlink("file", &link).unwrap();
        std::os::unix::fs::symlink(".", dir.join("d")).unwrap();
        let mut plan = Plan::default();
        plan.set(link.clone(), "1".into());
        assert_eq!(plan.pending(&file), Some(Some("1")));
        plan.set(dir.join("d/file"), "2".into());
        assert_eq!(plan.files.len(), 1);
        assert_eq!(plan.files[0].path, link);
        assert_eq!(plan.pending(&link), Some(Some("2")));
        // The deletion of the file replaces the write, even at another path.
        plan.delete(dir.join("d/file"));
        assert!(plan.files.is_empty(), "{:?}", plan.files);
        assert_eq!(plan.pending(&link), Some(None));
        // The deletion of a link leaves a write to its target.
        let mut plan = Plan::default();
        plan.set(file.clone(), "3".into());
        plan.delete(link.clone());
        assert_eq!(plan.pending(&file), Some(Some("3")));
        // A removal at the real path of a file emptied through a link deletes
        // the file.
        let mut plan = Plan::default();
        plan.empty(link.clone(), String::new());
        plan.delete_emptied(link.clone());
        assert_eq!(plan.pending(&link), Some(Some("")));
        plan.delete_emptied(file.clone());
        assert_eq!(plan.pending(&link), Some(None));
        // A file with a later write is no longer an emptied file, so it stays.
        let mut plan = Plan::default();
        plan.empty(link.clone(), String::new());
        plan.set(link, "4".into());
        plan.delete_emptied(file.clone());
        assert_eq!(plan.pending(&file), Some(Some("4")));
        fs::remove_dir_all(&dir).unwrap();
    }

    // sokf-tests: KIT-22_AC-1
    #[test]
    fn deletions_take_the_directories_they_empty() {
        let dir = temp_dir("write-delete");
        let skill = dir.join(".claude/skills/t/SKILL.md");
        let other = dir.join(".claude/settings.json");
        let record = dir.join(".tool/harness.toml");
        for f in [&skill, &other, &record] {
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, "x").unwrap();
        }
        let mut plan = Plan {
            prune_roots: vec![dir.clone()],
            record: Some((record.clone(), None)),
            ..Plan::default()
        };
        plan.delete(skill.clone());
        plan.delete(dir.join("gone/already.md"));
        apply_plan(&plan, &FilePermissions::new()).unwrap();
        assert!(!dir.join(".claude/skills").exists());
        assert!(other.exists(), "a directory still holding a file stays");
        assert!(!dir.join(".tool").exists());
        assert!(dir.exists(), "the root stays");
        fs::remove_dir_all(&dir).unwrap();
    }

    // sokf-tests: KIT-7_AC-1
    #[test]
    fn writes_files_and_record_creating_directories() {
        let dir = temp_dir("write");
        let mut plan = Plan {
            record: Some((dir.join(".tool/harness.toml"), Some("r\n".into()))),
            ..Plan::default()
        };
        plan.set(dir.join(".claude/skills/t/SKILL.md"), "s\n".into());
        apply_plan(&plan, &FilePermissions::new()).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join(".claude/skills/t/SKILL.md")).unwrap(),
            "s\n"
        );
        assert_eq!(
            fs::read_to_string(dir.join(".tool/harness.toml")).unwrap(),
            "r\n"
        );
        let before = fs::metadata(dir.join(".tool/harness.toml"))
            .unwrap()
            .modified()
            .unwrap();
        apply_plan(&plan, &FilePermissions::new()).unwrap();
        assert_eq!(
            fs::metadata(dir.join(".tool/harness.toml"))
                .unwrap()
                .modified()
                .unwrap(),
            before
        );
        // A parent directory can't be created where a file is.
        let path = dir.join(".tool/harness.toml/x");
        let e =
            write_if_changed(None, &FilePermissions::new(), &path, "x", Role::Part).unwrap_err();
        assert!(matches!(e, Error::Io { .. }), "{e}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[derive(Debug)]
    struct Failing;

    impl ExternalPart for Failing {
        fn location(&self) -> String {
            "failing".into()
        }
        fn expected(&self) -> String {
            String::new()
        }
        fn observe(&self) -> Result<Option<String>> {
            Ok(None)
        }
        fn write(&self) -> Result<()> {
            Err(Error::Refused("could not run it".into()))
        }
    }

    // sokf-tests: KIT-6_AC-2
    #[test]
    fn a_failing_external_part_leaves_every_file_as_found() {
        let dir = temp_dir("write-external");
        let mut plan = Plan {
            externals: vec![Arc::new(Failing)],
            record: Some((dir.join("r.toml"), Some("r\n".into()))),
            ..Plan::default()
        };
        plan.set(dir.join("a.md"), "a\n".into());
        let e = apply_plan(&plan, &FilePermissions::new()).unwrap_err();
        assert_eq!(e.to_string(), "could not run it");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
