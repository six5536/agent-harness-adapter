//! Agent skills: declared, or read from a skill directory.

use std::{
    fs,
    path::{Path, PathBuf},
};

use super::items::yaml_scalar;
use crate::{Error, Result, fs::is_executable, jsonc::without_mark};

/// An agent skill: `<name>/SKILL.md`, whose frontmatter has the keys `name`
/// and `description`, and extra files beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    name: String,
    description: String,
    body: String,
    files: Vec<(String, String)>,
    /// `SKILL.md` as read from a skill directory, without a byte order mark, and
    /// otherwise written unchanged by the library.
    original: Option<String>,
    /// The files that came from an executable file, by their paths relative to
    /// the skill's directory.
    executable: Vec<String>,
}

impl Skill {
    /// A skill named `name`, of lowercase letters, digits, and `-`, with the
    /// description `description`, and with `body` after the frontmatter.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Skill {
            name: name.into(),
            description: description.into(),
            body: without_mark(&body.into()).to_string(),
            files: Vec::new(),
            original: None,
            executable: Vec::new(),
        }
    }

    /// The skill in the directory `dir`: its `SKILL.md`, written unchanged but
    /// without a byte order mark at its start, with the name and the description
    /// from its frontmatter, and every other file under `dir`, except hidden
    /// ones, as an extra file.
    ///
    /// # Errors
    ///
    /// [`Error::File`] when `SKILL.md` is missing or has no frontmatter, when
    /// its frontmatter has no `name` of lowercase letters, digits, and `-`,
    /// when a file isn't UTF-8 text, when a file or a directory, other than a
    /// hidden one, has a name that isn't valid UTF-8, or when a symbolic link
    /// leads back to a directory above it. [`Error::Io`] when a file or a
    /// directory can't be read.
    pub fn from_dir(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = dir.as_ref();
        let path = dir.join("SKILL.md");
        let display = path.display().to_string();
        if !path.is_file() {
            return Err(Error::file(display, "no such file"));
        }
        let mut files = Vec::new();
        collect(dir, "", &mut Vec::new(), &mut files)?;
        let mut skill = Self::from_texts(&display, &read(&path)?, files)?;
        let rels = skill.files.iter().map(|(rel, _)| rel.as_str());
        skill.executable = std::iter::once("SKILL.md")
            .chain(rels)
            .filter(|rel| is_executable(&dir.join(rel)))
            .map(str::to_string)
            .collect();
        Ok(skill)
    }

    /// The skill in `text`, the text of the `SKILL.md` at `path`, which error
    /// messages give. The skill has no extra files.
    ///
    /// # Errors
    ///
    /// [`Error::File`] when `text` has no frontmatter, or when its frontmatter
    /// has no `name` of lowercase letters, digits, and `-`.
    pub fn from_markdown(text: &str, path: &Path) -> Result<Self> {
        Self::from_texts(&path.display().to_string(), text, Vec::new())
    }

    /// The skill whose `SKILL.md`, shown as `display` in an error, contains
    /// `skill_md`, with the extra files `files`.
    pub(super) fn from_texts(
        display: &str,
        skill_md: &str,
        files: Vec<(String, String)>,
    ) -> Result<Self> {
        // Codex reads no frontmatter after a byte order mark, so no copy has one.
        let skill_md = without_mark(skill_md);
        let (front, body) = split_frontmatter(skill_md)
            .ok_or_else(|| Error::file(display, "no frontmatter between `---` lines at the top"))?;
        let name = field(front, "name").filter(|n| is_name(n)).ok_or_else(|| {
            Error::file(
                display,
                "the frontmatter has no `name` of lowercase letters, digits, and `-`",
            )
        })?;
        let description = field(front, "description").unwrap_or_default();
        let body = body
            .strip_prefix("\r\n")
            .or_else(|| body.strip_prefix('\n'))
            .unwrap_or(body)
            .to_string();
        Ok(Skill {
            name,
            description,
            body,
            files,
            original: Some(skill_md.to_string()),
            executable: Vec::new(),
        })
    }

    /// The skill with an extra file at `path`, relative to the skill's
    /// directory.
    #[must_use]
    pub fn file(mut self, path: impl Into<String>, text: impl Into<String>) -> Self {
        self.files.push((path.into(), text.into()));
        self
    }

    /// The skill, with its extra file at `path` as one that came from an
    /// executable file.
    pub(crate) fn with_executable(mut self, path: impl Into<String>) -> Self {
        self.executable.push(path.into());
        self
    }

    /// The files of [`dir_files`](Skill::dir_files) that came from an executable
    /// file, by their paths there.
    pub(crate) fn executable_files(&self) -> impl Iterator<Item = String> {
        let files = self.executable.iter();
        files.map(|rel| format!("{}/{rel}", self.name))
    }

    /// The skill's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The skill's description.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// The skill's body.
    pub fn body(&self) -> &str {
        &self.body
    }

    /// The extra files, as pairs of a path relative to the skill's directory
    /// and a text.
    pub fn files(&self) -> &[(String, String)] {
        &self.files
    }

    /// The skill's files under a skills directory: `<name>/SKILL.md`, as
    /// read from a skill directory or else rendered, then `<name>/<path>` for
    /// each extra file.
    pub fn dir_files(&self) -> Vec<(String, String)> {
        let skill_md = self.original.clone().unwrap_or_else(|| {
            format!(
                "---\nname: {}\ndescription: {}\n---\n\n{}",
                yaml_scalar(&self.name),
                yaml_scalar(&self.description),
                self.body
            )
        });
        let mut out = vec![(format!("{}/SKILL.md", self.name), skill_md)];
        out.extend(
            self.files
                .iter()
                .map(|(p, t)| (format!("{}/{p}", self.name), t.clone())),
        );
        out
    }
}

