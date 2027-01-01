//! The reading of an integration's items from their sources. Each function
//! reads its source at once, so that a source with a mistake is an error before
//! an install changes any file.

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
    /// missing file gives no instructions. A file with nothing but whitespace
    /// and blocks gives none either, but is still the source.
    ///
    /// # Errors
    ///
    /// When the file exists but can't be read, or isn't UTF-8 text.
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
    /// ones. Of several skills with one `name`, an install uses the one whose
    /// directory has that name, or else the first by path, and the integration
    /// records a warning about each of the others.
    ///
    /// # Errors
    ///
    /// When `dir` or a skill directory can't be read.
    pub fn skills_from(mut self, dir: impl Into<PathBuf>) -> Result<Self> {
        if let Some(src) = self.source_of(Item::Skills, dir.into()) {
            let read = source::skills(&src)?;
            let names = read.items.iter().map(|i| i.name().to_string());
            self.source_names.insert(Item::Skills, names.collect());
            self.skills.extend(read.items);
            self.warnings.extend(read.warnings);
            self.source_files.extend(read.files);
            self.text_files.extend(read.texts);
        }
        Ok(self)
    }

    /// The integration with the hooks of the hooks file `file`, their source.
    /// At install, the library adds one dispatch hook to each
    /// harness for the ordinary entries of each event, and one for each
    /// background entry whose kind the harness has. The integration records a
    /// warning about the file's hooks of an event or of a type that the
    /// library doesn't run, and about each setting of an entry that has no
    /// effect ([`HooksFile::other_settings`]).
    ///
    /// # Errors
    ///
    /// When the file isn't a hooks file.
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
        for s in hooks.other_settings() {
            self.warnings.push(format!("{display}: {s}"));
        }
        self.source_hooks = Vec::new();
        for event in hooks.events() {
            let entries = hooks.groups(event).iter().flat_map(|g| &g.hooks);
            let commands = entries.filter_map(|e| e.command.clone());
            self.source_hooks.extend(commands.map(|c| (event, c)));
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
            let names = servers.iter().map(|i| i.name().to_string());
            self.source_names.insert(Item::Mcp, names.collect());
            self.mcp_servers.extend(servers);
        }
        Ok(self)
    }

    /// The integration with the agents of the directory `dir`, their source:
    /// each file `<name>.md` in `dir`, kept as written, except a document
    /// ([`Agent::is_document`](crate::integration::Agent::is_document)). Of
    /// several agents with one `name`, an install uses the one whose file has
    /// that name, or else the first by path, with the files
    /// `<name>.<suffix>.md` last, and the integration records a warning about
    /// each of the others. It records none about a file `<name>.<suffix>.md` with the same
    /// text.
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
            let names = read.items.iter().map(|i| i.name().to_string());
            self.source_names.insert(Item::Agents, names.collect());
            self.agents.extend(read.items);
            self.warnings.extend(read.warnings);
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
