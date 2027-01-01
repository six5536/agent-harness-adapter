//! The adapter for OpenCode 2, whose package is `@opencode/cli`.
//!
//! The adapter follows the pages `instructions`, `skills`, `agents`,
//! `commands`, `plugins`, `build/plugins/server`, and
//! `build/plugins/migrate-v1` of <https://opencode.ai/docs>, and these source
//! files of <https://github.com/anomalyco/opencode>, for version 2.6.7
//! (checked 2026-12-22):
//!
//! - `session.ts`, `tool.ts`, `plugin.ts`, and `adapter.ts` in
//!   `packages/plugin/src/promise/`
//! - `plugin/module.ts`, `plugin/supervisor.ts`, `session/prompt.ts`,
//!   `session/synthetic.ts`, `session/compaction.ts`, `session/runner/llm.ts`,
//!   `tool.ts`, and `tool/plugin/` in `packages/core/src/`
//! - `packages/schema/src/session.ts`, and `session/projector.ts` in
//!   `packages/core/src/`, for how a session started (checked 2026-12-23)
//! - `config/discovery.ts` in `packages/core/src/`, for the folders in which
//!   OpenCode looks for plugins (checked 2026-12-23)
//! - `packages/util/src/global.ts`

use crate::{
    Result,
    common::{
        command_rules::bash_rules,
        extension,
        first_file::{self, FirstFile},
        plugin,
    },
    harness::{
        ArrayRules, Context, FolderVariable, Harness, Lists, Part, PartResult, Reads, Remarks,
        Scope,
    },
    hook::{Answer, Event, HookInput, Output, ToolCall, ToolKind, claude_names},
    integration::{Integration, Item},
};

/// OpenCode (`opencode`).
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenCode;

const ID: &str = "opencode";

/// The template of the plugin for OpenCode 2, which has no command hooks, and
/// refuses a plugin written for version 1. There is no second template for
/// version 1, because two people with different versions would overwrite each
/// other's file. No test checks the template's types, so after a change, check
/// them by hand against `@opencode/plugin`.
///
/// These are the reasons for choices that the template doesn't explain:
///
/// - It decides a stop in `experimental.idle`, not at the event
///   `session.idle`, which comes after the run has ended.
/// - It adds context to the prompt's own text. An input from
///   `session.synthetic` could arrive before the prompt or start a turn, and
///   OpenCode doesn't keep what the session hook `context` adds.
/// - A stop hook can run more than once for one prompt, because OpenCode calls
///   `experimental.idle` again when work in the background ends.
/// - It finds its project's folder only once, when OpenCode loads it, because an
///   uninstall during the session deletes its file.
/// - In a worktree, the hooks run twice where anything is uncertain, such as
///   when git fails, because the alternative is that they never run.
/// - A session whose only execution was cut off has the source `startup` when
///   it is opened again, because OpenCode records only completed executions.
const TEMPLATE: &str = include_str!("plugin.ts");

/// OpenCode's paths. Its directory and its configuration file are
/// `.opencode` and `opencode.json` in the project, and `~/.config/opencode`
/// and the `opencode.json` in that directory at the user scope. The
/// instructions file is the first of `AGENTS.md` and `CLAUDE.md` that
/// exists, or of `.config/opencode/AGENTS.md` and `.claude/CLAUDE.md` at the
/// user scope, else the first of the two. OpenCode loads only that file and
/// the files listed in the array `instructions` of its configuration files.
const LAYOUT: plugin::Layout = plugin::Layout {
    harness: ID,
    template: TEMPLATE,
    project_dir: ".opencode",
    user_dir: ".config/opencode",
    config: "opencode.json",
    also_config: &[],
    user_config: &["opencode.json", "opencode.jsonc"],
    merges_files: false,
    rules: Lists {
        object: Some(bash_rules("shell")),
        array: Some(PERMISSIONS),
    },
    policies: Some(POLICIES),
};

/// The list `permissions`, whose rules OpenCode reads after those of
/// `permission`. OpenCode reads the action `bash` of `permission` as `shell`.
const PERMISSIONS: ArrayRules = ArrayRules {
    path: &["permissions"],
    action: ("action", "shell"),
    exact: false,
    pattern: "resource",
    effect: "effect",
};

