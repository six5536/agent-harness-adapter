//! The adapter for Qwen Code, whose package is `@qwen-code/qwen-code`.
//!
//! The adapter follows the pages `features/hooks.md`, `memory.md`,
//! `skills.md`, `sub-agents.md`, `commands.md`, `mcp.md`,
//! `configuration/settings.md`, and `configuration/trusted-folders.md` under
//! `docs/users/` of <https://github.com/QwenLM/qwen-code>, and that
//! repository's source files `hooks/types.ts`, `hooks/hook-matcher.ts`,
//! `hooks/hook-timeout.ts`, `core/client.ts`, `tools/tool-names.ts`,
//! `memory/memoryDiscovery.ts`, and `permissions/rule-parser.ts`, for
//! version 0.25.0 (checked 2026-10-07).

use std::time::Duration;

use serde_json::Value;

use crate::{
    Result,
    common::{
        parts::{self, GroupHooks},
        protocol, settings,
    },
    harness::{
        Companion, Context, FolderVariable, Harness, Part, PartResult, Reads, Remarks, Scope,
    },
    hook::{Answer, Event, HookInput, Output, ToolCall, ToolKind, claude_names},
    integration::{Background, Command, Integration, Item},
};

/// Qwen Code (`qwen`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Qwen;

const ID: &str = "qwen";
/// The settings file, under the project or the home directory.
const SETTINGS: &str = ".qwen/settings.json";

/// Qwen Code's name for `event`, which is Claude Code's name for it.
// sokf-implements: HAR-13_AC-3
fn event_name(event: Event) -> Option<&'static str> {
    Some(match event {
        Event::SessionStart => "SessionStart",
        Event::SessionEnd => "SessionEnd",
        Event::PromptSubmit => "UserPromptSubmit",
        Event::PreTool => "PreToolUse",
        Event::PostTool => "PostToolUse",
        Event::Stop => "Stop",
        Event::PreCompact => "PreCompact",
        // Qwen Code's forms of a sub-agent's start and stop are unchecked, so
        // the library leaves them out.
        Event::SubagentStart | Event::SubagentStop => return None,
    })
}

fn matcher(kind: ToolKind) -> Option<&'static str> {
    Some(match kind {
        ToolKind::Shell => "^run_shell_command$",
        ToolKind::Read => "^(read_file|grep_search|glob|list_directory)$",
        ToolKind::Write => "^(write_file|edit|notebook_edit)$",
        ToolKind::Mcp => "^mcp__",
        _ => return None,
    })
}

