//! The config (`AHA-7`): a setup's manifest at its default place,
//! `.agents/agent-harness-adapter.toml` or
//! `.agents/agent-harness-adapter.json`, under the project's root, or under
//! the home directory at the user scope. The CLI and the bindings find the
//! config through this module, and so find it in the same way.

use std::path::{Path, PathBuf};

use super::trust::{self, Distrust};
use crate::{
    Error, Item, Result,
    fs::{place, resolve_parents},
    harness::Scope,
    integration,
};

/// The directory of the config, under its root.
pub const CONFIG_DIR: &str = ".agents";

/// The config's file name without its extension.
pub const CONFIG_NAME: &str = "agent-harness-adapter";

// sokf:begin find-config
/// A config found: its path, and the root against which its paths resolve.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Found {
    /// The config file.
    pub path: PathBuf,
    /// The directory that contains the config's `.agents`.
    pub root: PathBuf,
}

/// The name in a new config, unless the user gives another.
pub const NEW_NAME: &str = "agents";

impl Found {
    /// The place of a new config under `root`.
    pub(crate) fn new_in(root: &Path) -> Self {
        Found {
            path: root.join(CONFIG_DIR).join(format!("{CONFIG_NAME}.toml")),
            root: root.to_path_buf(),
        }
    }

    /// Whether the config is JSON, and not TOML.
    pub(crate) fn is_json(&self) -> bool {
        self.path.extension().is_some_and(|e| e == "json")
    }
}

/// The config for `scope`: under `home` at the user scope, else in `root`
/// when it is given, else in the first of the [`project_dirs`] from `cwd`
/// that has one. `None` when there is none.
///
/// # Errors
///
/// [`Error::File`] when one `.agents` contains both a `.toml` and a `.json`
/// config, or when the search upwards finds a config that the library doesn't
/// trust ([`why_untrusted`](super::why_untrusted)).
// sokf-implements: AHA-7_AC-1
// sokf-implements: AHA-7_AC-2
// sokf-implements: AHA-7_AC-3
// sokf-implements: AHA-7_AC-11
pub fn find_config(
    scope: Scope,
    root: Option<&Path>,
    cwd: &Path,
    home: &Path,
) -> Result<Option<Found>> {
    let home = resolve_parents(home);
    if scope == Scope::User {
        return at(&home);
    }
    if let Some(root) = root {
        return at(&resolve_parents(root));
    }
    search(cwd, &home, &|dir, path| {
        trust::why_untrusted(cwd, Some(&home), dir, path)
    })
}
// sokf:end find-config

/// The search of [`find_config`] from `cwd` upwards, with `distrust` as the
/// check of a config and of a `.git`.
// sokf-implements: AHA-7_AC-9
fn search(cwd: &Path, home: &Path, distrust: &Distrust) -> Result<Option<Found>> {
    for dir in dirs(cwd, Some(home), CONFIG_DIR, distrust) {
        let Some(found) = at(&dir)? else { continue };
        let path = found.path.strip_prefix(&dir).unwrap_or(&found.path);
        return match distrust(&dir, path) {
            None => Ok(Some(found)),
            Some(why) => Err(Error::file(
                found.path.display().to_string(),
                format!(
                    "not used, because {why}: give the project's folder as the root, such as with --root"
                ),
            )),
        };
    }
    Ok(None)
}

/// Whether `file`, with every link resolved, is the config of the project at
/// `root` at its default place.
// sokf-implements: KIT-32_AC-9
pub(super) fn is_config(file: &Path, root: &Path) -> bool {
    let base = root.join(CONFIG_DIR);
    place(file).is_some_and(|file| {
        let mut configs = ["toml", "json"].iter();
        configs.any(|ext| place(&base.join(format!("{CONFIG_NAME}.{ext}"))).as_ref() == Some(&file))
    })
}

/// The directories in which to look for a project's file under `marker`,
/// such as `.agents`, from `start` upwards. In a git repository, they end
/// at its root ([`repository`](super::repository)). Outside one, they end
/// at the first directory that has `marker`, or at the last directory when
/// none has it. When `home` is above `start`, they never include `home` or
/// a directory above it. The search therefore never uses another project's
/// file above the project. Outside git, the last directory can be a shared
/// one above the project, in which another user might have put a file, so check
/// a file found there with [`why_untrusted`](super::why_untrusted).
pub fn project_dirs(start: &Path, home: Option<&Path>, marker: &str) -> Vec<PathBuf> {
    dirs(start, home, marker, &|dir, path| {
        trust::why_untrusted(start, home, dir, path)
    })
}

