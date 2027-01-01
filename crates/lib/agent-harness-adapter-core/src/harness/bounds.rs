//! The limit of a setup from a project's config: the setup changes only what
//! a commit to the project's repository could change, because the config and
//! the links of a clone can come from someone else. A tool's own setup follows
//! the user's links, because the tool chooses what it writes.
//!
//! The limit is the repository, not the config's root, so that a package of a
//! monorepo can link its `.claude` to a folder that several packages share. A
//! place outside the limit refuses the whole run, because an install without one
//! of its parts would report a setup that isn't there.

use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fmt::Write as _,
    path::{Component, Path, PathBuf},
};

use crate::{
    Error, Result,
    fs::{one_line, own_place, place, shown, shown_whole},
    harness::{
        State,
        examine::Examined,
        file::render_files,
        install::Run,
        part::Kind,
        write::{Plan, is_unchanged},
    },
    manifest,
};

/// The limit of a setup from a project's config. For a tool's own setup, it
/// limits only the leftovers that a run removes ([`Run::limit`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Bounds {
    /// The config's root, as the run gives it.
    root: PathBuf,
    /// The directory of the project's repository, with every link resolved.
    repository: PathBuf,
    /// The home directory, with every link resolved.
    home: PathBuf,
    /// The directory of a repository that contains the root but doesn't count,
    /// with every link resolved, and the reason not to trust its `.git`. `None`
    /// when there is no such repository.
    untrusted: Option<(PathBuf, String)>,
    /// The place of each file that a migration deletes before the run, so that
    /// the check doesn't follow a link there.
    deleted: Vec<PathBuf>,
}

/// The kind of a file, which decides the advice to the user about a place
/// outside the repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// The config.
    Config,
    /// The record.
    Record,
    /// The file of the declined parts.
    Declined,
    /// A file with content of the setup.
    Part,
}

/// How a run changes a file, which decides the file's place when the file is a
/// link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// The run changes the content, so the place is that of the link's target.
    Content,
    /// The run deletes the whole file, so the place is that of the link itself,
    /// whose target stays.
    Whole,
}

impl Bounds {
    /// The limit of the project at `root`, whose repository is in the directory
    /// `repository`, for the user with the home directory `home`. `untrusted` is
    /// the directory of a repository that contains `root` but doesn't count, if
    /// there is one, and the reason not to trust its `.git`. Every link in
    /// `repository` and in the directory of `untrusted` is resolved.
    pub(crate) fn new(
        root: &Path,
        repository: PathBuf,
        home: &Path,
        untrusted: Option<(PathBuf, String)>,
    ) -> Self {
        Bounds {
            root: root.to_path_buf(),
            repository,
            home: place(home).unwrap_or_else(|| home.to_path_buf()),
            untrusted,
            deleted: Vec::new(),
        }
    }

    /// The limit for a run after the deletion of the files at `places`, which
    /// come from [`admit`](Bounds::admit).
    pub(crate) fn after_deletion(mut self, places: Vec<PathBuf>) -> Self {
        self.deleted = places;
        self
    }

    /// The place of the file `path` for a change of the kind `access`, or
    /// `None` when `path` leads through too many links.
    fn place_of(&self, path: &Path, access: Access) -> Option<PathBuf> {
        let whole = own_place(path);
        let goes = |at: &PathBuf| access == Access::Whole || self.deleted.contains(at);
        if whole.as_ref().is_none_or(goes) {
            whole
        } else {
            place(path)
        }
    }

    /// Whether a commit to the repository could change the file at `place`, a
    /// path whose directory has every link resolved.
    pub(crate) fn contains(&self, place: &Path) -> bool {
        can_commit(&self.repository, place)
    }

    /// The place of the file `path` for a change of the kind `access`.
    ///
    /// # Errors
    ///
    /// [`Error::OutsideRepository`] when a commit to the repository couldn't
    /// change the file there.
    pub(crate) fn admit(&self, path: &Path, access: Access, role: Role) -> Result<PathBuf> {
        let place = self.place_of(path, access);
        match place {
            Some(place) if self.contains(&place) => Ok(place),
            place => Err(Error::OutsideRepository {
                file: one_line(&shown(&self.root, path)),
                place: self.shown(place.as_deref()),
                repository: self.shown(Some(&self.repository)),
                advice: self.advice(path, place.as_deref(), role) + &self.why(place.as_deref()),
            }),
        }
    }

