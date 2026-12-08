//! A tool's integration, declared once without naming a harness.

use std::{fmt, path::PathBuf, str::FromStr, time::Duration};

use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    harness::{Context, EntryMatch, Part, Scope},
    hook::{Event, HooksFile, file::DEFAULT_TIMEOUT},
    integration::{Agent, Command, Hook, McpServer, Skill, Source, source},
};

/// The command run by dispatch hooks when the integration gives none.
pub const ADAPTER: &str = "agent-harness-adapter";

/// One kind of content in an integration. Each harness renders an item as
/// one part at most, whose name is the item's name, such as `hooks`.
// sokf-implements: KIT-17_AC-2
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Item {
    /// The instructions block.
    Instructions,
    /// Skills.
    Skills,
    /// Hooks.
    Hooks,
    /// MCP servers.
    Mcp,
    /// Allowed commands and MCP tools, and denied commands.
    Permissions,
    /// Subagents.
    Agents,
    /// Slash commands.
    Commands,
}

impl Item {
    /// Every item, in profile order.
    pub const ALL: [Item; 7] = [
        Item::Instructions,
        Item::Skills,
        Item::Hooks,
        Item::Mcp,
        Item::Permissions,
        Item::Agents,
        Item::Commands,
    ];

    /// The item's name, such as `hooks`, which is also its part's name.
    pub fn as_str(self) -> &'static str {
        match self {
            Item::Instructions => "instructions",
            Item::Skills => "skills",
            Item::Hooks => "hooks",
            Item::Mcp => "mcp",
            Item::Permissions => "permissions",
            Item::Agents => "agents",
            Item::Commands => "commands",
        }
    }
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Item {
    type Err = ();

    fn from_str(s: &str) -> std::result::Result<Self, ()> {
        Item::ALL.into_iter().find(|i| i.as_str() == s).ok_or(())
    }
}

/// The place of a tool's block in a file that contains the blocks of several
/// tools.
// sokf-implements: KIT-26_AC-1
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum BlockOrder {
    /// The block stays where the library first wrote it: appended to the
    /// file, or before a block that asks to come last.
    #[default]
    Installed,
    /// The block comes after the block of every other tool that doesn't
    /// also ask to come last. Its opening marker is
    /// `<!-- <tool>:harness last -->`.
    Last,
}

impl BlockOrder {
    /// The order's name, as a manifest gives it: `installed` or `last`.
    pub fn as_str(self) -> &'static str {
        match self {
            BlockOrder::Installed => "installed",
            BlockOrder::Last => "last",
        }
    }
}

/// What a tool installs into every harness, built with the methods below.
/// Each harness reads it through the accessors and renders it into the
/// harness's own files.
// sokf-implements: KIT-17_AC-1
#[derive(Debug, Clone, Default)]
pub struct Integration {
    instructions: Option<String>,
    skills: Vec<Skill>,
    hooks: Vec<Hook>,
    hook_match: Option<EntryMatch>,
    mcp_servers: Vec<McpServer>,
    allowed: Vec<String>,
    mcp_tools: Vec<(String, String)>,
    denied: Vec<String>,
    agents: Vec<Agent>,
    commands: Vec<Command>,
    parts: Vec<(String, Part)>,
    sources: Vec<Source>,
    missing: Vec<Source>,
    warnings: Vec<String>,
    adapter: Option<String>,
    order: BlockOrder,
    /// The hooks file, and for each event dispatched from it, the sum of the
    /// timeouts of the event's entries, in seconds.
    dispatch: Option<(PathBuf, Vec<(Event, u64)>)>,
}

impl Integration {
    /// An empty integration.
    pub fn new() -> Self {
        Self::default()
    }

    /// The integration with an instructions block, placed by the library
    /// between the tool's markers in the file read by each harness.
    #[must_use]
    pub fn instructions(mut self, block: impl Into<String>) -> Self {
        self.instructions = Some(block.into());
        self
    }

    /// The integration with a skill.
    #[must_use]
    pub fn skill(mut self, skill: Skill) -> Self {
        self.skills.push(skill);
        self
    }