/// The text of the file `path`, or an error when the file can't be read or
/// isn't UTF-8 text.
pub(super) fn read(path: &Path) -> Result<String> {
    let bytes = crate::fs::read(path).map_err(|e| Error::io(path, e))?;
    String::from_utf8(bytes).map_err(|_| Error::file(path.display().to_string(), "not UTF-8 text"))
}

/// Every file under `dir`, except its top `SKILL.md` and hidden entries, in
/// path order, as pairs of a path, with `rel` before it and `/` between its
/// parts, and a text. `above` lists the directories being read, so that the
/// function refuses a symbolic link back into one of them instead of
/// following it forever. A file that the library can't copy is an error, not a
/// warning, because the skill's instructions can need the file.
fn collect(
    dir: &Path,
    rel: &str,
    above: &mut Vec<PathBuf>,
    out: &mut Vec<(String, String)>,
) -> Result<()> {
    let real = fs::canonicalize(dir).map_err(|e| Error::io(dir, e))?;
    if above.contains(&real) {
        return Err(Error::file(
            dir.display().to_string(),
            "links back to a directory above it",
        ));
    }
    above.push(real);
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| Error::io(dir, e))?
        .collect::<std::io::Result<_>>()
        .map_err(|e| Error::io(dir, e))?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for e in entries {
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = e.path();
        let at = format!("{rel}{}", crate::fs::utf8_name(&path)?);
        if at == "SKILL.md" {
            continue;
        }
        if path.is_dir() {
            collect(&path, &format!("{at}/"), above, out)?;
        } else {
            out.push((at, read(&path)?));
        }
    }
    above.pop();
    Ok(())
}

/// The frontmatter of `text`, between a first line `---` and the next line
/// `---`, and the text after it.
pub(super) fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((&rest[..at], &rest[at + line.len()..]));
        }
        at += line.len();
    }
    None
}

/// The value of the top-level key `key` of the frontmatter `front`: a plain
/// or quoted scalar, or a `|` or `>` block, whose lines are joined by a line
/// break or by a space.
pub(super) fn field(front: &str, key: &str) -> Option<String> {
    let mut lines = front.lines();
    while let Some(line) = lines.next() {
        let Some(value) = line.strip_prefix(key).and_then(|r| r.strip_prefix(':')) else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() || value.starts_with(['|', '>']) {
            let sep = if value.starts_with('|') { "\n" } else { " " };
            let block: Vec<&str> = lines
                .take_while(|l| l.trim().is_empty() || l.starts_with([' ', '\t']))
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            return Some(block.join(sep));
        }
        return Some(unquote(value));
    }
    None
}

fn unquote(value: &str) -> String {
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        serde_json::from_str(value).unwrap_or_else(|_| value[1..value.len() - 1].to_string())
    } else if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        value[1..value.len() - 1].replace("''", "'")
    } else {
        value.to_string()
    }
}