    /// Accepts the copy of the content of the file `path` into a file of the
    /// project, for the harness `harness` or, without one, for a migration.
    ///
    /// # Errors
    ///
    /// [`Error::OutsideSource`] when a commit to the repository couldn't change
    /// the file to which `path` leads.
    pub(crate) fn admit_copy(&self, path: &Path, harness: Option<&str>) -> Result<()> {
        let to = place(path);
        if to.as_ref().is_some_and(|to| self.contains(to)) {
            return Ok(());
        }
        let mut advice = String::from(if self.leads_out(path) {
            "copy what the project needs into the repository, and change the path in the config"
        } else {
            "replace the link with a copy of what the project needs"
        });
        if let Some(harness) = harness {
            let _ = write!(advice, ", or leave out {harness}, which needs a copy");
        }
        advice += &self.why(to.as_deref());
        Err(Error::OutsideSource {
            file: one_line(&shown(&self.root, path)),
            place: self.shown(to.as_deref()),
            repository: self.shown(Some(&self.repository)),
            advice,
        })
    }

    /// Whether a commit to the repository could change what is at the place to
    /// which `path` leads.
    pub(crate) fn holds(&self, path: &Path) -> bool {
        place(path).is_some_and(|p| self.contains(&p))
    }

    fn shown(&self, place: Option<&Path>) -> String {
        match place {
            Some(place) => shown_whole(&self.home, place),
            None => "a place that can't be resolved".into(),
        }
    }

    /// A sentence for the end of the advice about `place`, which says why a
    /// repository that includes `place` doesn't count, or an empty text when
    /// there is no such repository.
    fn why(&self, place: Option<&Path>) -> String {
        match (&self.untrusted, place) {
            (Some((dir, why)), Some(place)) if can_commit(dir, place) => format!(
                ". The repository in {} doesn't count, because {}",
                self.shown(Some(dir)),
                one_line(why)
            ),
            _ => String::new(),
        }
    }

    /// What the user can do about `path`, a file in the role `role` that leads
    /// to `place`.
    fn advice(&self, path: &Path, place: Option<&Path>, role: Role) -> String {
        match role {
            Role::Record if self.leads_out(path) => {
                "move the file into the repository, if it exists, and change `record` in the config"
                    .into()
            }
            Role::Declined if self.leads_out(path) => {
                "move the file into the repository, if it exists, and change `declined` in the config"
                    .into()
            }
            Role::Config | Role::Record | Role::Declined => "replace the link with a copy of its target".into(),
            Role::Part => format!(
                "remove the setup's content from {}, if it is installed there, and then replace the link, or change the path in the config",
                place.map_or("the link's target".into(), |p| self.shown(Some(p)))
            ),
        }
    }

    /// Whether `path` is outside the limit even if it leads through no link,
    /// because of a `..`, an absolute path, or a `.git` in it.
    fn leads_out(&self, path: &Path) -> bool {
        let mut at = place(&self.root).unwrap_or_else(|| self.root.clone());
        for part in path.strip_prefix(&self.root).unwrap_or(path).components() {
            match part {
                Component::ParentDir => {
                    at.pop();
                }
                Component::CurDir => {}
                part => at.push(part),
            }
        }
        !self.contains(&at)
    }
}

/// Whether a commit to the repository in the directory `repository` could change
/// the file at `place`. Both paths have every link resolved.
fn can_commit(repository: &Path, place: &Path) -> bool {
    place
        .strip_prefix(repository)
        .is_ok_and(|rel| !rel.components().any(|c| is_git(c.as_os_str())))
}

/// Whether git on some system reads `name`, a component of a path, as `.git`,
/// and so takes no such path from a commit. The name can be in any case, and be
/// `git~1`, the short name on Windows. It can have dots and spaces at its end,
/// characters that HFS+ ignores, a `:` with any text after it, or a `\` that
/// separates it from another name.
fn is_git(name: &OsStr) -> bool {
    let name: String = name
        .to_string_lossy()
        .chars()
        .filter(|c| !is_ignored(*c))
        .collect();
    name.split('\\').any(|part| {
        let part = part.split(':').next().unwrap_or_default();
        let part = part.trim_end_matches(['.', ' ']);
        part.eq_ignore_ascii_case(".git") || part.eq_ignore_ascii_case("git~1")
    })
}

/// Whether HFS+, the older file system of macOS, ignores `c` in a file name.
fn is_ignored(c: char) -> bool {
    matches!(
        c,
        '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}'
    )
}

impl Run {
    /// The limit of the leftovers that this run removes: the limit of a setup
    /// from a project's config, or, for a tool's own setup, the same limit for
    /// the root of the scope. `None` at the user scope. A tool's own setup has
    /// no limit for the files that it writes.
    pub(super) fn limit(&self) -> Option<Bounds> {
        let home = self.cx.user_root.as_deref().unwrap_or(&self.cx.root);
        let own = || manifest::bounds(self.cx.scope, &self.cx.root, home);
        self.bounds.clone().or_else(own)
    }

