//! The config (`AHA-7`): a setup's manifest at its default place,
//! `.agents/agent-harness-adapter.toml` or
//! `.agents/agent-harness-adapter.json`, under the project's root, or under
//! the home directory at the user scope. The CLI and the bindings find the
//! config through this module, and so find it in the same way.

use std::path::{Path, PathBuf};

use crate::{Error, Item, Result, fs::same_dir, harness::Scope};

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

/// The config for `scope`: under `home` at the user scope, else in `root`
/// when it is given, else in the first of the [`project_dirs`] from `cwd`
/// that has one. `None` when there is none.
///
/// # Errors
///
/// [`Error::File`] when one `.agents` contains both a `.toml` and a `.json`
/// config.
// sokf-implements: AHA-7_AC-1
// sokf-implements: AHA-7_AC-2
// sokf-implements: AHA-7_AC-3
pub fn find_config(
    scope: Scope,
    root: Option<&Path>,
    cwd: &Path,
    home: &Path,
) -> Result<Option<Found>> {
    if scope == Scope::User {
        return at(home);
    }
    if let Some(root) = root {
        return at(root);
    }
    for d in project_dirs(cwd, Some(home), CONFIG_DIR) {
        if let Some(found) = at(&d)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}
// sokf:end find-config

/// The directories in which to look for a project's file under `marker`,
/// such as `.agents`, from `start` upwards. In a git repository, they end
/// at its root, the directory that contains `.git`. Outside one, they end
/// at the first directory that has `marker`, or at the last directory when
/// none has it. When `home` is above `start`, they never include `home` or
/// a directory above it. The search therefore never uses a file above the
/// project, such as another project's file or one planted there.
pub fn project_dirs(start: &Path, home: Option<&Path>, marker: &str) -> Vec<PathBuf> {
    let chain: Vec<&Path> = start
        .ancestors()
        .take_while(|d| home.is_none_or(|h| !same_dir(d, h)))
        .collect();
    let end = match chain.iter().position(|d| d.join(".git").exists()) {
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
    let (instructions, mcp) = match scope {
        Scope::User => (".agents/AGENTS.md", ".agents/mcp.json"),
        _ => ("AGENTS.md", ".mcp.json"),
    };
    [
        (Item::Instructions, instructions),
        (Item::Skills, ".agents/skills"),
        (Item::Hooks, ".agents/hooks.json"),
        (Item::Mcp, mcp),
        (Item::Agents, ".agents/agents"),
    ]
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
