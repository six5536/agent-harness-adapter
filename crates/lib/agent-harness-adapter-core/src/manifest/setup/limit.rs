//! The limit of the setup of a project's config: the search for the
//! project's repository, the check of the config itself and of a migration into
//! the project's sources, and the check of the install that follows a migration.

use std::path::{Path, PathBuf};

use super::{Change, Setup};
use crate::{
    Error, Item, Result,
    fs::{leads_through, own_place, place, shown},
    harness::{Access, Bounds, Force, Role, Scope, is_unchanged},
    manifest::trust::{self, Distrust},
};

/// The limit of the project at `root`, for a run at `scope`: the limit of its
/// config, and, for a tool's own setup, the limit of the leftovers that a run
/// removes. The user scope has none, because the config and the record there are
/// the user's own.
pub(crate) fn bounds(scope: Scope, root: &Path, home: &Path) -> Option<Bounds> {
    (scope != Scope::User).then(|| {
        let start = place(root).unwrap_or_else(|| root.to_path_buf());
        bounds_from(&start, root, home, &|dir, path| {
            trust::why_not_project(&start, Some(home), dir, path)
        })
    })
}

/// The limit of the config of the project at `root`: the nearest directory with
/// a `.git`, from `start` upwards and below `home`, the home directory. The limit
/// is `start` when there is no such directory, or when `distrust` gives a reason
/// not to trust the `.git`. `start` is `root` with every link resolved. The
/// search doesn't go on above a `.git` that isn't trusted, because the limit of a
/// clone inside another repository could then be the outer repository.
fn bounds_from(start: &Path, root: &Path, home: &Path, distrust: &Distrust) -> Bounds {
    let git = Path::new(".git");
    let nearest = trust::below_home(start, Some(home)).find(|d| d.join(git).exists());
    let untrusted = nearest.and_then(|d| Some((d.to_path_buf(), distrust(d, git)?)));
    let trusted = nearest.filter(|_| untrusted.is_none());
    let repository = trusted.unwrap_or(start).to_path_buf();
    Bounds::new(root, repository, home, untrusted)
}

impl Setup {
    /// The place to which a run for `change` writes the config, or `None` when
    /// the run doesn't write it.
    ///
    /// # Errors
    ///
    /// [`OutsideRepository`](crate::Error::OutsideRepository) when the place
    /// is outside the setup's limit.
    pub(super) fn config_place(&self, change: &Change) -> Result<Option<PathBuf>> {
        let Some(config) = &self.config else {
            return Ok(None);
        };
        let path = &config.found.path;
        if change.list.is_none() && !config.new {
            return Ok(None);
        }
        match &self.bounds {
            Some(b) => b.admit(path, Access::Content, Role::Config).map(Some),
            None => Ok(Some(path.clone())),
        }
    }

    /// Checks a migration, and the [`install`](Setup::install) that follows it,
    /// with the items as the migration leaves them. Writes nothing. The
    /// migration writes each file of `writes` that has a text, and deletes the
    /// others and the files and links of `moved`. It copies the content of
    /// each file of `copied`. For a setup without the limit of a project's
    /// config, the function checks only the install.
    ///
    /// # Errors
    ///
    /// [`OutsideRepository`](crate::Error::OutsideRepository) when the
    /// migration or the install would change a file outside the limit,
    /// [`OutsideSource`](crate::Error::OutsideSource) when it would copy the
    /// content of one, [`File`](crate::Error::File) when the migration would
    /// change or delete a file that the config gives for a text, and each refusal
    /// of the install.
    pub fn check_migration(
        &self,
        change: &Change,
        force: &Force,
        writes: &[(PathBuf, Option<String>)],
        moved: &[PathBuf],
        copied: &[PathBuf],
    ) -> Result<()> {
        self.check_given(writes, moved)?;
        let mut after = self.clone();
        if let Some(bounds) = &self.bounds {
            for (path, text) in writes {
                if !text.as_ref().is_some_and(|t| is_unchanged(path, t)) {
                    bounds.admit(path, Access::Content, Role::Part)?;
                }
            }
            for path in copied {
                bounds.admit_copy(path, None)?;
            }
            let deleted = moved
                .iter()
                .map(|path| bounds.admit(path, Access::Whole, Role::Part))
                .collect::<Result<_>>()?;
            after.bounds = Some(bounds.clone().after_deletion(deleted));
        }
        let texts: Vec<(&Path, &str)> = writes
            .iter()
            .filter_map(|(path, text)| Some((path.as_path(), text.as_deref()?)))
            .collect();
        let integration = self.tool.manifest.integration(self.scope).after(&texts)?;
        after.tool.manifest.set_integration(self.scope, integration);
        after.check_install(change, force)
    }