/// Whether `name` is a skill name, of lowercase letters, digits, and `-`.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::temp_dir;

    #[test]
    fn a_skill_renders_its_directory() {
        let s = Skill::new("tool", "Use the tool: always.", "# Tool\n").file("ref.md", "r\n");
        assert_eq!(
            s.dir_files(),
            vec![
                (
                    "tool/SKILL.md".to_string(),
                    "---\nname: tool\ndescription: \"Use the tool: always.\"\n---\n\n# Tool\n"
                        .to_string()
                ),
                ("tool/ref.md".to_string(), "r\n".to_string()),
            ]
        );
        assert_eq!(
            (s.name(), s.description(), s.body(), s.files().len()),
            ("tool", "Use the tool: always.", "# Tool\n", 1)
        );
    }

    #[test]
    fn a_skill_directory_is_read_as_it_is() {
        let dir = temp_dir("skill-dir");
        let skill_md = "---\nname: review\ndescription: >\n  Reviews code\n  carefully.\nlicense: MIT\nallowed-tools: Read\n---\n\n# Review\n";
        fs::write(dir.join("SKILL.md"), skill_md).unwrap();
        fs::create_dir_all(dir.join("scripts/sub")).unwrap();
        fs::write(dir.join("scripts/sub/b.sh"), "b\n").unwrap();
        fs::write(dir.join("a.md"), "a\n").unwrap();
        fs::write(dir.join(".DS_Store"), [0xFF, 0xFE]).unwrap();
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join(".git/x"), "x").unwrap();
        let s = Skill::from_dir(&dir).unwrap();
        assert_eq!(
            (s.name(), s.description(), s.body()),
            ("review", "Reviews code carefully.", "# Review\n")
        );
        assert_eq!(
            s.dir_files(),
            vec![
                ("review/SKILL.md".to_string(), skill_md.to_string()),
                ("review/a.md".to_string(), "a\n".to_string()),
                ("review/scripts/sub/b.sh".to_string(), "b\n".to_string()),
            ]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_bad_skill_directory_is_refused_naming_the_file() {
        let dir = temp_dir("skill-bad");
        let refused = |dir: &Path| Skill::from_dir(dir).unwrap_err().to_string();
        assert!(
            refused(&dir).contains("SKILL.md: no such file"),
            "{}",
            refused(&dir)
        );
        fs::write(dir.join("SKILL.md"), "# no frontmatter\n").unwrap();
        assert!(refused(&dir).contains("no frontmatter"));
        fs::write(dir.join("SKILL.md"), "---\nname: Bad Name\n---\n").unwrap();
        assert!(refused(&dir).contains("no `name`"));
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: \"ok\"\ndescription: 'it''s'\n---\nx",
        )
        .unwrap();
        fs::write(dir.join("logo.png"), [0x89, 0x50, 0xFF]).unwrap();
        let e = refused(&dir);
        assert!(
            e.contains("logo.png") && e.contains("not UTF-8 text"),
            "{e}"
        );
        fs::remove_file(dir.join("logo.png")).unwrap();
        let s = Skill::from_dir(&dir).unwrap();
        assert_eq!((s.name(), s.description(), s.body()), ("ok", "it's", "x"));
        fs::write(
            dir.join("SKILL.md"),
            "---\r\nname: ok\r\n---\r\n\r\nbody\r\n",
        )
        .unwrap();
        assert_eq!(Skill::from_dir(&dir).unwrap().body(), "body\r\n");
        #[cfg(target_os = "linux")]
        {
            use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _};
            let odd = dir.join(OsStr::from_bytes(b"a\xff"));
            fs::create_dir(&odd).unwrap();
            let e = refused(&dir);
            assert!(e.contains("a\u{fffd}: the name is not UTF-8"), "{e}");
            fs::rename(odd, dir.join(OsStr::from_bytes(b".a\xff"))).unwrap();
            assert_eq!(Skill::from_dir(&dir).unwrap().files(), []);
        }
        #[cfg(unix)]
        {
            fs::create_dir_all(dir.join("sub")).unwrap();
            std::os::unix::fs::symlink(&dir, dir.join("sub/up")).unwrap();
            let e = refused(&dir);
            assert!(e.contains("links back to a directory above it"), "{e}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_text_of_a_skill_gives_a_skill_without_files() {
        let path = Path::new("s/SKILL.md");
        let text = "---\nname: s\ndescription: S.\n---\n\nLook.\n";
        let s = Skill::from_markdown(text, path).unwrap();
        assert_eq!(
            (s.name(), s.description(), s.body()),
            ("s", "S.", "Look.\n")
        );
        assert_eq!(s.dir_files(), [("s/SKILL.md".into(), text.into())]);
        let e = Skill::from_markdown("# S\n", path).unwrap_err();
        assert!(e.to_string().starts_with("s/SKILL.md: no frontmatter"));
    }

    #[test]
    fn frontmatter_fields() {
        let front = "name: x\ndescription: |\n  one\n  two\nother: \"a\\tb\"\n";
        assert_eq!(field(front, "description").unwrap(), "one\ntwo");
        assert_eq!(field(front, "other").unwrap(), "a\tb");
        assert_eq!(field(front, "missing"), None);
        assert_eq!(
            split_frontmatter("---\r\na: 1\r\n---\r\nrest"),
            Some(("a: 1\r\n", "rest"))
        );
        assert_eq!(split_frontmatter("---\nnever closed\n"), None);
        assert!(is_name("a-1") && !is_name("") && !is_name("../x"));
    }
}