    /// Refuses `plan` when it would change a file outside the limit of the
    /// setup. A file whose content stays the same doesn't count.
    pub(super) fn check(&self, plan: &Plan) -> Result<()> {
        let Some(bounds) = &self.bounds else {
            return Ok(());
        };
        for write in &plan.files {
            if !is_unchanged(&write.path, &write.text) {
                bounds.admit(&write.path, Access::Content, Role::Part)?;
            }
        }
        for path in plan.deletes.iter().map(|d| &d.path) {
            if path.symlink_metadata().is_ok() {
                bounds.admit(path, Access::Whole, Role::Part)?;
            }
        }
        match &plan.record {
            Some((path, Some(text))) if !is_unchanged(path, text) => {
                bounds.admit(path, Access::Content, Role::Record)?;
            }
            Some((path, None)) => {
                bounds.admit(path, Access::Whole, Role::Record)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// A warning for each place outside the limit of the setup to which the
    /// record, an installed part of `examined`, or a file of such a part leads.
    /// A part whose whole directory is outside gets one warning.
    pub(super) fn outside(&self, examined: &[Examined<'_>]) -> Vec<String> {
        let Some(bounds) = &self.bounds else {
            return Vec::new();
        };
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        let mut look = |path: &Path, role: Role| {
            let refusal = bounds.admit(path, Access::Content, role).err();
            let Some(Error::OutsideRepository {
                file,
                place,
                repository,
                advice,
            }) = refusal
            else {
                return false;
            };
            if seen.insert(place.clone()) {
                out.push(format!(
                    "{file} leads to {place}, outside what a commit to {repository} can change, so the next change to it is refused: {advice}"
                ));
            }
            true
        };
        if self.record_path.is_file() {
            look(&self.record_path, Role::Record);
        }
        for e in examined {
            if !matches!(e.state, State::Current | State::Stale | State::Edited) {
                continue;
            }
            let path = self.cx.path(&e.path);
            match e.part.kind {
                Kind::External(_) => {}
                Kind::Region { .. } | Kind::Merge { .. } => {
                    look(&path, Role::Part);
                }
                Kind::Files { .. } => {
                    if look(&path, Role::Part) {
                        continue;
                    }
                    for (rel, _) in render_files(e.part) {
                        let file = path.join(rel);
                        if file.is_file() {
                            look(&file, Role::Part);
                        }
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::test_support::temp_dir;

    /// The limit of the project at `root`, which is the top of its repository.
    fn limit(root: &Path, home: &Path) -> Bounds {
        Bounds::new(root, place(root).unwrap(), home, None)
    }

    #[test]
    fn each_name_that_git_reads_as_its_own_is_found() {
        for name in [
            ".git",
            ".GIT",
            ".Git",
            ".git.",
            ".git ",
            ".git . .",
            ".git:x",
            ".git::$INDEX_ALLOCATION",
            ".git .:x",
            ".git\\hooks",
            "a\\.git",
            "git~1",
            "GIT~1",
            "git~1.",
            "git~1:x",
            ".g\u{200c}it",
            "\u{feff}.git",
            ".git\u{202e}",
            ".gi\u{206a}t\u{200f}",
        ] {
            assert!(is_git(OsStr::new(name)), "{name:?}");
        }
        for name in [
            "git",
            ".gitignore",
            ".github",
            ".gitmodules",
            "x.git",
            ".git-x",
            ".git.x",
            "git~2",
            "git~10",
            ". git",
            "..git",
            " .git",
            "",
        ] {
            assert!(!is_git(OsStr::new(name)), "{name:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_path_through_an_endless_link_is_outside() {
        let home = temp_dir("bounds-loop");
        let root = home.join("p");
        fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink("loop", root.join("loop")).unwrap();
        let bounds = limit(&root, &home);
        let e = bounds.admit(&root.join("loop/x"), Access::Content, Role::Part);
        let e = e.unwrap_err().to_string();
        let says = "loop/x leads to a place that can't be resolved, outside what a commit to ~/p";
        assert!(e.starts_with(says), "{e}");
        assert!(e.contains("content from the link's target"), "{e}");
        // A run can delete the link itself.
        let link = root.join("loop");
        assert!(bounds.admit(&link, Access::Whole, Role::Part).is_ok());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_repository_in_a_git_directory_is_still_a_repository() {
        let home = temp_dir("bounds-git");
        let root = home.join("r/.git/worktrees/w");
        fs::create_dir_all(root.join(".git")).unwrap();
        let bounds = limit(&root, &home);
        let admit = |rel: &str| bounds.admit(&root.join(rel), Access::Content, Role::Part);
        assert!(admit("a").is_ok() && admit("a/../b").is_ok());
        assert!(admit(".git/a").is_err() && admit("a/.git").is_err() && admit("../a").is_err());
        fs::remove_dir_all(&home).unwrap();
    }
}
