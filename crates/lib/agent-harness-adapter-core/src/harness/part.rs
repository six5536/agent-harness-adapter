//! Profiles and parts: what a harness renders from a tool's integration,
//! with one profile for each harness and scope. The library embeds no
//! content in them.

use std::{fmt, sync::Arc};

use crate::{Result, harness::MergeOp};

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
            "the tool cannot remove {}",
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

/// One part of a profile, built by [`Part::files`], [`Part::region`],
/// [`Part::merge`], or [`Part::external`].
#[derive(Debug, Clone)]
pub struct Part {
    name: String,
    pub(crate) kind: Kind,
    reference: bool,
}

impl Part {
    fn new(name: impl Into<String>, kind: Kind) -> Self {
        Part {
            name: name.into(),
            kind,
            reference: false,
        }
    }

    /// The part as a reference, which points its harness at the item's
    /// source, such as with `@AGENTS.md`. The library therefore always
    /// writes the part, and never shares it or leaves it in place
    /// (`KIT-23`).
    // sokf-implements: KIT-23_AC-2
    #[must_use]
    pub fn reference(mut self) -> Self {
        self.reference = true;
        self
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

    /// Where the part is written, relative to the root and `/`-separated:
    /// the directory of a `file` part, the file of a region or a merge, or
    /// the location of an external part.
    pub fn location(&self) -> String {
        match &self.kind {
            Kind::Files { dir, .. } => dir.clone(),
            Kind::Region { file, .. } | Kind::Merge { file, .. } => file.clone(),
            Kind::External(ext) => ext.location(),
        }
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
}

/// A harness profile at one scope: its parts in profile order, as the
/// harness rendered them from the integration, then the raw parts.
#[derive(Debug, Clone)]
pub(crate) struct Profile {
    parts: Vec<Part>,
}

impl Profile {
    /// A profile of `parts` in profile order.
    pub(crate) fn new(parts: Vec<Part>) -> Self {
        Profile { parts }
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