/// [`project_dirs`], with `distrust` as the check of a `.git`.
fn dirs(start: &Path, home: Option<&Path>, marker: &str, distrust: &Distrust) -> Vec<PathBuf> {
    let chain: Vec<&Path> = trust::below_home(start, home).collect();
    let top = trust::repository_by(start, home, distrust);
    let end = match chain.iter().position(|d| Some(*d) == top.as_deref()) {
        Some(git) => git,
        None => chain
            .iter()
            .position(|d| d.join(marker).exists())
            .unwrap_or(chain.len().saturating_sub(1)),
    };
    chain
        .iter()
        .take(end + 1)
        .map(|d| d.to_path_buf())
        .collect()
}

/// The config in `dir`'s `.agents`, when there is one.
fn at(dir: &Path) -> Result<Option<Found>> {
    let base = dir.join(CONFIG_DIR);
    let toml = base.join(format!("{CONFIG_NAME}.toml"));
    let json = base.join(format!("{CONFIG_NAME}.json"));
    let found = |path: PathBuf| {
        Some(Found {
            path,
            root: dir.to_path_buf(),
        })
    };
    match (toml.is_file(), json.is_file()) {
        (true, true) => Err(Error::file(
            toml.display().to_string(),
            format!("two configs: use this one or {}, not both", json.display()),
        )),
        (true, false) => Ok(found(toml)),
        (false, true) => Ok(found(json)),
        (false, false) => Ok(None),
    }
}

