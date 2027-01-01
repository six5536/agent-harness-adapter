//! The check for uncommitted changes before a migration of a project.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

use agent_harness_adapter_core::{fs as kit_fs, manifest::repository};

use super::{Plan, read};
use crate::error::{Error, Result};

/// The variables that make git work on a repository other than that of its
/// working directory, as in a git hook, or make it interpret the names of files
/// differently. The variables that contain configuration aren't in the list,
/// because the user might need them, such as for `safe.directory`.
pub(super) const GIT_VARS: [&str; 9] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_PREFIX",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_LITERAL_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
];

/// Whether the file systems of this system usually tell names apart by their
/// case.
const CASE: bool = !cfg!(any(windows, target_os = "macos"));

/// Refuses a migration of a project that would change or delete a file with
/// changes that git hasn't committed, or whose state git fails to give. A file
/// outside every repository isn't checked, nor is any file when git isn't
/// installed.
pub fn check_git(plan: &Plan, root: &Path) -> Result<()> {
    // Git knows a file only by its real path in the file's own repository.
    let home = kit_fs::home_dir();
    let project = kit_fs::place(root);
    let mut repositories: BTreeMap<PathBuf, BTreeMap<PathBuf, &Path>> = BTreeMap::new();
    for (path, bytes, place) in plan.places() {
        let Some(place) = place.filter(|p| p.symlink_metadata().is_ok()) else {
            continue;
        };
        // `apply` makes no write that keeps the file's text.
        if bytes.is_some() && read(path)?.as_ref().map(String::as_bytes) == bytes {
            continue;
        }
        if let Some(top) = top_of_repository(&place, project.as_deref(), home.as_deref())
            && let Ok(name) = place.strip_prefix(&top)
        {
            let name = name.to_path_buf();
            repositories.entry(top).or_default().insert(name, path);
        }
    }
    let mut changed = Vec::new();
    for (top, files) in &repositories {
        let shown = |path: &Path| format!("  {}", kit_fs::shown(root, path));
        let failed = |message: String| {
            let files = files.values().map(|p| shown(p));
            // Git's message can contain a path with a line break, so `git:` at
            // the start of each line shows that no line is the command's own.
            // Git indents the command that it suggests with a tab, which the
            // error would otherwise show as an escape.
            let message = message.replace('\t', "    ");
            let said = message.lines().map(|l| format!("git: {l}"));
            let said = said.map(|l| l.trim_end().to_string());
            Error::Listed {
                message: "cannot migrate: git can't say whether these files have changes that it has not committed (correct this, or run with --allow-dirty):".into(),
                lines: files.chain(said).collect(),
            }
        };
        let is_changed = |names: &[&PathBuf]| is_changed(top, names, CASE).map_err(failed);
        // Windows limits the length of a command line.
        for names in files.keys().collect::<Vec<_>>().chunks(100) {
            if !is_changed(names)? {
                continue;
            }
            // Git's own list quotes some names, so the check asks about each
            // name separately.
            for name in names {
                if is_changed(&[name])? {
                    changed.push(shown(files[*name]));
                }
            }
        }
    }
    if changed.is_empty() {
        return Ok(());
    }
    Err(Error::Listed {
        message: "cannot migrate: these files have changes git has not committed (commit them, or run with --allow-dirty):".into(),
        lines: changed,
    })
}

/// The directory that contains the `.git` of the repository around the file
/// `place`, or `None` outside every repository. A search decides whether to
/// trust a `.git` by the owner of the directory where it starts, and a file's
/// directory can belong to another user, so another search starts at the
/// directory `project`. With `home`, a search also trusts the user's own
/// `.git`. Without `home`, a search also finds a repository around the home
/// directory. A repository that no search trusts counts as none, because git
/// fails there, and another user could otherwise stop every migration with a
/// `.git` in a shared directory above the project.
fn top_of_repository(place: &Path, project: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let starts = place.parent().into_iter().chain(project);
    starts
        .flat_map(|dir| [repository(dir, home), repository(dir, None)])
        .flatten()
        .filter(|top| place.starts_with(top))
        .max_by_key(|top| top.components().count())
}

/// The pattern with which git finds the file `name`, and no other file. A file
/// system that ignores case can give a name in a different case from the one in
/// git's index, so when `case` is false, the pattern ignores case too. The
/// separator is `/` on every system, as in git's index.
pub(super) fn pathspec(name: &Path, case: bool) -> OsString {
    let mut out = OsString::from(if case {
        ":(literal)"
    } else {
        ":(literal,icase)"
    });
    for (i, part) in name.components().enumerate() {
        if i > 0 {
            out.push("/");
        }
        out.push(part);
    }
    out
}

/// Whether git reports a change that it hasn't committed to one of the files
/// `names` of the repository in the directory `top`, or git's message when git
/// fails. False when git isn't installed. `case` says whether the case of a name
/// counts.
///
/// Git must run in the directory that contains the `.git`. In a folder of the
/// repository, git would first look for the files of a bare repository there,
/// and would run the commands in their configuration, and a clone can contain
/// such a folder.
pub(super) fn is_changed(
    top: &Path,
    names: &[&PathBuf],
    case: bool,
) -> std::result::Result<bool, String> {
    let mut git = Command::new("git");
    for var in GIT_VARS {
        git.env_remove(var);
    }
    let out = git
        .arg("-C")
        .arg(kit_fs::simplified(top))
        .args(["status", "--porcelain", "--untracked-files=all", "--"])
        .args(names.iter().map(|name| pathspec(name, case)))
        .output();
    let out = match out {
        Ok(out) => out,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.to_string()),
    };
    if out.status.success() {
        return Ok(!out.stdout.is_empty());
    }
    let message = String::from_utf8_lossy(&out.stderr);
    Err(match message.trim_end() {
        "" => out.status.to_string(),
        message => message.to_string(),
    })
}