    /// Refuses a migration that changes or deletes a file whose text the config
    /// gives at any scope, such as the prompt of a command in
    /// `{ file = ".claude/agents/a.md" }`, because the config would then fail to
    /// load, or give another text. A source only gets more text, so it can change.
    fn check_given(&self, writes: &[(PathBuf, Option<String>)], moved: &[PathBuf]) -> Result<()> {
        let manifest = &self.tool.manifest;
        let scopes = [Scope::Project, Scope::User, Scope::Local].into_iter();
        let given = scopes.flat_map(|scope| manifest.integration(scope).given_paths());
        let given: Vec<(&Path, [Option<PathBuf>; 2])> =
            given.map(|p| (p, [own_place(p), place(p)])).collect();
        if given.is_empty() {
            return Ok(());
        }
        let integration = manifest.integration(self.scope);
        let sources = Item::ALL.into_iter().filter_map(|i| integration.source(i));
        let sources = sources.chain(integration.missing());
        let sources: Vec<PathBuf> = sources.filter_map(|s| place(&s.path)).collect();
        let is_source = |path: &Path| {
            place(path).is_some_and(|at| sources.iter().any(|source| at.starts_with(source)))
        };
        let changed = writes.iter().map(|(path, _)| path);
        let changed = changed.filter(|path| !is_source(path));
        for path in changed.chain(moved) {
            let at = own_place(path);
            let is_link = path.is_symlink();
            let mut given = given.iter();
            if given.any(|(p, places)| places.contains(&at) || is_link && leads_through(p, path)) {
                let root = self.config().map_or(Path::new(""), |c| &c.root);
                return Err(Error::file(
                    self.shown(),
                    format!(
                        "takes a text from {}, which the migration would change or move: give the text in another file, and then migrate again",
                        shown(root, path)
                    ),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{fs::simplified, test_support::temp_dir};

    /// The limit of the project at `root`, for a run at the project scope.
    fn of(root: &Path, home: &Path) -> Bounds {
        bounds(Scope::Project, root, home).unwrap()
    }

    #[test]
    fn the_repository_is_the_nearest_below_the_home_directory() {
        let home = temp_dir("limit");
        fs::create_dir_all(home.join("p/pkg/sub")).unwrap();
        let check = |home: &Path, root: &Path, repository: &Path| {
            let repository = fs::canonicalize(repository).unwrap();
            let expected = Bounds::new(root, repository, home, None);
            assert_eq!(of(root, home), expected);
        };
        let is = |root: &str, repository: &str| {
            check(&home, &home.join(root), &home.join(repository));
        };
        is("p/pkg", "p/pkg");
        fs::create_dir(home.join(".git")).unwrap();
        is("p/pkg", "p/pkg");
        is("", "");
        // In a linked worktree and in a submodule, `.git` is a file.
        fs::write(home.join("p/.git"), "gitdir: x\n").unwrap();
        is("p/pkg", "p");
        is("p", "p");
        fs::create_dir(home.join("p/pkg/.git")).unwrap();
        is("p/pkg/sub", "p/pkg");
        // The home directory is no limit for a project outside it.
        let pkg = home.join("p/pkg");
        check(&home.join("none"), &pkg, &pkg);
        fs::remove_dir_all(&home).unwrap();
    }

    // A caller can give an empty path for the working directory.
    #[test]
    fn an_empty_root_is_the_working_directory() {
        let home = temp_dir("limit-empty");
        let (empty, dot) = (Path::new(""), Path::new("."));
        let bounds = of(empty, &home);
        let file = fs::canonicalize(".").unwrap().join("x.md");
        assert!(bounds.holds(&file) && of(dot, &home).holds(&file));
        let admit = |path: &Path| bounds.admit(path, Access::Content, Role::Part);
        assert!(admit(&empty.join("x.md")).is_ok());
        assert!(admit(&home.join("x.md")).is_err());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_planted_git_does_not_widen_the_limit() {
        let dir = fs::canonicalize(temp_dir("limit-planted")).unwrap();
        for folder in ["home", "shared/x/p", "shared/.git", ".git"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        let root = dir.join("shared/x/p");
        let limit = |planted: &str| {
            bounds_from(&root, &root, &dir.join("home"), &|d, path| {
                assert_eq!(path, Path::new(".git"));
                (d == dir.join(planted)).then(|| "it is\nplanted".to_string())
            })
        };
        // The end of the refusal of a change at `place`, after the advice.
        let why = |bounds: &Bounds, place: &str| {
            let admitted = bounds.admit(&dir.join(place), Access::Content, Role::Part);
            let e = admitted.err()?.to_string();
            let start = "the path in the config";
            Some(e[e.find(start).unwrap() + start.len()..].to_string())
        };
        let shared = simplified(&dir.join("shared")).display().to_string();
        let says = format!(". The repository in {shared} doesn't count, because it is\\nplanted");
        let trusted = limit("none");
        assert_eq!(why(&trusted, "shared/y"), None);
        assert_eq!(why(&trusted, "y"), Some(String::new()));

        let bounds = limit("shared");
        assert_eq!(why(&bounds, "shared/x/p/y"), None);
        assert_eq!(why(&bounds, "shared/x/y"), Some(says.clone()));
        // A repository above the nearest one never counts, and a `.git` that
        // wouldn't have allowed the change isn't the reason.
        assert_eq!(why(&bounds, "y"), Some(String::new()));
        assert_eq!(why(&bounds, "shared/.git/y"), Some(String::new()));
        // The refusal of a copy gives the reason too.
        let e = bounds.admit_copy(&dir.join("shared/y"), None).unwrap_err();
        assert!(e.to_string().ends_with(&says), "{e}");
        // The project's own `.git` isn't trusted. The first project is inside
        // another repository, and the second one in a `.git` directory.
        for project in ["shared/x/p", "shared/.git/worktrees/w"] {
            let root = dir.join(project);
            fs::create_dir_all(root.join(".git")).unwrap();
            let bounds = bounds_from(&root, &root, &dir.join("home"), &|d, _| {
                (d == root).then(|| "planted".to_string())
            });
            assert_eq!(why(&bounds, &format!("{project}/y")), None);
            assert_eq!(why(&bounds, "shared/y"), Some(String::new()));
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