fn tool_kind(name: &str) -> ToolKind {
    match name {
        "run_shell_command" => ToolKind::Shell,
        "read_file" | "grep_search" | "glob" | "list_directory" => ToolKind::Read,
        "write_file" | "edit" | "notebook_edit" => ToolKind::Write,
        n if n.starts_with("mcp__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

/// A timeout in seconds, rounded up, or, from 1000 seconds on, in
/// milliseconds, because Qwen Code reads a value of 1000 or more as
/// milliseconds.
// sokf-implements: HAR-13_AC-3
fn timeout(t: Duration) -> Value {
    let seconds = t.as_secs() + u64::from(t.subsec_nanos() > 0);
    if seconds < 1000 {
        seconds.into()
    } else {
        seconds.saturating_mul(1000).into()
    }
}

const LAYOUT: GroupHooks = GroupHooks {
    path: |e| vec!["hooks".into(), e.into()],
    event: event_name,
    matcher,
    named: parts::no_named,
    timeout,
    harness: ID,
};

/// The layout of Qwen Code's context files: the settings file that lists
/// them, the directory of the user scope, and the default files, `QWEN.md`
/// and `AGENTS.md`, which apply unless `context.fileName` lists others.
const CONTEXT: settings::ContextLayout = settings::ContextLayout {
    harness: ID,
    agent: "Qwen Code",
    settings: SETTINGS,
    user_dir: ".qwen/",
    default: &["QWEN.md", "AGENTS.md"],
};

/// The Markdown text of a command's file, in which `$ARGUMENTS` becomes
/// `{{args}}`.
fn command_md(c: &Command) -> String {
    Command::new(
        c.name(),
        c.description(),
        c.prompt().replace("$ARGUMENTS", "{{args}}"),
    )
    .to_markdown()
}

fn location(item: Item, cx: &Context) -> Result<String> {
    Ok(match item {
        // sokf-implements: HAR-13_AC-2
        Item::Instructions => settings::context_files(cx, &CONTEXT)?.0,
        Item::Skills => ".agents/skills".into(),
        Item::Hooks | Item::Mcp | Item::Permissions => SETTINGS.into(),
        Item::Agents => ".qwen/agents".into(),
        Item::Commands => ".qwen/commands".into(),
    })
}

/// Claude Code's name for a Qwen Code tool (`HAR-15_AC-2`), or `None` for a
/// tool with no Claude Code name.
// sokf-implements: HAR-15_AC-2
fn claude_name(name: &str) -> Option<&'static str> {
    match name {
        "run_shell_command" => Some("Bash"),
        "read_file" => Some("Read"),
        "grep_search" => Some("Grep"),
        "glob" => Some("Glob"),
        "list_directory" => Some("LS"),
        "edit" => Some("Edit"),
        "write_file" => Some("Write"),
        "notebook_edit" => Some("NotebookEdit"),
        _ => None,
    }
}

impl Harness for Qwen {
    fn id(&self) -> &str {
        ID
    }

    /// Hooks that only run in the background, at every event at which Qwen Code
    /// runs hooks.
    // sokf-implements: HAR-13_AC-9
    fn background_hooks(&self, event: Event) -> &[Background] {
        if self.hook_events().contains(&event) {
            &[Background::Run]
        } else {
            &[]
        }
    }

    // sokf-implements: HAR-15_AC-1
    fn program(&self) -> Option<&str> {
        Some("qwen")
    }

    fn claude_tool(&self, call: &ToolCall) -> ToolCall {
        claude_names::named(call, claude_name(&call.name))
    }

    // sokf-implements: HAR-13_AC-1
    fn scopes(&self) -> &[Scope] {
        &[Scope::Project, Scope::User]
    }

    fn takes_denied_commands(&self) -> bool {
        true
    }

    // sokf-implements: HAR-18_AC-5
    fn default_user_folder(&self) -> Option<&str> {
        Some(".qwen")
    }

    // sokf-implements: HAR-18_AC-1
    fn folder_variables(&self) -> &[FolderVariable] {
        const { &[FolderVariable::new("QWEN_HOME", ".qwen").expands_tilde()] }
    }

    // sokf-implements: HAR-14_AC-10
    fn kept_companions(
        &self,
        cx: &Context,
        before: &dyn Fn(&str) -> Option<String>,
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<Companion> {
        settings::kept_names(cx, &CONTEXT, before, after)
    }

    // sokf-implements: HAR-14_AC-11
    fn lost_blocks(
        &self,
        cx: &Context,
        before: &dyn Fn(&str) -> Option<String>,
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<String> {
        settings::lost_blocks(cx, &CONTEXT, before, after)
    }

    // sokf-implements: HAR-14_AC-12
    fn remarks(
        &self,
        cx: &Context,
        integration: &Integration,
        parts: &[PartResult],
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Remarks {
        settings::hidden_names(cx, &CONTEXT, integration, parts, after)
    }

    // sokf-implements: HAR-16_AC-2
    fn used(&self, cx: &Context) -> bool {
        crate::common::used::used(cx, &["QWEN.md", ".qwen"], &[".qwen"])
    }

    // sokf-implements: HAR-13_AC-5
    // sokf-implements: HAR-13_AC-6
    // sokf-implements: HAR-13_AC-7
    fn render(&self, integration: &Integration, cx: &Context) -> Result<Vec<Part>> {
        let mut out = Vec::new();
        for item in integration.items() {
            let at = location(item, cx)?;
            out.push(match item {
                Item::Instructions => settings::context_reference(integration, cx, &CONTEXT)
                    .unwrap_or_else(|| {
                        parts::instructions(
                            &at,
                            integration.instructions_block().unwrap_or_default(),
                        )
                    }),
                Item::Skills => parts::skills(&at, integration),
                Item::Hooks => {
                    Part::merge(item.as_str(), at, parts::group_hooks(&LAYOUT, integration)?)
                }
                Item::Mcp => parts::mcp(&at, "mcpServers", integration, settings::mcp_entry),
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
                Item::Commands => parts::commands(&at, ".md", integration, command_md),
            });
        }
        Ok(out)
    }

    fn reads(&self, item: Item, cx: &Context) -> Result<Reads> {
        Ok(match item {
            Item::Instructions => Reads::always(settings::context_files(cx, &CONTEXT)?.1),
            Item::Skills => Reads::always([".agents/skills", ".qwen/skills"]),
            _ => Reads::always([location(item, cx)?]),
        })
    }

    // sokf-implements: HAR-13_AC-4
    fn parse_hook(&self, event: Event, text: &str) -> serde_json::Result<HookInput> {
        protocol::parse(ID, event, text, tool_kind, "last_assistant_message")
    }

    // sokf-implements: HAR-13_AC-4
    fn answer(&self, event: Event, answer: &Answer) -> Result<Output> {
        protocol::answer(ID, event, event_name(event), answer)
    }

    // sokf-implements: HAR-13_AC-8
    fn notes(&self, cx: &Context, parts: &[PartResult]) -> Vec<String> {
        let mut out = Vec::new();
        if !parts.iter().any(PartResult::changed) {
            return out;
        }
        if cx.scope == Scope::Project && parts.iter().any(PartResult::wrote) {
            out.push(
                "with folder trust on, Qwen Code reads the project's settings only in a trusted folder"
                    .into(),
            );
        }
        if cx.scope == Scope::Project && parts.iter().any(|p| p.part == "mcp" && p.wrote()) {
            out.push(
                "Qwen Code asks you to approve the project's MCP servers before it starts them"
                    .into(),
            );
        }
        out.push("restart Qwen Code to load the changes".into());
        out
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
