//! The checks of the files whose texts a run copies.
//!
//! The setup of a project's config has a limit: a run writes no text of a file
//! that a commit to the project's repository couldn't change, because the config
//! or a link of a clone could otherwise put a private file of the user into the
//! project. In every setup, a run writes no text into the file from which the
//! text comes, because the write would add a second copy of the text, or another
//! frontmatter, to the file.

use std::path::Path;

use serde_json::Value;

use crate::{
    Error, Result,
    fs::{one_line, real, shown},
    harness::{
        Markers, TextKind,
        examine::Examined,
        install::{Member, Run},
        part::Kind,
    },
    integration::{Given, Item},
};

impl Run {
    /// Refuses the write of the part `e`, or, for a file part, of its file
    /// `rel`, to `path` when the setup takes the text from the same file.
    /// Allows a reference, because it contains no text of its source.
    // sokf-implements: KIT-17_AC-18
    pub(super) fn check_own_file(
        &self,
        e: &Examined<'_>,
        rel: Option<&str>,
        path: &Path,
    ) -> Result<()> {
        if e.part.is_reference() {
            return Ok(());
        }
        let harness = self.members[e.member].harness.id();
        self.check_text_goes_to(path, harness, e.part.name(), rel)
    }

    /// Refuses the write to `path` of the text of the part `part` of `harness`,
    /// or of the part's file `rel`, when the text comes from the file to which
    /// `path` leads.
    fn check_text_goes_to(
        &self,
        path: &Path,
        harness: &str,
        part: &str,
        rel: Option<&str>,
    ) -> Result<()> {
        let place = real(path);
        let mut files = self.integration.text_files(harness, part, rel).into_iter();
        let Some(file) = files.find(|f| real(&f.path) == place) else {
            return Ok(());
        };
        let from = match &file.given {
            Given::File(given) if part == Item::Instructions.as_str() => {
                let given = Value::String(given.clone());
                format!(
                    ", or give the instructions as `{{ from = {} }}`, so that each agent that loads the file uses it in place",
                    one_line(&given.to_string())
                )
            }
            _ => String::new(),
        };
        Err(Error::OwnFile {
            file: one_line(&shown(&self.cx.root, &file.path)),
            part: one_line(part),
            harness: harness.to_string(),
            advice: format!("move the text to another file{from}"),
        })
    }

    /// Refuses the instructions when they come from the file in which `m` has
    /// its block of instructions.
    fn check_own_block(&self, m: &Member) -> Result<()> {
        let name = Item::Instructions.as_str();
        let part = m.profile.part(name).filter(|p| !p.is_reference());
        match part.map(|p| &p.kind) {
            Some(Kind::Region { file, .. }) if !m.refused.iter().any(|p| p == name) => {
                self.check_text_goes_to(&self.cx.path(file), m.harness.id(), name, None)
            }
            _ => Ok(()),
        }
    }

    /// Refuses the write of the part `e`, or, for a file part, of its file
    /// `rel`, when the text comes from a file outside the limit of the setup.
    /// Allows a reference, because it contains no text of its source.
    // sokf-implements: KIT-32_AC-10
    // sokf-implements: KIT-32_AC-12
    pub(super) fn check_copy(&self, e: &Examined<'_>, rel: Option<&str>) -> Result<()> {
        if e.part.is_reference() {
            return Ok(());
        }
        let harness = self.members[e.member].harness.id();
        self.check_texts(harness, e.part.name(), rel)
    }

    /// Refuses to show the texts of the file `path` of the part `e`, both the one
    /// that an install would write and the one that the run found, when either
    /// comes from a file outside the limit of the setup. The function checks the
    /// found text only for a file part, because no other part shows a whole
    /// file.
    // sokf-implements: KIT-32_AC-13
    pub(super) fn check_shown(&self, e: &Examined<'_>, path: &str) -> Result<()> {
        let rel = path.strip_prefix(&e.path).and_then(|p| p.strip_prefix('/'));
        self.check_copy(e, rel)?;
        match (&self.bounds, rel) {
            (Some(bounds), Some(_)) => {
                let harness = self.members[e.member].harness.id();
                bounds.admit_copy(&self.cx.path(path), Some(harness))
            }
            _ => Ok(()),
        }
    }

    fn check_texts(&self, harness: &str, part: &str, rel: Option<&str>) -> Result<()> {
        let Some(bounds) = &self.bounds else {
            return Ok(());
        };
        let files = self.integration.text_files(harness, part, rel);
        // The copy of an empty text shows nothing of the file.
        // sokf-implements: KIT-32_AC-12
        for file in files.iter().filter(|f| !f.is_empty) {
            bounds.admit_copy(&file.path, Some(harness))?;
        }
        Ok(())
    }

    /// Refuses instructions of the tool itself with a line that the library
    /// would read as a marker, or with an open code fence. The function returns
    /// another error for two kinds of files that the instructions can come from:
    /// for the file in which a harness has its block, the refusal of the write
    /// into it, which gives the cause, and for a file outside the limit of the
    /// setup, the refusal of the copy, which doesn't show the line.
    // sokf-implements: KIT-17_AC-12
    // sokf-implements: KIT-17_AC-19
    // sokf-implements: KIT-32_AC-10
    pub(super) fn check_handed(&self) -> Result<()> {
        let Some(text) = &self.handed else {
            return Ok(());
        };
        Markers::check_text(text, TextKind::Instructions).or_else(|e| {
            self.members
                .iter()
                .try_for_each(|m| self.check_own_block(m))?;
            for m in &self.members {
                self.check_texts(m.harness.id(), Item::Instructions.as_str(), None)?;
            }
            Err(e)
        })
    }
}
