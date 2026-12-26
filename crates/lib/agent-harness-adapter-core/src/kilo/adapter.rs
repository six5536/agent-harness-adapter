//! The adapter for Kilo Code: its CLI, `@kilocode/cli`, and its VS Code
//! extension, which runs the same agent.
//!
//! The adapter follows the pages `automate/extending/plugins.md`,
//! `automate/mcp/using-in-kilo-code.md`, `customize/agent-permissions.md`,
//! and `customize/custom-subagents.md` under `packages/kilo-docs/pages/` of
//! <https://github.com/Kilo-Org/kilocode>, and that repository's source
//! files `config/paths.ts`, `config/plugin.ts`, `kilocode/config/config.ts`,
//! `session/instruction.ts`, `skill/index.ts`, and `cli/cmd/run.ts`, for
//! version 7.8.7 (checked 2026-10-07). For how a session started, the adapter
//! follows that repository's `session/prompt.ts` and `session/session.ts`, and
//! the client in `packages/sdk/js/src/gen/` (checked 2026-12-23). For the
//! objects that every plugin gets for a message and for a stop, the adapter
//! follows `plugin/index.ts` and `session/prompt.ts` in version 7.11.2
//! (checked 2026-12-23).

use crate::{
    Result,
    common::{
        command_rules::{bash_rules, has_permissions_list},
        extension,
        first_file::{self, FirstFile},
        plugin,
    },
    harness::{Context, FolderVariable, Harness, Lists, Part, PartResult, Reads, Remarks, Scope},
    hook::{Answer, Event, HookInput, Output, ToolCall, ToolKind, claude_names},
    integration::{Integration, Item},
    jsonc,
};

/// Kilo Code (`kilo`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Kilo;

const ID: &str = "kilo";

/// The template of the plugin for Kilo Code, which has the plugin interface of
/// OpenCode 1.
// sokf-implements: HAR-12_AC-3
// sokf-implements: HAR-12_AC-9
// sokf-implements: HAR-12_AC-10
// sokf-implements: HAR-12_AC-11
// sokf-implements: HAR-12_AC-12
// sokf-implements: HAR-12_AC-13
// sokf-implements: HAR-12_AC-14
// sokf-implements: HAR-12_AC-15
const TEMPLATE: &str = include_str!("plugin.ts");

/// Kilo Code's paths. Its directory and its configuration file are `.kilo`
/// and `kilo.json` in the project, and `~/.config/kilo` and the `kilo.json`
/// in that directory at the user scope. Kilo Code also reads an
/// `opencode.json` beside each `kilo.json`, but not the `.opencode`
/// directory. The instructions file is the first of `AGENTS.md` and
/// `CLAUDE.md` that exists, or of `.config/kilo/AGENTS.md` and
/// `.claude/CLAUDE.md` at the user scope, else the first of the two. Kilo
/// Code loads only that file and the files listed in the array `instructions`
/// of its configuration files.
// sokf-implements: HAR-12_AC-1
// sokf-implements: HAR-12_AC-2
const LAYOUT: plugin::Layout = plugin::Layout {
    harness: ID,
    template: TEMPLATE,
    project_dir: ".kilo",
    user_dir: ".config/kilo",
    config: "kilo.json",
    also_config: &["opencode.json"],
    user_config: &[
        "config.json",
        "kilo.json",
        "kilo.jsonc",
        "opencode.json",
        "opencode.jsonc",
    ],
    merges_files: true,
    rules: Lists {
        object: Some(bash_rules("bash")),
        array: None,
    },
    policies: None,
};

/// The kind of one of Kilo Code's tools, from its name. An MCP tool, named
/// `<server>_<tool>`, is `Other`, because its name can't be told from the names
/// of Kilo Code's own tools.
fn tool_kind(name: &str) -> ToolKind {
    match name {
        "bash" => ToolKind::Shell,
        "read" | "glob" | "grep" | "list" => ToolKind::Read,
        "edit" | "write" | "apply_patch" => ToolKind::Write,
        _ => ToolKind::Other,
    }
}