    /// The integration with a hook.
    #[must_use]
    pub fn hook(mut self, hook: Hook) -> Self {
        self.hooks.push(hook);
        self
    }

    /// The integration with `owned` as the match of the tool's hook
    /// entries: an entry is the tool's when `owned` matches its command. The
    /// match applies to each hook that has none set ([`Hook::owned`]).
    #[must_use]
    pub fn hook_match(mut self, owned: EntryMatch) -> Self {
        self.hook_match = Some(owned);
        self
    }

    /// The integration with an MCP server.
    #[must_use]
    pub fn mcp_server(mut self, server: McpServer) -> Self {
        self.mcp_servers.push(server);
        self
    }

    /// The integration that lets the agent run, without asking, each
    /// command that starts with `prefix`, such as the tool's program.
    #[must_use]
    pub fn allow_command(mut self, prefix: impl Into<String>) -> Self {
        self.allowed.push(prefix.into());
        self
    }

    /// The integration that lets the agent call the tool `tool` of the MCP
    /// server `server` without asking.
    #[must_use]
    pub fn allow_mcp_tool(mut self, server: impl Into<String>, tool: impl Into<String>) -> Self {
        self.mcp_tools.push((server.into(), tool.into()));
        self
    }

    /// The integration that denies the agent each command that starts with
    /// `prefix`, such as a command of the tool that only the user should
    /// run. Only a harness whose [`Harness::takes_denied_commands`] is true
    /// writes the rule, and an install notes that every other harness leaves
    /// it out.
    ///
    /// [`Harness::takes_denied_commands`]: crate::harness::Harness::takes_denied_commands
    #[must_use]
    pub fn deny_command(mut self, prefix: impl Into<String>) -> Self {
        self.denied.push(prefix.into());
        self
    }

    /// The integration with a subagent.
    #[must_use]
    pub fn agent(mut self, agent: Agent) -> Self {
        self.agents.push(agent);
        self
    }

    /// The integration with a slash command.
    #[must_use]
    pub fn command(mut self, command: Command) -> Self {
        self.commands.push(command);
        self
    }

    /// The integration with a raw part for the harness `harness` only,
    /// which comes after the parts of the harness's items.
    #[must_use]
    pub fn part(mut self, harness: impl Into<String>, part: Part) -> Self {
        self.parts.push((harness.into(), part));
        self
    }

    /// The integration with its blocks in the order `order` among the
    /// blocks of other tools in a file (`KIT-26`). [`BlockOrder::Last`] puts
    /// them after the blocks of every other tool. The order changes where a
    /// block is, never what it contains.
    // sokf-implements: KIT-26_AC-1
    #[must_use]
    pub fn block_order(mut self, order: BlockOrder) -> Self {
        self.order = order;
        self
    }

    /// The order of the integration's blocks among the blocks of other
    /// tools.
    pub fn block_order_value(&self) -> BlockOrder {
        self.order
    }

    /// The integration with the instructions read from the file `file`,
    /// their source, without the whole block of any tool. Each tool installs
    /// its block into a harness itself, so the file of a harness that gets a
    /// copy of the instructions would otherwise contain the block twice. A
    /// missing file gives no instructions (`KIT-17_AC-8`).
    ///
    /// # Errors
    ///
    /// When the file exists but can't be read, or isn't UTF-8 text.
    // sokf-implements: KIT-17_AC-7
    // sokf-implements: KIT-17_AC-8
    pub fn instructions_from(mut self, file: impl Into<PathBuf>) -> Result<Self> {
        let src = self.source_of(Item::Instructions, file.into());
        if let Some(src) = src {
            // The source is the user's file, which can contain other tools'
            // blocks. A harness that can't read the source in place gets a
            // copy of this text.
            let text = super::skill::read(&src)?;
            self.instructions = Some(crate::harness::Markers::without_blocks(&text));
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
            self.skills.extend(source::skills(&src)?);
        }
        Ok(self)
    }

