//! The adapter for Claude Code.
//!
//! The adapter follows <https://code.claude.com/docs/en/hooks>,
//! <https://code.claude.com/docs/en/settings>,
//! <https://code.claude.com/docs/en/memory>, <https://code.claude.com/docs/en/skills>,
//! <https://code.claude.com/docs/en/sub-agents>, <https://code.claude.com/docs/en/slash-commands>,
//! and <https://code.claude.com/docs/en/mcp>.

use std::path::Path;

use crate::{
    Result,
    common::{
        parts::{self, GroupHooks},
        protocol,
    },
    fs::{read_text, real},
    harness::{Companion, Context, FolderVariable, Harness, Markers, Part, Reads, Scope},
    hook::{Answer, Event, HookInput, Output, ToolCall, ToolKind},
    integration::{Background, Command, Integration, Item, McpServer},
};

/// Claude Code (`claude`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Claude;

const ID: &str = "claude";

/// The instructions file under `root`. It is `AGENTS.md` if `CLAUDE.md` has
/// a line `@AGENTS.md`, or if `CLAUDE.md` is absent and `AGENTS.md` exists.
/// Otherwise it is `CLAUDE.md`. An install creates the chosen file if it is
/// absent. If the chosen file is `AGENTS.md` and `CLAUDE.md` is absent, the
/// install also creates `CLAUDE.md` with the line `@AGENTS.md`
/// (`HAR-1_AC-9`), because Claude Code loads `AGENTS.md` only through that
/// import. A caller that writes the chosen file outside an install must also
/// make sure that `CLAUDE.md` has that import. Returns an error if
/// `CLAUDE.md` can't be read as text.
///
/// An install also keeps the tool's region in a `CLAUDE.md` that imports
/// `AGENTS.md` and already contains the region. This function is given no
/// tool, so it can't find the region.
// sokf-implements: HAR-1_AC-2
pub fn instructions_file(root: &Path) -> Result<&'static str> {
    chosen_file(root, root.join("AGENTS.md").is_file(), None)
}

/// The instructions file chosen by the rule of `HAR-1_AC-2`. `agents` says
/// whether `AGENTS.md` is a file under `root` or a file written by another
/// harness of the run. `tool` is the tool of a run, if any. A `CLAUDE.md`
/// that imports `AGENTS.md` and contains that tool's region stays the
/// instructions file.
fn chosen_file(root: &Path, agents: bool, tool: Option<&str>) -> Result<&'static str> {
    let Some(text) = claude_md(root)? else {
        return Ok(if agents { "AGENTS.md" } else { "CLAUDE.md" });
    };
    let holds = tool.is_some_and(|t| Markers::new(t).find(&text).is_some());
    Ok(if imports_agents(&text) && !holds {
        "AGENTS.md"
    } else {
        "CLAUDE.md"
    })
}

/// The text of `CLAUDE.md` under `root`, or `None` if it isn't a file.
fn claude_md(root: &Path) -> Result<Option<String>> {
    let claude = root.join("CLAUDE.md");
    if !claude.is_file() {
        return Ok(None);
    }
    read_text(&claude)
}

/// Whether `text` has a line `@AGENTS.md`.
fn imports_agents(text: &str) -> bool {
    text.lines().any(|l| l.trim() == "@AGENTS.md")
}

/// Where Claude Code loads the instructions at `cx`: the chosen file, and
/// `AGENTS.md` too when the chosen file is a `CLAUDE.md` that imports it.
// sokf-implements: HAR-1_AC-2
fn instructions_reads(cx: &Context) -> Result<Reads> {
    let own = location(Item::Instructions, cx)?;
    let imported = cx.scope == Scope::Project
        && own.as_deref() == Some("CLAUDE.md")
        && claude_md(&cx.root)?.is_some_and(|t| imports_agents(&t));
    let also = imported.then(|| "AGENTS.md".to_string());
    Ok(Reads::always(own.into_iter().chain(also)))
}