/// Claude Code's name for one of Kilo Code's tools, or `None` for a tool with no
/// Claude Code name.
// sokf-implements: HAR-15_AC-2
fn claude_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "bash" => "Bash",
        "read" => "Read",
        "grep" => "Grep",
        "glob" => "Glob",
        "list" => "LS",
        "edit" | "apply_patch" => "Edit",
        "write" => "Write",
        _ => return None,
    })
}

impl Harness for Kilo {
    fn id(&self) -> &str {
        ID
    }

    /// Every event but the session end and a sub-agent's start and stop,
    /// because Kilo Code has no event at the end of a session, and only
    /// Claude Code and Codex run a sub-agent's hooks.
    // sokf-implements: HAR-12_AC-3
    fn hook_events(&self) -> &[Event] {
        &plugin::EVENTS
    }

    // sokf-implements: HAR-15_AC-1
    fn program(&self) -> Option<&str> {
        Some("kilo")
    }

    fn claude_tool(&self, call: &ToolCall) -> ToolCall {
        claude_names::named(call, claude_name(&call.name))
    }

    // sokf-implements: HAR-12_AC-1
    fn scopes(&self) -> &[Scope] {
        &[Scope::Project, Scope::User]
    }

    fn takes_denied_commands(&self) -> bool {
        true
    }

    // sokf-implements: HAR-18_AC-5
    fn default_user_folder(&self) -> Option<&str> {
        Some(".config/kilo")
    }

    /// When `KILO_CONFIG_DIR` is set, Kilo Code still loads its global folder
    /// too.
    // sokf-implements: HAR-18_AC-1
    // sokf-implements: HAR-18_AC-3
    fn folder_variables(&self) -> &[FolderVariable] {
        const {
            &[
                FolderVariable::new("KILO_CONFIG_DIR", ".config/kilo").keeps_default(),
                FolderVariable::new("XDG_CONFIG_HOME", ".config/kilo").inside("kilo"),
            ]
        }
    }

    // sokf-implements: HAR-16_AC-2
    fn used(&self, cx: &Context) -> bool {
        crate::common::used::used(cx, &["kilo.json", ".kilo"], &[".config/kilo"])
    }

