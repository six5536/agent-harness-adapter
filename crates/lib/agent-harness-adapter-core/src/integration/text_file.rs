//! The files from which an integration took its texts, for the limit on what
//! the setup of a project's config copies (`KIT-32_AC-10`), and so that no run
//! writes a text into its own file (`KIT-17_AC-18`) or deletes the file
//! (`KIT-22_AC-19`).

use std::path::{Path, PathBuf};

use super::{Item, Skill, SourceFile};
use crate::fs::real;

/// A file from which an integration took a text that a harness can get a copy
/// of. A hooks file isn't such a file, because a harness gets only the hooks
/// that dispatch its entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TextFile {
    /// The file's path as the setup gives it, with its symbolic links.
    pub(crate) path: PathBuf,
    pub(super) of: TextOf,
    copies: Copies,
    pub(crate) given: Given,
    /// Whether the text is empty. A copy of an empty text shows nothing of the
    /// file.
    pub(crate) is_empty: bool,
}

/// How the setup gives a [`TextFile`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Given {
    /// The file is the manifest, which contains the text.
    Inline,
    /// The file is a source, or a file in one.
    Source,
    /// A text value gives the file, `{ file = … }`, with this path.
    File(String),
    /// The file is in this directory, which the setup gives for a skill.
    Skill(PathBuf),
}

/// What contains the text of a [`TextFile`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TextOf {
    /// An item, in every harness.
    Item(Item),
    /// A raw part of one harness.
    Part { harness: String, name: String },
}

/// The files of a file part that contain the text of a [`TextFile`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Copies {
    /// Every file, and the whole of a part of another kind.
    All,
    /// The file at this relative path.
    At(String),
    /// The file with this name, and any extension.
    Named(String),
}

impl TextFile {
    pub(crate) fn new(path: PathBuf, of: TextOf, copies: Copies, given: Given) -> Self {
        TextFile {
            path,
            of,
            copies,
            given,
            is_empty: false,
        }
    }

    /// This file, marked as empty when its text, `text`, is empty.
    pub(crate) fn with_text(self, text: &str) -> Self {
        TextFile {
            is_empty: text.is_empty(),
            ..self
        }
    }

    /// The files of `skill`, read from the directory `dir`, which the setup
    /// gives as `given`.
    // sokf-implements: KIT-32_AC-11
    pub(crate) fn of_skill(dir: &Path, skill: &Skill, given: &Given) -> Vec<Self> {
        let below = format!("{}/", skill.name());
        let files = skill.dir_files().into_iter();
        files
            .filter_map(|(at, text)| {
                let path = dir.join(at.strip_prefix(&below)?);
                let of = TextOf::Item(Item::Skills);
                let file = Self::new(path, of, Copies::At(at), given.clone());
                Some(file.with_text(&text))
            })
            .collect()
    }

    /// This file as a [`SourceFile`], when the setup gives the file for the text
    /// of an item. `None` for a file of a source, which the integration lists
    /// itself, and for the manifest and a file of a raw part, which belong to
    /// the tool.
    // sokf-implements: KIT-22_AC-19
    pub(crate) fn as_source_file(&self) -> Option<SourceFile> {
        let TextOf::Item(item) = &self.of else {
            return None;
        };
        let whole = SourceFile::whole(*item, &self.path);
        match (&self.given, &self.copies) {
            (Given::File(_), _) => Some(whole),
            (Given::Skill(dir), Copies::At(rel)) => Some(SourceFile {
                rel: rel.clone(),
                skill: Some(real(dir)),
                ..whole
            }),
            _ => None,
        }
    }

    /// Whether the text is in the file `rel` of a file part, or, without `rel`,
    /// in a part of another kind: the length of the name that decided it, or 0
    /// when none did, and `None` when the text isn't there. Two names can fit
    /// one file, such as `review` and `review.v2`, and the longer one is then
    /// right.
    pub(super) fn fit(&self, rel: Option<&str>) -> Option<usize> {
        match (&self.copies, rel) {
            (Copies::All, _) | (_, None) => Some(0),
            (Copies::At(at), Some(rel)) => (at == rel).then_some(at.len()),
            (Copies::Named(name), Some(rel)) => {
                let extension = rel.strip_prefix(name)?;
                extension.starts_with('.').then_some(name.len())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // sokf-tests: KIT-32_AC-11
    #[test]
    fn a_text_is_only_in_its_own_files() {
        let of = |copies| {
            let of = TextOf::Item(Item::Agents);
            TextFile::new("x".into(), of, copies, Given::Source)
        };
        let named = of(Copies::Named("review".into()));
        for (rel, is_in) in [
            ("review.md", true),
            ("review.agent.md", true),
            ("review", false),
            ("reviewer.md", false),
            ("a/review.md", false),
        ] {
            assert_eq!(named.fit(Some(rel)), is_in.then_some(6), "{rel}");
        }
        let at = of(Copies::At("review/notes".into()));
        assert_eq!(at.fit(Some("review/notes")), Some(12));
        assert_eq!(at.fit(Some("review/notes.md")), None);
        for file in [named, at, of(Copies::All)] {
            assert_eq!(file.fit(None), Some(0));
        }
        assert_eq!(of(Copies::All).fit(Some("any")), Some(0));
    }
}
