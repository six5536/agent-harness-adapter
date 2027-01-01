//! The check of whether a harness is in use, from its own files. Each harness
//! gives only its own directories and instructions files, never a file that
//! several harnesses read, because such a file doesn't show which of them the
//! project uses. Only the `agents` harness counts `AGENTS.md`.

use std::path::Path;

use crate::{
    fs::read_text,
    harness::{Context, Markers, Scope},
};

/// Whether one of the paths `project`, at the project and the local scope, or
/// `user`, at the user scope, shows use under the context's root. A file shows
/// use when it contains text outside the tools' blocks, or can't be read as
/// text. A directory shows use when it contains a directory or such a file, or
/// can't be read. A file of the tools' blocks alone shows no use, because the
/// adapter might have written it for a block, and would then keep the harness
/// in use for ever. When a variable moves the harness's folder, only the moved
/// folder counts at the user scope.
pub(crate) fn used(cx: &Context, project: &[&str], user: &[&str]) -> bool {
    let shows = |path: &Path| {
        if path.is_dir() {
            dir_used(path)
        } else {
            file_used(path)
        }
    };
    if cx.scope != Scope::User {
        return project.iter().any(|p| shows(&cx.root.join(p)));
    }
    match cx.folders.main() {
        Some(moved) => shows(moved),
        None => user.iter().any(|p| shows(&cx.root.join(p))),
    }
}

/// Whether a file shows use: it contains text outside the tools' blocks, or
/// it exists and can't be read as text, and so is the user's.
fn file_used(path: &Path) -> bool {
    match read_text(path) {
        Ok(text) => text.is_some_and(|t| Markers::own_text(&t)),
        Err(_) => path.exists(),
    }
}

/// Whether a directory shows use: it contains a directory or a file that
/// shows use, or it can't be read. A directory made by the adapter for the
/// file of a block alone shows no use.
fn dir_used(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    entries.flatten().any(|e| {
        let p = e.path();
        p.is_dir() || file_used(&p)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::temp_dir;

    #[test]
    fn a_path_of_the_scope_shows_it() {
        let dir = temp_dir("used");
        let cx = |scope| Context::new("t", scope, dir.clone(), None);
        assert!(!used(&cx(Scope::Project), &["A.md"], &[".a"]));
        // A file of the tools' blocks alone shows no use, and a file with
        // text outside the blocks does.
        std::fs::write(
            dir.join("A.md"),
            "<!-- t:harness -->\nx\n<!-- /t:harness -->\n",
        )
        .unwrap();
        assert!(!used(&cx(Scope::Project), &["A.md"], &[".a"]));
        std::fs::write(dir.join("A.md"), "# Mine\n").unwrap();
        assert!(used(&cx(Scope::Project), &["A.md"], &[".a"]));
        assert!(used(&cx(Scope::Local), &["A.md"], &[".a"]));
        assert!(!used(&cx(Scope::User), &["A.md"], &[".a"]));
        // A directory with only the file of a block shows no use, and one
        // that also contains a file with text outside the blocks does.
        std::fs::create_dir(dir.join(".a")).unwrap();
        std::fs::write(
            dir.join(".a/AGENTS.md"),
            "<!-- t:harness -->\nx\n<!-- /t:harness -->\n",
        )
        .unwrap();
        assert!(!used(&cx(Scope::User), &["A.md"], &[".a"]));
        std::fs::write(dir.join(".a/settings.json"), "{}\n").unwrap();
        assert!(used(&cx(Scope::User), &["A.md"], &[".a"]));
        // The null device has no text, and a named pipe can't be read.
        #[cfg(unix)]
        {
            let at = dir.join("B.md");
            std::os::unix::fs::symlink("/dev/null", &at).unwrap();
            assert!(!used(&cx(Scope::Project), &["B.md"], &[]));
            std::fs::remove_file(&at).unwrap();
            let made = std::process::Command::new("mkfifo").arg(&at).status();
            assert!(made.unwrap().success());
            assert!(used(&cx(Scope::Project), &["B.md"], &[]));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