/// The list `policies`. OpenCode applies it after every permission rule,
/// including the approvals saved by the user, so only a policy always denies a
/// command. The key `experimental.policies` is deprecated. OpenCode compares
/// the action of a policy as plain text, not as a pattern.
const POLICIES: ArrayRules = ArrayRules {
    path: &["policies"],
    action: ("action", "tool.use"),
    exact: true,
    pattern: "resource",
    effect: "effect",
};

/// The kind of one of OpenCode's tools, from its name. An MCP tool, named
/// `<server>_<tool>`, is `Other`, because its name can't be told from the names
/// of OpenCode's own tools.
fn tool_kind(name: &str) -> ToolKind {
    match name {
        "shell" => ToolKind::Shell,
        "read" | "glob" | "grep" => ToolKind::Read,
        "edit" | "write" | "patch" => ToolKind::Write,
        _ => ToolKind::Other,
    }
}

/// Claude Code's name for one of OpenCode's tools, or `None` for a tool with no
/// Claude Code name.
fn claude_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "shell" => "Bash",
        "read" => "Read",
        "grep" => "Grep",
        "glob" => "Glob",
        "edit" | "patch" => "Edit",
        "write" => "Write",
        _ => return None,
    })
}

impl Harness for OpenCode {
    fn id(&self) -> &str {
        ID
    }

    /// Every event but the session end and a sub-agent's start and stop.
    fn hook_events(&self) -> &[Event] {
        &plugin::EVENTS
    }

    fn program(&self) -> Option<&str> {
        Some("opencode")
    }

    fn claude_tool(&self, call: &ToolCall) -> ToolCall {
        claude_names::named(call, claude_name(&call.name))
    }

    fn scopes(&self) -> &[Scope] {
        &[Scope::Project, Scope::User]
    }

    fn takes_denied_commands(&self) -> bool {
        true
    }

    fn default_user_folder(&self) -> Option<&str> {
        Some(".config/opencode")
    }

    /// `OPENCODE_CONFIG_DIR` replaces OpenCode's global folder, so OpenCode
    /// loads only the folder given by the variable.
    fn folder_variables(&self) -> &[FolderVariable] {
        const {
            &[
                FolderVariable::new("OPENCODE_CONFIG_DIR", ".config/opencode"),
                FolderVariable::new("XDG_CONFIG_HOME", ".config/opencode").inside("opencode"),
            ]
        }
    }

    fn used(&self, cx: &Context) -> bool {
        crate::common::used::used(cx, &["opencode.json", ".opencode"], &[".config/opencode"])
    }

    fn render(&self, integration: &Integration, cx: &Context) -> Result<Vec<Part>> {
        Ok(LAYOUT.render(integration, cx))
    }

    fn earlier_locations(&self, item: Item, scope: Scope) -> Vec<String> {
        match item {
            Item::Instructions => LAYOUT.instructions_files(scope).into(),
            _ => Vec::new(),
        }
    }

    fn reads(&self, item: Item, cx: &Context) -> Result<Reads> {
        Ok(LAYOUT.reads(item, cx))
    }

    fn lost_blocks(
        &self,
        cx: &Context,
        before: &dyn Fn(&str) -> Option<String>,
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<String> {
        let agent = FirstFile {
            harness: ID,
            agent: "OpenCode",
            files: &LAYOUT.instructions_files(cx.scope),
        };
        first_file::lost(cx, &agent, before, after)
    }

    fn parse_hook(&self, event: Event, text: &str) -> serde_json::Result<HookInput> {
        extension::parse(ID, event, text, tool_kind)
    }

    fn answer(&self, event: Event, answer: &Answer) -> Result<Output> {
        extension::answer(ID, event, answer)
    }

    fn notes(&self, _cx: &Context, parts: &[PartResult]) -> Vec<String> {
        let mut notes = Vec::new();
        if parts.iter().any(PartResult::changed) {
            notes.push("restart OpenCode to load the changes".into());
        }
        // The library reads files and starts no agent, so it can't tell which
        // version is installed.
        if parts.iter().any(|p| p.part == "hooks" && p.wrote()) {
            notes.push("the hooks need OpenCode 2".into());
        }
        notes
    }

    fn remarks(
        &self,
        cx: &Context,
        integration: &Integration,
        parts: &[PartResult],
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Remarks {
        LAYOUT.remarks(cx, integration, parts, after)
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
