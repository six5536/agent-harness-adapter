//! The check of whether a harness is in use (`HAR-16`), from its own files.

use std::path::Path;

use crate::harness::{Context, Markers, Scope};

/// Whether one of the paths `project`, at the project and the local scope,
/// or `user`, at the user scope, shows use under the context's root. A file
/// shows use when it contains text outside the tools' blocks, or can't be
/// read as text. A directory shows use when it contains a directory or such
/// a file, or can't be read. A file of the tools' blocks alone shows no use,
/// because the adapter might have written it for a block.
// sokf-implements: HAR-16_AC-2
pub(crate) fn used(cx: &Context, project: &[&str], user: &[&str]) -> bool {
    let paths = if cx.scope == Scope::User {
        user
    } else {
        project
    };
    paths.iter().any(|p| {
        let path = cx.root.join(p);
        if path.is_dir() {
            dir_used(&path)
        } else {
            file_used(&path)
        }
    })
}

/// Whether a file shows use: it contains text outside the tools' blocks, or
/// it exists and can't be read as text, and so is the user's.
fn file_used(path: &Path) -> bool {
    match std::fs::read_to_string(path) {
        Ok(t) => Markers::own_text(&t),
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

    // sokf-tests: HAR-16_AC-2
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
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
