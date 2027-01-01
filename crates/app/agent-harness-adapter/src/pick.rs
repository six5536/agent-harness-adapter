//! The question of an install when neither `--harness`, nor the config's
//! list, nor the record says which harnesses the project uses. The user is asked
//! only when there is a terminal, and on stderr, so that stdout contains only the
//! result. Every question of the command has an option that answers it, for a run
//! without a terminal.

use std::{
    io::IsTerminal,
    path::{Path, PathBuf},
};

use agent_harness_adapter_core::{
    Tool,
    manifest::{Asked, Change, Setup},
};

use crate::error::{Error, Result};

/// Whether the user can be asked: stdin and stderr are terminals.
pub fn interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// What an install of `setup` does when nothing says which harnesses the
/// project uses: it installs into the harnesses that the user picks. Refuses
/// when the command isn't `interactive`, and when the user picks nothing.
pub fn pick(
    setup: &Setup,
    interactive: bool,
    ask: impl FnOnce(&[(String, bool)]) -> Result<Vec<String>>,
) -> Result<Change> {
    let unsaid = || Error::Usage("say which harnesses: --harness <ids|all>".into());
    if !interactive {
        return Err(unsaid());
    }
    let in_use = setup.in_use();
    let options: Vec<(String, bool)> = setup
        .tool()
        .harnesses()
        .iter()
        .filter(|h| h.scopes().contains(&setup.scope()))
        .map(|h| {
            let id = h.id().to_string();
            let found = in_use.contains(&id) || h.program().is_some_and(on_path);
            (id, found)
        })
        .collect();
    let picked = ask(&options)?;
    if picked.is_empty() {
        return Err(Error::Usage("no harness picked".into()));
    }
    setup
        .plan_install(Asked::Picked(&picked))?
        .ok_or_else(unsaid)
}

/// Ask on the terminal which of `options` to install. Each option is a
/// harness's id and whether its files or its program were found.
pub fn ask(options: &[(String, bool)]) -> Result<Vec<String>> {
    let labels: Vec<String> = options
        .iter()
        .map(|(id, found)| {
            if *found {
                format!("{id}  (found)")
            } else {
                id.clone()
            }
        })
        .collect();
    let defaults: Vec<bool> = options.iter().map(|(_, found)| *found).collect();
    let picked = dialoguer::MultiSelect::new()
        .with_prompt("Which agents do you use? (space to pick, enter to confirm)")
        .items(&labels)
        .defaults(&defaults)
        .interact_on_opt(&dialoguer::console::Term::stderr())
        .map_err(|e| Error::Usage(format!("could not ask: {e}")))?
        .ok_or_else(|| Error::Usage("no harness picked".into()))?;
    Ok(picked.into_iter().map(|i| options[i].0.clone()).collect())
}

/// Whether `program` is on `PATH`.
pub fn on_path(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    find_in(program, &path, cfg!(windows), &exts).is_some()
}

/// The first file for `program` in the directories of `path`. On Windows,
/// the name is tried with each ending in `exts`. On Unix, the file must be
/// executable.
fn find_in(program: &str, path: &std::ffi::OsStr, windows: bool, exts: &str) -> Option<PathBuf> {
    std::env::split_paths(path).find_map(|dir| {
        let names: Vec<String> = if windows {
            exts.split(';')
                .filter(|e| !e.is_empty())
                .map(|e| format!("{program}{e}"))
                .collect()
        } else {
            vec![program.to_string()]
        };
        names.into_iter().map(|n| dir.join(n)).find(|p| runnable(p))
    })
}

#[cfg(unix)]
fn runnable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn runnable(p: &Path) -> bool {
    p.is_file()
}

#[cfg(test)]
mod tests {
    use agent_harness_adapter_core::{Force, Scope};

    use super::*;

    #[cfg(unix)]
    #[test]
    fn programs_are_found_when_executable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("aha-pick-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("claude");
        std::fs::write(&exe, "").unwrap();
        std::fs::write(dir.join("codex"), "").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths([dir.join("none"), dir.clone()]).unwrap();
        assert_eq!(find_in("claude", &path, false, ""), Some(exe));
        assert_eq!(find_in("codex", &path, false, ""), None);
        assert_eq!(find_in("gemini", &path, false, ""), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn windows_tries_each_ending() {
        let dir = std::env::temp_dir().join(format!("aha-pick-win-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shim = dir.join("codex.CMD");
        std::fs::write(&shim, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = std::env::join_paths([dir.clone()]).unwrap();
        assert_eq!(find_in("codex", &path, true, ".EXE;.CMD"), Some(shim));
        assert_eq!(find_in("codex", &path, false, ".EXE;.CMD"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn setup(dir: &Path, scope: Scope) -> Setup {
        let home = dir.join("home");
        match Setup::find(scope, Some(dir), dir, &home).unwrap() {
            Some(found) => found,
            None => Setup::create(scope, "agents", dir, dir, &home).unwrap(),
        }
    }

    // sokf-tests: stories-setup-owners#st-52
    #[test]
    fn the_answer_to_the_question_is_the_list() {
        let dir = std::env::temp_dir().join(format!("aha-pick-choose-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("AGENTS.md"), "Be kind.\n").unwrap();
        std::fs::write(dir.join("GEMINI.md"), "Be brief.\n").unwrap();
        let mut s = setup(&dir, Scope::Project);
        assert!(s.plan_install(Asked::Plain).unwrap().is_none());
        let never = |_: &[(String, bool)]| -> Result<Vec<String>> { panic!("asked") };
        let e = pick(&s, false, never).unwrap_err().to_string();
        assert_eq!(e, "say which harnesses: --harness <ids|all>");
        let e = pick(&s, true, |_| Ok(vec![])).unwrap_err().to_string();
        assert_eq!(e, "no harness picked");
        // The question starts with each harness picked that the files show in
        // use, and the harnesses in the user's answer become the list.
        let mut offered = Vec::new();
        let picked = pick(&s, true, |o| {
            offered = o.to_vec();
            Ok(vec!["codex".into(), "pi".into()])
        })
        .unwrap();
        assert_eq!(offered.len(), 12);
        assert!(offered.contains(&("gemini".to_string(), true)));
        assert_eq!(offered.last().unwrap(), &("agents".to_string(), true));
        assert_eq!(picked.install, ["codex", "pi"]);
        assert_eq!(
            picked.list,
            Some(vec!["codex".to_string(), "pi".to_string()])
        );
        s.install(&picked, &Force::None).unwrap();
        let again = setup(&dir, Scope::Project);
        let again = again.plan_install(Asked::Plain).unwrap().unwrap();
        assert_eq!(again.install, ["codex", "pi"]);
        assert_eq!(again.list, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