/// The reference to the instructions' source (`HAR-14_AC-1`): the file read
/// by Claude Code, and its import line. At the project scope, they are
/// `CLAUDE.md` and `@<path>`. At the user scope, they are
/// `.claude/CLAUDE.md` and `@~/<path>`. `None` if the instructions have no
/// source, or if the source is that file or is outside the root.
// sokf-implements: HAR-14_AC-1
fn reference(integration: &Integration, cx: &Context) -> Option<(&'static str, String)> {
    let rel = cx.relative(&integration.source(Item::Instructions)?.path)?;
    match cx.scope {
        Scope::Project if rel != "CLAUDE.md" => Some(("CLAUDE.md", format!("@{rel}"))),
        Scope::User if rel != cx.location(".claude/CLAUDE.md") => {
            Some((".claude/CLAUDE.md", format!("@~/{rel}")))
        }
        _ => None,
    }
}

/// Claude Code's name for `event`.
#[expect(
    clippy::unnecessary_wraps,
    reason = "`GroupHooks::event` takes this shape, as some harnesses lack an event"
)]
// sokf-implements: HAR-1_AC-3
fn event_name(event: Event) -> Option<&'static str> {
    Some(match event {
        Event::SessionStart => "SessionStart",
        Event::SessionEnd => "SessionEnd",
        Event::PromptSubmit => "UserPromptSubmit",
        Event::PreTool => "PreToolUse",
        Event::PostTool => "PostToolUse",
        Event::Stop => "Stop",
        Event::PreCompact => "PreCompact",
        Event::SubagentStart => "SubagentStart",
        Event::SubagentStop => "SubagentStop",
    })
}

/// Claude Code's matcher for a tool kind.
pub(crate) fn matcher(kind: ToolKind) -> Option<&'static str> {
    match kind {
        ToolKind::Shell => Some("Bash"),
        ToolKind::Read => Some("Read|Grep|Glob|LS"),
        ToolKind::Write => Some("Edit|Write|MultiEdit|NotebookEdit"),
        ToolKind::Mcp => Some("mcp__.*"),
        _ => None,
    }
}

/// Claude Code's matcher for the tool that it names `name`: the name, when
/// it isn't empty and has only ASCII letters, which Claude Code matches as
/// the exact name of a tool, and else none, because Claude Code might read
/// any other matcher as a regular expression.
// sokf-implements: HAR-1_AC-3
pub(crate) fn named_matcher(name: &str) -> Option<&str> {
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphabetic())).then_some(name)
}

