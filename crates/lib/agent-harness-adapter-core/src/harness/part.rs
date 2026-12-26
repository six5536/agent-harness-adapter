//! Profiles and parts: what a harness renders from a tool's integration,
//! with one profile for each harness and scope. The library embeds no
//! content in them.

use std::{fmt, path::Path, sync::Arc};

use crate::{
    Result,
    harness::{MergeOp, record::CopyKind},
    integration::Item,
};

// sokf:begin external-part
/// A part that the library doesn't write as a file. The tool reads and
/// writes the part itself, such as by running
/// `claude mcp add-json --scope user`.
// sokf-implements: KIT-2_AC-4
pub trait ExternalPart: fmt::Debug + Send + Sync {
    /// Where the part is, as the report shows it, such as
    /// `claude mcp (user)`.
    fn location(&self) -> String;
    /// The content that the tool wants. The library compares it by its text
    /// with what [`observe`] returns, ignoring line endings and a byte
    /// order mark, and stores its fingerprint in the record.
    ///
    /// [`observe`]: ExternalPart::observe
    fn expected(&self) -> String;
    /// The part's content now, or `None` when the part is absent.
    fn observe(&self) -> Result<Option<String>>;
    /// Writes the part so that it contains
    /// [`expected`](ExternalPart::expected).
    fn write(&self) -> Result<()>;
    /// Whether the tool can remove the part with [`remove`]. When it can't,
    /// uninstall keeps the part and warns.
    ///
    /// [`remove`]: ExternalPart::remove
    // sokf-implements: KIT-22_AC-5
    fn removable(&self) -> bool {
        false
    }
    /// Removes the part. Uninstall calls this method when
    /// [`removable`](ExternalPart::removable) returns `true`.
    fn remove(&self) -> Result<()> {
        Err(crate::Error::Refused(format!(
            "the tool can't remove {}",
            self.location()
        )))
    }
}
// sokf:end external-part

/// A part's kind and the content the tool wants there.
#[derive(Debug, Clone)]
pub(crate) enum Kind {
    /// `file`: the tool owns these files of `dir`, as pairs of a relative
    /// path and a text.
    Files {
        dir: String,
        files: Vec<(String, String)>,
    },
    /// `region`: the tool owns one block between its markers.
    Region { file: String, block: String },
    /// `merge`: the tool owns entries in the JSON or TOML file `file`.
    Merge { file: String, ops: Vec<MergeOp> },
    /// `external`: the tool reads and writes the part itself.
    External(Arc<dyn ExternalPart>),
}

impl Kind {
    /// The kind that the record gives a copy of a part of this kind.
    pub(crate) fn copy_kind(&self) -> CopyKind {
        match self {
            Kind::Files { .. } => CopyKind::Files,
            Kind::Region { .. } => CopyKind::Region,
            Kind::Merge { .. } => CopyKind::Merge,
            Kind::External(_) => CopyKind::External,
        }
    }
}

/// One part of a profile, built by [`Part::files`], [`Part::region`],
/// [`Part::merge`], or [`Part::external`].
#[derive(Debug, Clone)]
pub struct Part {
    name: String,
    pub(crate) kind: Kind,
    reference: bool,
    /// The files of a file part that came from an executable file, by their
    /// relative paths. Some of them might not be in the part.
    executable: Vec<String>,
}

impl Part {
    fn new(name: impl Into<String>, kind: Kind) -> Self {
        Part {
            name: name.into(),
            kind,
            reference: false,
            executable: Vec::new(),
        }
    }

    /// The part as a reference, which points its harness at the item's
    /// source, such as with `@AGENTS.md`. The library writes the part, unless
    /// another harness's part is a copy of the source that this harness always
    /// loads, even without the reference (`KIT-19`).
    // sokf-implements: KIT-23_AC-2
    #[must_use]
    pub fn reference(mut self) -> Self {
        self.reference = true;
        self
    }

    /// The part, with `files` as the files that came from executable files.
    pub(crate) fn with_executable(mut self, files: Vec<String>) -> Self {
        self.executable = files;
        self
    }

    /// Whether the file `rel` of the part came from an executable file.
    pub(crate) fn is_executable(&self, rel: &str) -> bool {
        self.executable.iter().any(|f| f == rel)
    }