    // sokf-implements: HAR-12_AC-3
    // sokf-implements: HAR-12_AC-5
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
        let mut reads = LAYOUT.reads(item, cx);
        if matches!(item, Item::Mcp | Item::Permissions) {
            // A file that can't be read or parsed counts as one that Kilo Code
            // loads, and gives no error here.
            // sokf-implements: HAR-12_AC-5
            reads.always.retain(|at| {
                let text = cx.settings(at).ok().flatten();
                let doc = text.and_then(|t| jsonc::parse(&t).ok());
                at.ends_with(LAYOUT.config) || !doc.is_some_and(|d| has_permissions_list(&d))
            });
        }
        Ok(reads)
    }

    // sokf-implements: HAR-14_AC-17
    fn lost_blocks(
        &self,
        cx: &Context,
        before: &dyn Fn(&str) -> Option<String>,
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<String> {
        let agent = FirstFile {
            harness: ID,
            agent: "Kilo Code",
            files: &LAYOUT.instructions_files(cx.scope),
        };
        first_file::lost(cx, &agent, before, after)
    }

    // sokf-implements: HAR-12_AC-4
    fn parse_hook(&self, event: Event, text: &str) -> serde_json::Result<HookInput> {
        extension::parse(ID, event, text, tool_kind)
    }

    // sokf-implements: HAR-12_AC-4
    // sokf-implements: AHA-2_AC-3
    fn answer(&self, event: Event, answer: &Answer) -> Result<Output> {
        extension::answer(ID, event, answer)
    }

    // sokf-implements: HAR-12_AC-6
    fn notes(&self, _cx: &Context, parts: &[PartResult]) -> Vec<String> {
        if parts.iter().any(PartResult::changed) {
            vec!["restart Kilo Code to load the changes".into()]
        } else {
            Vec::new()
        }
    }

    // sokf-implements: HAR-10_AC-15
    // sokf-implements: HAR-10_AC-16
    // sokf-implements: HAR-12_AC-8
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
mod tests {
    use super::*;
    use crate::{
        harness::{Action, State},
        integration::{Agent, Command, Hook, McpServer, Skill},
    };

    fn full() -> Integration {
        Integration::new()
            .instructions("Use t.\n")
            .skill(Skill::new("t", "Use t.", "# T\n"))
            .hook(Hook::new(Event::Stop, "t hook {harness} {event}"))
            .mcp_server(McpServer::stdio("t", "t", ["mcp"]))
            .allow_command("t")
            .agent(Agent::new("r", "Reviews.", "Review.\n"))
            .command(Command::new("c", "Checks.", "Check $ARGUMENTS.\n"))
    }

    // sokf-tests: HAR-12_AC-1
    // sokf-tests: HAR-12_AC-2
    // sokf-tests: HAR-12_AC-3
    // sokf-tests: HAR-12_AC-5
    #[test]
    fn renders_into_kilos_paths() {
        let names = |scope| -> Vec<String> {
            let cx = Context::new("t", scope, "/nowhere", None);
            Kilo.render(&full(), &cx)
                .unwrap()
                .iter()
                .map(|p| format!("{} {}", p.name(), p.location()))
                .collect()
        };
        assert_eq!(
            names(Scope::Project),
            [
                "instructions AGENTS.md",
                "skills .agents/skills",
                "hooks .kilo/plugins",
                "mcp kilo.json",
                "permissions kilo.json",
                "agents .kilo/agents",
                "commands .kilo/commands"
            ]
        );
        assert_eq!(
            names(Scope::User),
            [
                "instructions .config/kilo/AGENTS.md",
                "skills .agents/skills",
                "hooks .config/kilo/plugins",
                "mcp .config/kilo/kilo.json",
                "permissions .config/kilo/kilo.json",
                "agents .config/kilo/agents",
                "commands .config/kilo/commands"
            ]
        );
        let cx = Context::new("t", Scope::Project, "/nowhere", None);
        assert_eq!(
            Kilo.reads(Item::Mcp, &cx).unwrap(),
            Reads::always(["kilo.json", "opencode.json"])
        );
        let ts = LAYOUT.plugin("t", &full());
        assert!(ts.contains("\"t hook kilo stop\""), "{ts}");
        assert!(ts.contains("import type { Plugin } from \"@kilocode/plugin\";"));
        assert!(!ts.contains("__"), "every placeholder filled: {ts}");
        assert_eq!(Kilo.scopes(), [Scope::Project, Scope::User]);
    }

    // sokf-tests: HAR-12_AC-4
    // sokf-tests: HAR-12_AC-6
    #[test]
    fn hooks_and_notes() {
        let i = Kilo
            .parse_hook(Event::PreTool, r#"{"tool_name":"bash","session_id":"s"}"#)
            .unwrap();
        assert_eq!(i.harness, "kilo");
        assert_eq!(i.tool.unwrap().kind, ToolKind::Shell);
        for (n, k) in [
            ("list", ToolKind::Read),
            ("apply_patch", ToolKind::Write),
            ("t_run", ToolKind::Other),
        ] {
            assert_eq!(tool_kind(n), k);
        }
        let deny = Kilo
            .answer(Event::PreTool, &Answer::Deny { reason: "r".into() })
            .unwrap();
        assert_eq!(deny.stdout, r#"{"answer":"deny","reason":"r"}"#);
        let part = |action| PartResult {
            part: "hooks".into(),
            state: State::Absent,
            action,
            path: String::new(),
            by: None,
            in_place: false,
        };
        let cx = Context::new("t", Scope::Project, "/nowhere", None);
        let notes = Kilo.notes(&cx, &[part(None)]);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(
            Kilo.notes(&cx, &[part(Some(Action::Created))]),
            ["restart Kilo Code to load the changes"]
        );
    }
}