/// The kind of a Claude Code tool.
pub(crate) fn tool_kind(name: &str) -> ToolKind {
    match name {
        "Bash" => ToolKind::Shell,
        "Read" | "Grep" | "Glob" | "LS" => ToolKind::Read,
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => ToolKind::Write,
        n if n.starts_with("mcp__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

const LAYOUT: GroupHooks = GroupHooks {
    path: |e| vec!["hooks".into(), e.into()],
    event: event_name,
    matcher,
    named: named_matcher,
    timeout: parts::seconds,
    harness: ID,
};

/// The settings file of `scope`.
fn settings(scope: Scope) -> &'static str {
    match scope {
        Scope::Local => ".claude/settings.local.json",
        _ => ".claude/settings.json",
    }
}

/// Where the item goes at `cx`. `None` if Claude Code has no location for
/// the item at that scope.
fn location(item: Item, cx: &Context) -> Result<Option<String>> {
    let local = cx.scope == Scope::Local;
    Ok(match item {
        Item::Instructions => match cx.scope {
            Scope::Project => Some(
                chosen_file(
                    &cx.root,
                    cx.is_file_or_rendered("AGENTS.md"),
                    Some(&cx.tool),
                )?
                .to_string(),
            ),
            Scope::User => Some(".claude/CLAUDE.md".into()),
            _ => None,
        },
        Item::Skills if !local => Some(".claude/skills".into()),
        Item::Agents if !local => Some(".claude/agents".into()),
        Item::Commands if !local => Some(".claude/commands".into()),
        // Claude Code keeps the user's MCP servers in `~/.claude.json`, its
        // state file, so the adapter writes none at the user scope.
        Item::Mcp if cx.scope == Scope::Project => Some(".mcp.json".into()),
        Item::Hooks | Item::Permissions => Some(settings(cx.scope).into()),
        _ => None,
    })
}

impl Harness for Claude {
    fn id(&self) -> &str {
        ID
    }

    // sokf-implements: HAR-15_AC-1
    fn program(&self) -> Option<&str> {
        Some("claude")
    }

    /// A Claude Code tool call already uses Claude Code's names, so this
    /// returns a copy of it unchanged.
    fn claude_tool(&self, call: &ToolCall) -> ToolCall {
        call.clone()
    }

    /// Every event, a sub-agent's start and stop included.
    fn hook_events(&self) -> &[Event] {
        &Event::ALL
    }

    /// Both kinds, at every event.
    // sokf-implements: HAR-1_AC-11
    fn background_hooks(&self, _event: Event) -> &[Background] {
        &[Background::Run, Background::Wake]
    }

    /// At the project scope, `CLAUDE.md` with the line `@AGENTS.md`, if a
    /// part of `parts` writes the instructions to `AGENTS.md` and `CLAUDE.md`
    /// is absent, because Claude Code loads `CLAUDE.md`, but loads
    /// `AGENTS.md` only through that import.
    // sokf-implements: HAR-1_AC-9
    fn companions(&self, cx: &Context, parts: &[Part]) -> Vec<Companion> {
        let to_agents = parts
            .iter()
            .any(|p| p.name() == Item::Instructions.as_str() && p.location() == "AGENTS.md");
        if cx.scope != Scope::Project || !to_agents || cx.path("CLAUDE.md").exists() {
            return Vec::new();
        }
        vec![Companion::new(
            "CLAUDE.md",
            "@AGENTS.md\n",
            "created CLAUDE.md with the line @AGENTS.md, so that Claude Code loads AGENTS.md",
        )]
    }

    /// At the project scope, `CLAUDE.md`, with the text left in it by the
    /// run and then the line `@AGENTS.md`, when `CLAUDE.md` imported
    /// `AGENTS.md` before the run but won't after it, and `AGENTS.md`
    /// still contains another tool's block. Without the line, Claude Code
    /// would no longer load `AGENTS.md`. Nothing when one of the two files is a
    /// link to the other, because Claude Code then loads `AGENTS.md` itself.
    // sokf-implements: HAR-1_AC-10
    fn kept_companions(
        &self,
        cx: &Context,
        before: &dyn Fn(&str) -> Option<String>,
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<Companion> {
        let imports = |t: &Option<String>| t.as_deref().is_some_and(imports_agents);
        let claude = after("CLAUDE.md");
        let still_needed = after("AGENTS.md").is_some_and(|t| {
            Markers::tools_with_blocks(&t)
                .iter()
                .any(|tool| *tool != cx.tool)
        });
        let is_one_file = real(&cx.path("CLAUDE.md")) == real(&cx.path("AGENTS.md"));
        if cx.scope != Scope::Project
            || is_one_file
            || !imports(&before("CLAUDE.md"))
            || imports(&claude)
            || !still_needed
        {
            return Vec::new();
        }
        let text = match claude.as_deref() {
            Some(t) if !t.trim().is_empty() => {
                let eol = if t.contains("\r\n") { "\r\n" } else { "\n" };
                format!("{}{eol}{eol}@AGENTS.md{eol}", t.trim_end())
            }
            _ => "@AGENTS.md\n".to_string(),
        };
        vec![Companion::new(
            "CLAUDE.md",
            text,
            "kept the line @AGENTS.md in CLAUDE.md, so that Claude Code still loads AGENTS.md, which holds other tools' blocks",
        )]
    }

    // sokf-implements: HAR-1_AC-1
    fn scopes(&self) -> &[Scope] {
        &[Scope::Project, Scope::User, Scope::Local]
    }

    // sokf-implements: HAR-18_AC-5
    fn default_user_folder(&self) -> Option<&str> {
        Some(".claude")
    }

    // sokf-implements: HAR-18_AC-1
    fn folder_variables(&self) -> &[FolderVariable] {
        const { &[FolderVariable::new("CLAUDE_CONFIG_DIR", ".claude")] }
    }

    // sokf-implements: HAR-16_AC-2
    fn used(&self, cx: &Context) -> bool {
        crate::common::used::used(cx, &["CLAUDE.md", ".claude"], &[".claude"])
    }

    // sokf-implements: HAR-1_AC-6
    // sokf-implements: HAR-1_AC-7
    // sokf-implements: HAR-1_AC-8
    fn render(&self, integration: &Integration, cx: &Context) -> Result<Vec<Part>> {
        let mut out = Vec::new();
        for item in integration.items() {
            let Some(at) = location(item, cx)? else {
                continue;
            };
            out.push(match item {
                Item::Instructions => match reference(integration, cx) {
                    Some((file, line)) => {
                        parts::instructions(file, &format!("{line}\n")).reference()
                    }
                    // Without a reference, the part contains a copy of the
                    // instructions.
                    // sokf-implements: HAR-14_AC-3
                    None => parts::instructions(
                        &at,
                        integration.instructions_block().unwrap_or_default(),
                    ),
                },
                Item::Skills => parts::skills(&at, integration),
                Item::Hooks => {
                    Part::merge(item.as_str(), at, parts::group_hooks(&LAYOUT, integration)?)
                }
                Item::Mcp => parts::mcp(&at, "mcpServers", integration, McpServer::to_json),
                Item::Permissions => parts::permission_rules(
                    &at,
                    integration
                        .allowed_commands()
                        .iter()
                        .map(|p| format!("Bash({p} *)"))
                        .chain(
                            integration
                                .allowed_mcp_tools()
                                .iter()
                                .map(|(s, t)| format!("mcp__{s}__{t}")),
                        ),
                    integration
                        .denied_commands()
                        .iter()
                        .map(|p| format!("Bash({p} *)")),
                ),
                Item::Agents => parts::agents(&at, ".md", integration, |a| a.to_markdown(&[])),
                Item::Commands => parts::commands(&at, ".md", integration, Command::to_markdown),
            });
        }
        Ok(out)
    }

    fn reads(&self, item: Item, cx: &Context) -> Result<Reads> {
        match item {
            Item::Instructions => instructions_reads(cx),
            _ => Ok(Reads::always(location(item, cx)?)),
        }
    }

    fn tool_matcher(&self, name: &str) -> Option<String> {
        named_matcher(name).map(str::to_string)
    }

    fn takes_denied_commands(&self) -> bool {
        true
    }

    // sokf-implements: HAR-1_AC-4
    // sokf-implements: HAR-9_AC-2
    fn parse_hook(&self, event: Event, text: &str) -> serde_json::Result<HookInput> {
        // The Cursor CLI runs Claude Code's hooks, but sends them Cursor's
        // input.
        if protocol::raw_object(text)?.get("cursor_version").is_some() {
            return crate::cursor::Cursor.parse_hook(event, text);
        }
        protocol::parse(ID, event, text, tool_kind, "last_assistant_message")
    }

    // sokf-implements: HAR-1_AC-5
    fn answer(&self, event: Event, answer: &Answer) -> Result<Output> {
        protocol::answer(ID, event, event_name(event), answer)
    }
}

#[cfg(test)]
mod tests;
