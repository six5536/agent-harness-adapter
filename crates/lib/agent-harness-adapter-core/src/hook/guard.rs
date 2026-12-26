//! The loop guard of a blocking hook, which records the plain hash of the
//! last text on which the hook blocked. The guard keeps one file for each
//! key, such as a repository or a session, in a directory chosen by the
//! caller. A hook that would block twice on the same text lets the agent
//! stop instead.

use std::{fs, path::PathBuf};

use crate::{
    eol::normalise,
    fs::{read_text, replace},
    harness,
};

/// A loop guard that keeps its files in one directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopGuard {
    dir: PathBuf,
}

impl LoopGuard {
    /// A guard that keeps its files in `dir`. A write creates `dir` when it is
    /// missing, with a `.gitignore` of `*`, so that git ignores the directory
    /// when it is inside a repository.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        LoopGuard { dir: dir.into() }
    }

    /// The guard file of `key`, `<name>.hash`. The name is the key itself
    /// when the key has 1 to 64 characters, all from `[A-Za-z0-9_-]`, else
    /// the hexadecimal digits of the key's plain hash.
    fn path(&self, key: &str) -> PathBuf {
        let safe = !key.is_empty()
            && key.len() <= 64
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        let name = if safe {
            key.to_string()
        } else {
            harness::digits(key.as_bytes())
        };
        self.dir.join(format!("{name}.hash"))
    }

    /// The hash last recorded for `key`, or `None` when there is none.
    fn read(&self, key: &str) -> Option<String> {
        let text = read_text(&self.path(key)).ok()??;
        let text = text.trim().to_string();
        (!text.is_empty()).then_some(text)
    }

    /// Records `hash` for `key`, and fails silently, because the guard is a
    /// cache. A clone can contain the guard's directory with links in it, so
    /// the function follows no link at a file that it writes.
    // sokf-implements: KIT-12_AC-2
    // sokf-implements: KIT-12_AC-3
    fn write(&self, key: &str, hash: &str) {
        if !self.dir.is_dir() {
            let _ = replace(&self.dir.join(".gitignore"), b"*\n");
        }
        let _ = replace(&self.path(key), format!("{hash}\n").as_bytes());
    }

    /// Forgets `key`, such as after the hook stops blocking.
    pub fn clear(&self, key: &str) {
        let _ = fs::remove_file(self.path(key));
    }

    /// Whether the hook should block on `text` for `key`: `false` when the
    /// hook blocked on the same text the last time, else `true`, after the
    /// guard records the plain hash of the text with LF line endings.
    // sokf-implements: KIT-12_AC-1
    pub fn should_block(&self, key: &str, text: &str) -> bool {
        let hash = harness::plain(normalise(text).as_bytes()).to_string();
        if self.read(key).as_deref() == Some(hash.as_str()) {
            return false;
        }
        self.write(key, &hash);
        true
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::test_support::temp_dir;

    // sokf-tests: KIT-12_AC-2
    #[test]
    fn reads_what_it_wrote_per_key() {
        let dir = temp_dir("guard");
        let guard = LoopGuard::new(dir.join("cache"));
        assert_eq!(guard.read("repo"), None);
        guard.write("repo", "ss1:bytes:01");
        assert_eq!(guard.read("repo").as_deref(), Some("ss1:bytes:01"));
        assert_eq!(
            fs::read_to_string(dir.join("cache/.gitignore")).unwrap(),
            "*\n"
        );
        assert!(dir.join("cache/repo.hash").is_file());
        // Each key has its own file, and an unsafe key's file is named by
        // the key's hash.
        assert_eq!(guard.read("other"), None);
        guard.write("a/../b c", "ss1:bytes:02");
        assert_eq!(guard.read("a/../b c").as_deref(), Some("ss1:bytes:02"));
        assert!(!dir.join("b c.hash").exists());
        // The unsafe key's file is named by the 32 hexadecimal digits of the
        // key's plain hash.
        let names: Vec<String> = fs::read_dir(dir.join("cache"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != ".gitignore" && n != "repo.hash" && n != "other.hash")
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        let stem = names[0].strip_suffix(".hash").unwrap();
        assert_eq!(stem.len(), 32, "{stem}");
        assert!(stem.bytes().all(|b| b.is_ascii_hexdigit()), "{stem}");
        // Keys that differ only in a CRLF are two keys.
        guard.write("a\r\nb", "ss1:bytes:04");
        assert_eq!(guard.read("a\nb"), None);
        let long = "k".repeat(65);
        guard.write(&long, "ss1:bytes:03");
        assert_eq!(guard.read(&long).as_deref(), Some("ss1:bytes:03"));
        assert!(!dir.join("cache").join(format!("{long}.hash")).exists());
        guard.clear("repo");
        assert_eq!(guard.read("repo"), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    // sokf-tests: KIT-12_AC-2
    #[test]
    fn a_directory_that_exists_gets_no_gitignore() {
        let dir = temp_dir("guard-there");
        LoopGuard::new(&dir).write("k", "h");
        assert!(dir.join("k.hash").is_file() && !dir.join(".gitignore").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    // sokf-tests: KIT-12_AC-3
    #[cfg(unix)]
    #[test]
    fn a_link_at_a_file_is_replaced() {
        let dir = temp_dir("guard-link");
        fs::create_dir(dir.join("cache")).unwrap();
        fs::write(dir.join("mine"), "mine").unwrap();
        for (name, to) in [
            ("k.hash", "../mine"),
            ("new.hash", "../none"),
            (".gitignore", "../ignore"),
        ] {
            std::os::unix::fs::symlink(to, dir.join("cache").join(name)).unwrap();
        }
        let guard = LoopGuard::new(dir.join("cache"));
        for key in ["k", "new"] {
            assert!(guard.should_block(key, "t"));
            assert!(!guard.should_block(key, "t"));
        }
        assert_eq!(fs::read_to_string(dir.join("mine")).unwrap(), "mine");
        assert!(!dir.join("none").exists() && !dir.join("ignore").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    // sokf-tests: KIT-12_AC-1
    #[test]
    fn blocks_once_per_text() {
        let dir = temp_dir("guard-block");
        let guard = LoopGuard::new(&dir);
        assert!(guard.should_block("s1", "2 errors"));
        assert!(!guard.should_block("s1", "2 errors"));
        assert!(!guard.should_block("s1", "2 errors\r\n".trim_end()));
        assert!(guard.should_block("s3", "2 errors\n3 more\n"));
        assert!(!guard.should_block("s3", "2 errors\r\n3 more\r\n"));
        assert!(guard.should_block("s2", "2 errors"));
        assert!(guard.should_block("s1", "1 error"));
        assert!(guard.should_block("s1", "2 errors"));
        fs::remove_dir_all(&dir).unwrap();
    }

    // sokf-tests: KIT-12_AC-2
    #[test]
    fn an_unwritable_directory_is_silent() {
        let dir = temp_dir("guard-unwritable");
        fs::write(dir.join("file"), "x").unwrap();
        let guard = LoopGuard::new(dir.join("file"));
        guard.write("k", "h");
        assert_eq!(guard.read("k"), None);
        // The guard records nothing, so it blocks every time.
        assert!(guard.should_block("k", "t"));
        assert!(guard.should_block("k", "t"));
        fs::remove_dir_all(&dir).unwrap();
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        // sokf-tests: KIT_P-7
        #[test]
        fn the_guard_blocks_once_per_text(texts in prop::collection::vec(prop::sample::select(vec!["", "1 error", "2 errors"]), 1..10)) {
            let dir = temp_dir("guard-prop");
            let guard = LoopGuard::new(dir.join("cache"));
            let mut last: Option<&str> = None;
            for text in texts {
                let blocked = guard.should_block("session", text);
                prop_assert_eq!(blocked, last != Some(text));
                if blocked {
                    last = Some(text);
                }
            }
            let _ = fs::remove_dir_all(&dir);
        }
    }
}