    /// The integration with the hooks of the hooks file `file`, their source
    /// (`KIT-24`). At install, the library adds one dispatch hook to each
    /// harness for each event of the file with an entry run by dispatch.
    /// The integration records a warning about the file's hooks of an event
    /// or of a type that the library doesn't run.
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
                "{display}: `{name}` hooks do not run: agent-harness-adapter runs {}",
                crate::hook::Event::ALL
                    .map(crate::hook::wire::event_name)
                    .join(", ")
            ));
        }
        if hooks.other_types() > 0 {
            self.warnings.push(format!(
                "{display}: hooks of another type than `command` do not run"
            ));
        }
        let events = hooks
            .events()
            .into_iter()
            .map(|e| {
                let total = hooks
                    .groups(e)
                    .iter()
                    .flat_map(|g| &g.hooks)
                    .filter(|x| x.dispatched())
                    .map(|x| x.timeout.unwrap_or(DEFAULT_TIMEOUT))
                    .sum();
                (e, total)
            })
            .collect();
        self.dispatch = Some((src, events));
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
            self.mcp_servers.extend(source::mcp_servers(&src)?);
        }
        Ok(self)
    }

    /// The integration with the agents of the directory `dir`, their source:
    /// each file `<name>.md` in `dir`, kept as written.
    ///
    /// # Errors
    ///
    /// When `dir` or an agent file can't be read, or when an agent file
    /// isn't UTF-8 text or has no frontmatter.
    pub fn agents_from(mut self, dir: impl Into<PathBuf>) -> Result<Self> {
        if let Some(src) = self.source_of(Item::Agents, dir.into()) {
            self.agents.extend(source::agents(&src)?);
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

    /// The integration with `command`, such as an absolute path, as the
    /// program run by dispatch hooks. The default is
    /// `agent-harness-adapter`.
    #[must_use]
    pub fn adapter(mut self, command: impl Into<String>) -> Self {
        self.adapter = Some(command.into());
        self
    }

    /// The source from which the integration read `item`, if it read the
    /// item from a source.
    pub fn source(&self, item: Item) -> Option<&Source> {
        self.sources.iter().find(|s| s.item == item)
    }

    /// The sources that didn't exist (`KIT-17_AC-8`).
    pub fn missing(&self) -> &[Source] {
        &self.missing
    }

    /// The warnings about what the sources contain, such as hooks that the
    /// library doesn't run (`KIT-24_AC-7`).
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    // sokf:begin resolve
    /// The integration for `cx`, with a dispatch hook,
    /// `<adapter> hook --hooks <path> {harness} {event}`, for each event of
    /// its hooks file. The path is relative to the root, as `~/…` at the
    /// user scope, or absolute when the file isn't under the root. A path
    /// with whitespace or a character with a special meaning in a shell is
    /// in double quotes.
    // sokf-implements: KIT-24_AC-2
    // sokf-implements: HAR-14_AC-6
    pub(crate) fn resolve(&self, cx: &Context) -> Integration {
        let mut out = self.clone();
        let Some((file, events)) = &self.dispatch else {
            return out;
        };
        let adapter = self.adapter.as_deref().unwrap_or(ADAPTER);
        let path = match (cx.relative(file), cx.scope) {
            (Some(rel), Scope::User) => format!("~/{rel}"),
            (Some(rel), _) => rel,
            (None, _) => file.display().to_string(),
        };
        let path = if path.contains(|c: char| c.is_whitespace() || "\"'$`\\;&|<>()".contains(c)) {
            format!("\"{}\"", path.replace('"', "\\\""))
        } else {
            path
        };
        let owner = EntryMatch::Prefix(format!("{adapter} hook --hooks "));
        for (event, seconds) in events {
            out.hooks.push(
                Hook::new(
                    *event,
                    format!("{adapter} hook --hooks {path} {{harness}} {{event}}"),
                )
                .timeout(Duration::from_secs(*seconds))
                .owned(owner.clone()),
            );
        }
        out
    }
    // sokf:end resolve

    /// An integration with the instructions alone, rendered by
    /// `keep_instructions` (`KIT-27`). It contains the instructions block, or
    /// an empty block when `empty` is true and the integration has none, the
    /// instructions' source, and, when `raw` is true, the raw parts named
    /// `instructions`. It contains no other item, so that rendering it reads
    /// no other part's file.
    pub(crate) fn instructions_only(&self, empty: bool, raw: bool) -> Integration {
        let item = Item::Instructions;
        Integration {
            instructions: self
                .instructions
                .clone()
                .or_else(|| empty.then(String::new)),
            parts: self
                .parts
                .iter()
                .filter(|(_, p)| raw && p.name() == item.as_str())
                .cloned()
                .collect(),
            sources: self
                .sources
                .iter()
                .filter(|s| s.item == item)
                .cloned()
                .collect(),
            missing: self
                .missing
                .iter()
                .filter(|s| s.item == item)
                .cloned()
                .collect(),
            order: self.order,
            ..Integration::default()
        }
    }

    /// The instructions block.
    pub fn instructions_block(&self) -> Option<&str> {
        self.instructions.as_deref()
    }

    /// The skills.
    pub fn skills(&self) -> &[Skill] {
        &self.skills
    }

    /// The hooks.
    pub fn hooks(&self) -> &[Hook] {
        &self.hooks
    }

    /// The match of `hook`'s entries in a harness's file: the hook's own
    /// match, else the integration's, else the prefixes of the hook's
    /// commands, the hook's and each harness's own. A command's prefix is
    /// its text before its first placeholder, or the whole command when it
    /// has none.
    ///
    /// # Errors
    ///
    /// When neither the hook nor the integration has a match and a command
    /// starts with a placeholder, because an empty prefix would match every
    /// entry.
    // sokf-implements: KIT-11_AC-7
    // sokf-implements: KIT-11_AC-8
    pub fn hook_owner(&self, hook: &Hook) -> Result<EntryMatch> {
        if let Some(m) = hook.owned_by().or(self.hook_match.as_ref()) {
            return Ok(m.clone());
        }
        let prefixes = hook.prefixes();
        if prefixes.iter().any(String::is_empty) {
            return Err(Error::Internal(format!(
                "the hook command `{}` starts with a placeholder: give it an entry match",
                hook.template()
            )));
        }
        Ok(EntryMatch::any_of(
            prefixes.into_iter().map(EntryMatch::Prefix),
        ))
    }

    /// The MCP servers.
    pub fn mcp_servers(&self) -> &[McpServer] {
        &self.mcp_servers
    }

    /// The allowed command prefixes.
    pub fn allowed_commands(&self) -> &[String] {
        &self.allowed
    }

    /// The allowed MCP tools, as pairs of a server and a tool.
    pub fn allowed_mcp_tools(&self) -> &[(String, String)] {
        &self.mcp_tools
    }

    /// The denied command prefixes.
    pub fn denied_commands(&self) -> &[String] {
        &self.denied
    }

    /// The subagents.
    pub fn agents(&self) -> &[Agent] {
        &self.agents
    }

    /// The slash commands.
    pub fn commands(&self) -> &[Command] {
        &self.commands
    }

    /// The items that the integration contains, in profile order.
    pub fn items(&self) -> Vec<Item> {
        Item::ALL
            .into_iter()
            .filter(|i| match i {
                Item::Instructions => self.instructions.is_some(),
                Item::Skills => !self.skills.is_empty(),
                Item::Hooks => !self.hooks.is_empty(),
                Item::Mcp => !self.mcp_servers.is_empty(),
                Item::Permissions => {
                    !self.allowed.is_empty()
                        || !self.mcp_tools.is_empty()
                        || !self.denied.is_empty()
                }
                Item::Agents => !self.agents.is_empty(),
                Item::Commands => !self.commands.is_empty(),
            })
            .collect()
    }

    /// The raw parts for `harness`, in order.
    pub fn parts_for<'a>(&'a self, harness: &'a str) -> impl Iterator<Item = &'a Part> + 'a {
        self.parts
            .iter()
            .filter(move |(h, _)| h == harness)
            .map(|(_, p)| p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook::Event;

    #[test]
    fn items_parse_and_print() {
        for i in Item::ALL {
            assert_eq!(i.as_str().parse::<Item>(), Ok(i));
            assert_eq!(i.to_string(), i.as_str());
        }
        assert!("nope".parse::<Item>().is_err());
    }

    // sokf-tests: KIT-26_AC-1
    #[test]
    fn a_block_order_is_installed_unless_set() {
        assert_eq!(
            Integration::new().block_order_value(),
            BlockOrder::Installed
        );
        let i = Integration::new().block_order(BlockOrder::Last);
        assert_eq!(i.block_order_value(), BlockOrder::Last);
        assert_eq!(BlockOrder::Last.as_str(), "last");
        assert_eq!(BlockOrder::Installed.as_str(), "installed");
        assert_eq!(
            serde_json::to_string(&BlockOrder::Last).unwrap(),
            "\"last\""
        );
    }

    // sokf-tests: KIT-17_AC-1
    #[test]
    fn an_integration_holds_its_items_in_profile_order() {
        let items = Integration::new().items();
        assert!(items.is_empty(), "{items:?}");
        let i = Integration::new()
            .command(Command::new("c", "d", "p"))
            .instructions("b\n")
            .skill(Skill::new("s", "d", "b"))
            .hook(Hook::new(Event::Stop, "t hook {harness} {event}"))
            .mcp_server(McpServer::stdio("t", "t", ["mcp"]))
            .allow_command("t")
            .allow_mcp_tool("t", "run")
            .agent(Agent::new("a", "d", "p"))
            .part("claude", Part::region("notes", "NOTES.md", "n"));
        assert_eq!(i.items(), Item::ALL);
        assert_eq!(i.instructions_block(), Some("b\n"));
        assert_eq!(
            (
                i.skills().len(),
                i.hooks().len(),
                i.mcp_servers().len(),
                i.allowed_commands(),
                i.agents().len(),
                i.commands().len()
            ),
            (1, 1, 1, &["t".to_string()][..], 1, 1)
        );
        assert_eq!(i.parts_for("claude").count(), 1);
        assert_eq!(i.parts_for("codex").count(), 0);
        // Denied commands alone make a permissions item.
        let denied = Integration::new().deny_command("t trust");
        assert_eq!(denied.items(), [Item::Permissions]);
        assert_eq!(denied.denied_commands(), ["t trust".to_string()]);
        assert_eq!(denied.allowed_commands(), [] as [String; 0]);
    }

    // sokf-tests: KIT-11_AC-7
    // sokf-tests: KIT-11_AC-8
    #[test]
    fn a_hook_is_owned_by_its_match_the_integrations_or_its_prefix() {
        let plain = Hook::new(Event::Stop, "t hook {harness} {event}");
        let first = Hook::new(Event::Stop, "{harness} t");
        let own = first.clone().owned(EntryMatch::Contains(" t".into()));
        let i = Integration::new();
        assert_eq!(
            i.hook_owner(&plain).unwrap(),
            EntryMatch::Prefix("t hook ".into())
        );
        let e = i.hook_owner(&first).unwrap_err();
        assert!(matches!(e, Error::Internal(_)), "{e}");
        assert_eq!(
            i.hook_owner(&own).unwrap(),
            EntryMatch::Contains(" t".into())
        );
        // A harness's own command adds its prefix.
        let over = plain
            .clone()
            .command_for("claude", "$CLAUDE_PROJECT_DIR/t hook {harness} {event}");
        assert_eq!(
            over.command("claude"),
            "$CLAUDE_PROJECT_DIR/t hook claude stop"
        );
        assert_eq!(over.command("codex"), "t hook codex stop");
        assert_eq!(
            i.hook_owner(&over).unwrap(),
            EntryMatch::Any(vec![
                EntryMatch::Prefix("t hook ".into()),
                EntryMatch::Prefix("$CLAUDE_PROJECT_DIR/t hook ".into())
            ])
        );
        let bad = plain.clone().command_for("pi", "{harness} x");
        assert!(i.hook_owner(&bad).is_err());
        let i = i.hook_match(EntryMatch::Contains("t".into()));
        assert_eq!(
            i.hook_owner(&first).unwrap(),
            EntryMatch::Contains("t".into())
        );
        assert_eq!(
            i.hook_owner(&own).unwrap(),
            EntryMatch::Contains(" t".into())
        );
    }
}