    /// Whether the part is a reference.
    pub fn is_reference(&self) -> bool {
        self.reference
    }

    /// A `file` part: `files`, as pairs of a relative path and a text,
    /// under the directory `dir`, written with LF line endings.
    // sokf-implements: KIT-2_AC-1
    pub fn files(
        name: impl Into<String>,
        dir: impl Into<String>,
        files: Vec<(String, String)>,
    ) -> Self {
        Self::new(
            name,
            Kind::Files {
                dir: dir.into(),
                files,
            },
        )
    }

    /// A `region` part in `file`. A harness chooses the file when it
    /// renders, from the files under the root.
    // sokf-implements: KIT-2_AC-2
    pub fn region(
        name: impl Into<String>,
        file: impl Into<String>,
        block: impl Into<String>,
    ) -> Self {
        Self::new(
            name,
            Kind::Region {
                file: file.into(),
                block: block.into(),
            },
        )
    }

    /// A `merge` part: `ops` applied to the JSON object in `file`, or to the
    /// TOML document when `file` ends in `.toml`.
    pub fn merge(name: impl Into<String>, file: impl Into<String>, ops: Vec<MergeOp>) -> Self {
        Self::new(
            name,
            Kind::Merge {
                file: file.into(),
                ops,
            },
        )
    }

    /// An `external` part.
    pub fn external(name: impl Into<String>, part: Arc<dyn ExternalPart>) -> Self {
        Self::new(name, Kind::External(part))
    }

    /// The part's name, as `--without` and the report use it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether this is a file part without files, for which an install writes
    /// nothing, such as when each of its places leads elsewhere through a link.
    pub(super) fn has_no_files(&self) -> bool {
        matches!(&self.kind, Kind::Files { files, .. } if files.is_empty())
    }

    /// Where the part is written: the directory of a `file` part, the file
    /// of a region or a merge, or the location of an external part. A
    /// directory or a file is relative to the root and `/`-separated, or a
    /// whole path when a variable moved the harness's folder out of the
    /// root.
    pub fn location(&self) -> String {
        match &self.kind {
            Kind::Files { dir, .. } => dir.clone(),
            Kind::Region { file, .. } | Kind::Merge { file, .. } => file.clone(),
            Kind::External(ext) => ext.location(),
        }
    }

    /// The part with `at` applied to its location. An external part stays as
    /// it is, because its location is a text for the report, not a path.
    pub(crate) fn relocated(mut self, at: impl Fn(&str) -> String) -> Self {
        match &mut self.kind {
            Kind::Files { dir: l, .. }
            | Kind::Region { file: l, .. }
            | Kind::Merge { file: l, .. } => {
                *l = at(l);
            }
            Kind::External(_) => {}
        }
        self
    }

    /// A `merge` part's operations.
    #[cfg(test)]
    pub(crate) fn ops(&self) -> &[MergeOp] {
        match &self.kind {
            Kind::Merge { ops, .. } => ops,
            _ => &[],
        }
    }

    /// Whether `self` and `other` write the same content to the same
    /// location, whatever their names. External parts compare by their
    /// location and their expected content.
    pub(crate) fn same_content(&self, other: &Part) -> bool {
        match (&self.kind, &other.kind) {
            (Kind::Files { dir: a, files: x }, Kind::Files { dir: b, files: y }) => {
                a == b && x == y
            }
            (Kind::Region { file: a, block: x }, Kind::Region { file: b, block: y }) => {
                a == b && x == y
            }
            (Kind::Merge { file: a, ops: x }, Kind::Merge { file: b, ops: y }) => a == b && x == y,
            (Kind::External(x), Kind::External(y)) => {
                x.location() == y.location() && x.expected() == y.expected()
            }
            _ => false,
        }
    }

    /// Whether `self` and `other` are both the tool's block in the same file,
    /// whatever its text.
    pub(crate) fn same_block(&self, other: &Part) -> bool {
        match (&self.kind, &other.kind) {
            (Kind::Region { file: a, .. }, Kind::Region { file: b, .. }) => a == b,
            _ => false,
        }
    }

