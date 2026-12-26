//! The reading of an integration's items from their sources.

use std::path::PathBuf;

use super::{Integration, Item, dispatched};
use crate::{
    Result,
    hook::HooksFile,
    integration::{Copies, Given, Source, TextFile, TextOf, skill, source},
};

impl Integration {
    /// The integration with the instructions read from the file `file`,
    /// their source, without the whole block of any tool. Each tool installs
    /// its block into a harness itself, so the file of a harness that gets a
    /// copy of the instructions would otherwise contain the block twice. A
    /// missing file gives no instructions (`KIT-17_AC-8`). A file with nothing
    /// but whitespace and blocks gives none either, but is still the source
    /// (`KIT-17_AC-14`).
    ///
    /// # Errors
    ///
    /// When the file exists but can't be read, or isn't UTF-8 text.
    // sokf-implements: KIT-17_AC-7
    // sokf-implements: KIT-17_AC-8
    // sokf-implements: KIT-17_AC-14
    // sokf-implements: KIT-17_AC-15
    // sokf-implements: KIT-17_AC-16
    pub fn instructions_from(mut self, file: impl Into<PathBuf>) -> Result<Self> {
        let src = self.source_of(Item::Instructions, file.into());
        if let Some(src) = src {
            self.instructions = source::instructions(&skill::read(&src)?);
            let text = self.instructions.as_deref().unwrap_or_default();
            let of = TextOf::Item(Item::Instructions);
            let file = TextFile::new(src, of, Copies::All, Given::Source);
            self.text_files.push(file.with_text(text));
        }
        Ok(self)
    }

    /// The integration with the skills of the directory `dir`, their source:
    /// each directory in `dir` that contains a `SKILL.md`, except hidden
    /// ones.
    ///
    /// # Errors
    ///
    /// When `dir` or a skill directory can't be read (`KIT-17_AC-6`).
    // sokf-implements: KIT-17_AC-9
    pub fn skills_from(mut self, dir: impl Into<PathBuf>) -> Result<Self> {
        if let Some(src) = self.source_of(Item::Skills, dir.into()) {
            let read = source::skills(&src)?;
            self.skills.extend(read.items);
            self.source_files.extend(read.files);
            self.text_files.extend(read.texts);
        }
        Ok(self)
    }

    /// The integration with the hooks of the hooks file `file`, their source
    /// (`KIT-24`). At install, the library adds one dispatch hook to each
    /// harness for the ordinary entries of each event, and one for each
    /// background entry whose kind the harness has. The integration records a
    /// warning about the file's hooks of an event or of a type that the
    /// library doesn't run, and about each setting of an entry that has no
    /// effect ([`HooksFile::other_settings`]).
    ///
    /// # Errors
    ///
    /// When the file isn't a hooks file (`KIT-24_AC-4`).
    // sokf-implements: KIT-24_AC-2
    // sokf-implements: KIT-24_AC-7
    pub fn hooks_from(mut self, file: impl Into<PathBuf>) -> Result<Self> {
        let Some(src) = self.source_of(Item::Hooks, file.into()) else {
            return Ok(self);
        };
        let hooks = HooksFile::read(&src)?.unwrap_or_default();
        let display = src.display();
        for name in hooks.other_events() {
            self.warnings.push(format!(
                "{display}: `{name}` hooks don't run: agent-harness-adapter runs {}",
                crate::hook::Event::ALL
                    .map(crate::hook::wire::event_name)
                    .join(", ")
            ));
        }
        if hooks.other_types() > 0 {
            self.warnings.push(format!(
                "{display}: hooks of a type other than `command` don't run"
            ));
        }
        // sokf-implements: KIT-24_AC-10
        for s in hooks.other_settings() {
            self.warnings.push(format!("{display}: {s}"));
        }
        let entries = dispatched(&hooks);
        self.dispatch = Some((src, entries));
        Ok(self)
    }

    /// The integration with the MCP servers of the MCP JSON file `file`,
    /// their source.
    ///
    /// # Errors
    ///
    /// When the file can't be read or isn't MCP JSON.
    pub fn mcp_servers_from(mut self, file: impl Into<PathBuf>) -> Result<Self> {
        if let Some(src) = self.source_of(Item::Mcp, file.into()) {
            let servers = source::mcp_servers(&src)?;
            if !servers.is_empty() {
                let of = TextOf::Item(Item::Mcp);
                let file = TextFile::new(src, of, Copies::All, Given::Source);
                self.text_files.push(file);
            }
            self.mcp_servers.extend(servers);
        }
        Ok(self)
    }

    /// The integration with the agents of the directory `dir`, their source:
    /// each file `<name>.md` in `dir`, kept as written, except a document
    /// ([`Agent::is_document`](crate::integration::Agent::is_document)).
    ///
    /// # Errors
    ///
    /// When `dir` or a Markdown file in it can't be read, when such a file isn't
    /// UTF-8 text, or when
    /// [`Agent::from_markdown`](crate::integration::Agent::from_markdown)
    /// refuses an agent.
    pub fn agents_from(mut self, dir: impl Into<PathBuf>) -> Result<Self> {
        if let Some(src) = self.source_of(Item::Agents, dir.into()) {
            let read = source::agents(&src)?;
            self.agents.extend(read.items);
            self.documents.extend(read.documents);
            self.source_files.extend(read.files);
            self.text_files.extend(read.texts);
        }
        Ok(self)
    }

    /// Records `path` as `item`'s source. When the source exists, it
    /// replaces any earlier source of `item`, and the function returns its
    /// absolute path. Otherwise, the function lists the source as missing
    /// and returns `None`.
    fn source_of(&mut self, item: Item, path: PathBuf) -> Option<PathBuf> {
        let src = Source::new(item, path);
        if src.exists() {
            let at = src.path.clone();
            self.sources.retain(|s| s.item != item);
            self.sources.push(src);
            Some(at)
        } else {
            self.missing.push(src);
            None
        }
    }
}
