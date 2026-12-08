//! The adapter for OpenCode, whose package is `opencode-ai`.
//!
//! The adapter follows the pages `rules.mdx`, `config.mdx`, `skills.mdx`,
//! `agents.mdx`, `commands.mdx`, `mcp-servers.mdx`, `permissions.mdx`, and
//! `plugins.mdx` under `packages/web/src/content/docs/` of
//! <https://github.com/sst/opencode>, and that repository's source files
//! `session/instruction.ts`, `config/plugin.ts`, `session/prompt.ts`,
//! `session/tools.ts`, and `cli/cmd/run.ts`, for version 1.18.35 (checked
//! 2026-10-07).

use crate::{
    Result,
    common::{extension, plugin},
    harness::{Context, Harness, Part, PartResult, Reads, Scope},
    hook::{Answer, Event, HookInput, Output, ToolCall, claude_names},
    integration::{Integration, Item},
};

/// OpenCode (`opencode`).
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenCode;

const ID: &str = "opencode";

/// OpenCode's paths. Its directory and its configuration file are
/// `.opencode` and `opencode.json` in the project, and `~/.config/opencode`
/// and the `opencode.json` in that directory at the user scope. The
/// instructions file is the first of `AGENTS.md` and `CLAUDE.md` that
/// exists, or of `.config/opencode/AGENTS.md` and `.claude/CLAUDE.md` at the
/// user scope, else the first of the two. OpenCode loads only that file.
// sokf-implements: HAR-10_AC-2
const LAYOUT: plugin::Layout = plugin::Layout {
    harness: ID,
    agent: "OpenCode",
    types: "@opencode-ai/plugin",
    project_dir: ".opencode",
    user_dir: ".config/opencode",
    config: "opencode.json",
    also_config: &[],
};

impl Harness for OpenCode {
    fn id(&self) -> &str {
        ID
    }

    /// Every event but the session end and a sub-agent's start and stop.
    // sokf-implements: HAR-10_AC-3
    fn hook_events(&self) -> &[Event] {
        &plugin::EVENTS
    }

    // sokf-implements: HAR-15_AC-1
    fn program(&self) -> Option<&str> {
        Some("opencode")
    }

    fn claude_tool(&self, call: &ToolCall) -> ToolCall {
        claude_names::named(call, plugin::claude_name(&call.name))
    }

    // sokf-implements: HAR-10_AC-1
    fn scopes(&self) -> &[Scope] {
        &[Scope::Project, Scope::User]
    }

    fn takes_denied_commands(&self) -> bool {
        true
    }

    // sokf-implements: HAR-16_AC-2
    fn used(&self, cx: &Context) -> bool {
        crate::common::used::used(cx, &["opencode.json", ".opencode"], &[".config/opencode"])
    }

    // sokf-implements: HAR-10_AC-3
    // sokf-implements: HAR-10_AC-5
    // sokf-implements: HAR-10_AC-6
    // sokf-implements: HAR-10_AC-7
    fn render(&self, integration: &Integration, cx: &Context) -> Result<Vec<Part>> {
        Ok(LAYOUT.render(integration, cx))
    }

    fn reads(&self, item: Item, cx: &Context) -> Result<Reads> {
        Ok(LAYOUT.reads(item, cx))
    }

    // sokf-implements: HAR-10_AC-4
    fn parse_hook(&self, event: Event, text: &str) -> serde_json::Result<HookInput> {
        extension::parse(ID, event, text, plugin::tool_kind)
    }

    // sokf-implements: HAR-10_AC-4
    // sokf-implements: AHA-2_AC-3
    fn answer(&self, event: Event, answer: &Answer) -> Result<Output> {
        extension::answer(ID, event, answer)
    }

    // sokf-implements: HAR-10_AC-8
    fn notes(&self, _cx: &Context, parts: &[PartResult]) -> Vec<String> {
        if parts.iter().any(PartResult::changed) {
            vec!["restart OpenCode to load the changes".into()]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