    /// Whether a harness with the part `other` can read the files of `self`:
    /// one of them has the extension of one of `other`'s files. Always true
    /// when `other` has no files, and for parts of other kinds.
    pub(crate) fn has_file_type_of(&self, other: &Part) -> bool {
        let (Kind::Files { files: a, .. }, Kind::Files { files: b, .. }) =
            (&self.kind, &other.kind)
        else {
            return true;
        };
        let same = |x: &str, y: &str| Path::new(x).extension() == Path::new(y).extension();
        b.is_empty() || a.iter().any(|(x, _)| b.iter().any(|(y, _)| same(x, y)))
    }
}

/// A harness profile at one scope: its parts in profile order, as the
/// harness rendered them from the integration, then the raw parts.
#[derive(Debug, Clone)]
pub(crate) struct Profile {
    parts: Vec<Part>,
    /// The links that lead to the wrong place in a source, each with the name
    /// of the part that leaves out the skill or the agent there.
    other_links: Vec<(String, String)>,
}

impl Profile {
    /// A profile of `parts` in profile order.
    pub(crate) fn new(parts: Vec<Part>) -> Self {
        Profile {
            parts,
            other_links: Vec::new(),
        }
    }

    /// The profile with the links `other_links`, each with its part's name.
    pub(super) fn with_other_links(mut self, other_links: Vec<(String, String)>) -> Self {
        self.other_links = other_links;
        self
    }

    /// Whether the part for `item` lacks files because of a link to the wrong
    /// place in a source.
    pub(super) fn has_other_link(&self, item: Item) -> bool {
        let mut links = self.other_links.iter();
        links.any(|(part, _)| part == item.as_str())
    }

    /// The links that lead to the wrong place in a source, each with the name
    /// of the part that leaves out the skill or the agent there.
    pub(super) fn other_links(&self) -> &[(String, String)] {
        &self.other_links
    }

    /// The parts, in profile order.
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The part named `name`.
    pub fn part(&self, name: &str) -> Option<&Part> {
        self.parts.iter().find(|p| p.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Ext;

    impl ExternalPart for Ext {
        fn location(&self) -> String {
            "ext (user)".into()
        }
        fn expected(&self) -> String {
            "x".into()
        }
        fn observe(&self) -> Result<Option<String>> {
            Ok(None)
        }
        fn write(&self) -> Result<()> {
            Ok(())
        }
    }

    // sokf-tests: KIT-2_AC-1
    // sokf-tests: KIT-2_AC-2
    // sokf-tests: KIT-2_AC-4
    #[test]
    fn constructors_set_the_kind() {
        let p = Profile::new(vec![
            Part::files(
                "skills",
                ".claude/skills/t",
                vec![("SKILL.md".into(), "s".into())],
            ),
            Part::region("notes", "NOTES.md", "n"),
            Part::merge("hooks", ".claude/settings.json", vec![]),
            Part::external("mcp", Arc::new(Ext)),
        ]);
        assert_eq!(p.parts().len(), 4);
        assert!(
            matches!(&p.part("skills").unwrap().kind, Kind::Files { dir, .. } if dir == ".claude/skills/t")
        );
        assert!(matches!(
            &p.part("notes").unwrap().kind,
            Kind::Region { file, .. } if file == "NOTES.md"
        ));
        let locations: Vec<_> = p.parts().iter().map(Part::location).collect();
        assert_eq!(
            locations,
            [
                ".claude/skills/t",
                "NOTES.md",
                ".claude/settings.json",
                "ext (user)"
            ]
        );
        let parts = p.parts();
        assert!(parts[0].same_content(&parts[0].clone()));
        assert!(!parts[0].same_content(&parts[1]));
        assert!(parts[1].same_content(&Part::region("other name", "NOTES.md", "n")));
        assert!(!parts[1].same_content(&Part::region("notes", "NOTES.md", "m")));
        assert!(parts[2].same_content(&Part::merge("x", ".claude/settings.json", vec![])));
        assert!(parts[3].same_content(&Part::external("y", Arc::new(Ext))));
        assert!(matches!(&p.part("hooks").unwrap().kind, Kind::Merge { .. }));
        assert!(matches!(&p.part("mcp").unwrap().kind, Kind::External(_)));
        assert_eq!(p.part("mcp").unwrap().name(), "mcp");
        assert!(p.part("nope").is_none());
    }
}
