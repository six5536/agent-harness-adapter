//! The git checkout that contains a folder, read from git's own files, because
//! a dispatch reads it at every hook and must also work without git. Nothing
//! here checks who owns a `.git`, because the result only compares the session's
//! folder with that of a plugin that the agent has already run.

use std::path::{Path, PathBuf};

use agent_harness_adapter_core::fs::same_dir;

/// A checkout of a git repository.
struct Checkout {
    /// The checkout's top folder, which contains `.git`.
    top: PathBuf,
    /// The repository's folder, shared by all its checkouts.
    repository: PathBuf,
}

/// The checkout that contains `dir`, or `None` when `dir` is in no checkout or
/// git's files can't be read.
fn checkout(dir: &Path) -> Option<Checkout> {
    let top = dir.ancestors().find(|d| d.join(".git").exists())?;
    let mut git = top.join(".git");
    // In a linked worktree and in a submodule, `.git` is a file with the path
    // of the checkout's own folder in the repository. Only a linked worktree
    // has the file `commondir` there, which leads to the shared folder.
    if git.is_file() {
        git = top.join(first_line(&git)?.strip_prefix("gitdir: ")?);
        if let Some(shared) = first_line(&git.join("commondir")) {
            git = git.join(shared);
        }
    }
    Some(Checkout {
        top: top.to_path_buf(),
        repository: git,
    })
}

fn first_line(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    text.lines().next().map(str::to_string)
}

/// Whether `a` and `b` are in different checkouts of one repository, such as a
/// linked worktree and the main checkout that contains it.
pub(crate) fn differ(a: &Path, b: &Path) -> bool {
    let (Some(a), Some(b)) = (checkout(a), checkout(b)) else {
        return false;
    };
    same_dir(&a.repository, &b.repository) && !same_dir(&a.top, &b.top)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_linked_worktree_is_another_checkout_of_the_repository() {
        let base = std::env::temp_dir().join(format!("aha-checkout-{}", std::process::id()));
        let main = base.join("main");
        let write = |file: &str, text: &str| {
            let file = main.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        for name in ["one", "two"] {
            let git = main.join(".git/worktrees").join(name);
            write(
                &format!("{name}/.git"),
                &format!("gitdir: {}\r\n", git.display()),
            );
            write(&format!(".git/worktrees/{name}/commondir"), "../..\n");
        }
        write("module/.git", "gitdir: ../.git/modules/module\n");
        write(".git/modules/module/HEAD", "");
        write("broken/.git", "");
        write("nested/.git/HEAD", "");
        write("one/src/file", "");
        write("src/file", "");
        for (a, b, want) in [
            ("one", "", true),
            ("one/src", "src", true),
            ("one", "two", true),
            ("one", "one/src", false),
            ("", "src", false),
            ("module", "", false),
            ("nested", "", false),
            ("broken", "", false),
        ] {
            assert_eq!(differ(&main.join(a), &main.join(b)), want, "{a} {b}");
            assert_eq!(differ(&main.join(b), &main.join(a)), want, "{b} {a}");
        }
        assert!(!differ(&main.join("one"), &base));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