/// The standard sources at `scope`, read by a new config (`AHA-1_AC-11`):
/// each item's path, relative to the config's root, which is the project,
/// or the home directory at the user scope.
pub fn standard_sources(scope: Scope) -> [(Item, &'static str); 5] {
    integration::standard_sources(scope)
}

/// The text of a new config with the name `name` for `scope`, which reads
/// every item from its standard source (`AHA-8_AC-1`).
// sokf-implements: AHA-8_AC-1
pub fn config_text(scope: Scope, name: &str) -> String {
    let [instructions, skills, hooks, mcp, agents] = standard_sources(scope).map(|(_, path)| path);
    format!(
        "# agent-harness-adapter: one agent setup for every coding agent.\n\
         # Edit the files below; `agent-harness-adapter install` brings them to\n\
         # each agent. https://six5536.github.io/agent-harness-adapter/\n\
         version = 1\n\
         name = \"{name}\"\n\
         \n\
         instructions = {{ from = \"{instructions}\" }}\n\
         skills       = {{ from = \"{skills}\" }}\n\
         hooks        = {{ from = \"{hooks}\" }}\n\
         mcp_servers  = {{ from = \"{mcp}\" }}\n\
         agents       = {{ from = \"{agents}\" }}\n"
    )
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aha-config-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(dir: &Path, ext: &str) -> PathBuf {
        let p = dir.join(CONFIG_DIR).join(format!("{CONFIG_NAME}.{ext}"));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, "").unwrap();
        p
    }

    // sokf-tests: AHA-7_AC-1
    #[test]
    fn found_upwards_until_the_repository() {
        let home = tmp("find");
        let repo = home.join("repo");
        let deep = repo.join("src/a");
        fs::create_dir_all(&deep).unwrap();
        fs::create_dir_all(repo.join(".git")).unwrap();
        assert_eq!(
            find_config(Scope::Project, None, &deep, &home).unwrap(),
            None
        );
        let p = put(&repo, "toml");
        let f = find_config(Scope::Project, None, &deep, &home)
            .unwrap()
            .unwrap();
        assert_eq!((f.path, f.root), (p.clone(), repo.clone()));
        // A package's own `.agents` doesn't hide the repository's config.
        let sub = repo.join("src");
        fs::create_dir_all(sub.join(".agents")).unwrap();
        assert_eq!(
            find_config(Scope::Project, None, &deep, &home)
                .unwrap()
                .unwrap()
                .path,
            p
        );
        fs::remove_dir_all(sub.join(".agents")).unwrap();
        // The search goes neither past the repository's root nor into the
        // home directory.
        put(&home, "toml");
        let elsewhere = home.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        assert_eq!(
            find_config(Scope::Project, None, &elsewhere, &home).unwrap(),
            None
        );
        let outer = tmp("outer");
        put(&outer, "toml");
        let inner = outer.join("x");
        fs::create_dir_all(inner.join(".git")).unwrap();
        assert_eq!(
            find_config(Scope::Project, None, &inner, &home).unwrap(),
            None
        );
        // With `--root`, the search looks there only.
        assert_eq!(
            find_config(Scope::Local, Some(&deep), &deep, &home).unwrap(),
            None
        );
        assert_eq!(
            find_config(Scope::Local, Some(&repo), &home, &home)
                .unwrap()
                .unwrap()
                .path,
            p
        );
    }

    // sokf-tests: AHA-7_AC-2
    // sokf-tests: AHA-7_AC-3
    #[test]
    fn user_scope_and_two_configs() {
        let home = tmp("user");
        assert_eq!(find_config(Scope::User, None, &home, &home).unwrap(), None);
        let j = put(&home, "json");
        assert_eq!(
            find_config(Scope::User, None, Path::new("/"), &home)
                .unwrap()
                .unwrap()
                .path,
            j
        );
        put(&home, "toml");
        let e = find_config(Scope::User, None, &home, &home)
            .unwrap_err()
            .to_string();
        assert!(e.contains("two configs"), "{e}");
    }

    // sokf-tests: AHA-8_AC-1
    #[test]
    fn the_new_config_names_the_standard_sources() {
        let t = config_text(Scope::Project, "agents");
        assert!(t.contains("instructions = { from = \"AGENTS.md\" }"));
        assert!(t.contains("mcp_servers  = { from = \".mcp.json\" }"));
        let u = config_text(Scope::User, "me");
        assert!(
            u.contains("name = \"me\"")
                && u.contains("from = \".agents/AGENTS.md\"")
                && u.contains(".agents/mcp.json")
        );
    }

    #[test]
    fn outside_git_the_first_agents_decides() {
        let home = tmp("nogit");
        let outer = home.join("tmp");
        put(&outer, "toml");
        let project = outer.join("x");
        fs::create_dir_all(project.join(".agents")).unwrap();
        let dirs = project_dirs(&project.join("src"), Some(&home), CONFIG_DIR);
        assert_eq!(dirs, vec![project.join("src"), project.clone()]);
        assert_eq!(
            find_config(Scope::Project, None, &project, &home).unwrap(),
            None
        );
    }

    // sokf-tests: AHA-7_AC-9
    // sokf-tests: AHA-7_AC-10
    #[test]
    fn a_planted_config_is_refused() {
        let home = tmp("planted-home");
        let shared = tmp("planted");
        let work = shared.join("work");
        fs::create_dir_all(&work).unwrap();
        let config = put(&shared, "toml");
        let planted = |dir: &Path, _: &Path| (*dir == *shared).then(|| "planted".to_string());
        // A `.git` beside the config changes nothing.
        for git in [false, true] {
            if git {
                fs::create_dir_all(shared.join(".git")).unwrap();
            }
            let e = search(&work, &home, &planted).unwrap_err().to_string();
            assert!(
                e.starts_with(&config.display().to_string())
                    && e.contains("because planted")
                    && e.contains("--root"),
                "{e}"
            );
            let found = search(&work, &home, &|_, _| None).unwrap().unwrap();
            assert_eq!(found.root, shared);
        }
        // The user's own `.agents` ends the search before the planted one.
        fs::create_dir_all(work.join(CONFIG_DIR)).unwrap();
        assert_eq!(search(&work, &home, &planted).unwrap(), None);
        fs::remove_dir_all(&shared).unwrap();
        fs::remove_dir_all(&home).unwrap();
    }

    // The search stops at home when the home is given through a symbolic
    // link and the start isn't, as macOS's `/var` is `/private/var`, so that
    // the search never takes the home's config for a project's.
    #[cfg(unix)]
    #[test]
    fn home_through_a_symlink_still_ends_the_search() {
        let real = tmp("linked");
        put(&real, "toml");
        fs::create_dir_all(real.join("work")).unwrap();
        let link = real.with_file_name(format!(
            "{}-link",
            real.file_name().unwrap().to_string_lossy()
        ));
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let start = link.join("work").canonicalize().unwrap();
        assert_eq!(
            project_dirs(&start, Some(&link), CONFIG_DIR),
            vec![start.clone()]
        );
        assert_eq!(
            find_config(Scope::Project, None, &start, &link).unwrap(),
            None
        );
    }
}
