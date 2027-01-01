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

/// The template of the plugin for Kilo Code, which has no command hooks, and has
/// the plugin interface of OpenCode 1. The template has only a default export,
/// because Kilo Code refuses a plugin file with any other. No test checks the
/// template's types, so after a change, check them by hand against
/// `@kilocode/plugin`.
///
/// These are the reasons for choices that the template doesn't explain:
///
/// - It decides a stop at `session.idle`, because Kilo Code has no hook that
///   can refuse the end of a turn. `experimental.text.complete` comes after
///   every text part, and so also in the middle of a turn.
/// - `kilo run` exits at the first idle, so a continue reaches the model only in
///   the TUI and the server.
/// - It never sends a continuation twice, because it can't tell whether Kilo
///   Code accepted the first one.
/// - A fork has the source `resume`, because it contains the copied messages,
///   and Kilo Code doesn't say that it is a new fork.
const TEMPLATE: &str = include_str!("plugin.ts");

/// Kilo Code's paths. Its directory and its configuration file are `.kilo`
/// and `kilo.json` in the project, and `~/.config/kilo` and the `kilo.json`
/// in that directory at the user scope. Kilo Code also reads an
/// `opencode.json` beside each `kilo.json`, but not the `.opencode`
/// directory. The instructions file is the first of `AGENTS.md` and
/// `CLAUDE.md` that exists, or of `.config/kilo/AGENTS.md` and
/// `.claude/CLAUDE.md` at the user scope, else the first of the two. Kilo
/// Code loads only that file and the files listed in the array `instructions`
/// of its configuration files. It ignores the key `policies` of OpenCode 2, and
/// drops a configuration file of the project that contains `{env:…}`, with the
/// MCP servers and the permissions in it.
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
    fn hook_events(&self) -> &[Event] {
        &plugin::EVENTS
    }

    fn program(&self) -> Option<&str> {
        Some("kilo")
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
        Some(".config/kilo")
    }

    /// When `KILO_CONFIG_DIR` is set, Kilo Code still loads its global folder
    /// too.
    fn folder_variables(&self) -> &[FolderVariable] {
        const {
            &[
                FolderVariable::new("KILO_CONFIG_DIR", ".config/kilo").keeps_default(),
                FolderVariable::new("XDG_CONFIG_HOME", ".config/kilo").inside("kilo"),
            ]
        }
    }

    fn used(&self, cx: &Context) -> bool {
        crate::common::used::used(cx, &["kilo.json", ".kilo"], &[".config/kilo"])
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
        let mut reads = LAYOUT.reads(item, cx);
        if matches!(item, Item::Mcp | Item::Permissions) {
            // OpenCode and Kilo Code both read `opencode.json`, but Kilo Code
            // refuses the whole file when it has OpenCode 2's key
            // `permissions`, so it then needs the entries in `kilo.json`.
            // A file that can't be read or parsed counts as one that Kilo Code
            // loads, and gives no error here.
            reads.always.retain(|at| {
                let text = cx.settings(at).ok().flatten();
                let doc = text.and_then(|t| jsonc::parse(&t).ok());
                at.ends_with(LAYOUT.config) || !doc.is_some_and(|d| has_permissions_list(&d))
            });
        }
        Ok(reads)
    }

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

    fn parse_hook(&self, event: Event, text: &str) -> serde_json::Result<HookInput> {
        extension::parse(ID, event, text, tool_kind)
    }

    fn answer(&self, event: Event, answer: &Answer) -> Result<Output> {
        extension::answer(ID, event, answer)
    }

    fn notes(&self, _cx: &Context, parts: &[PartResult]) -> Vec<String> {
        if parts.iter().any(PartResult::changed) {
            vec!["restart Kilo Code to load the changes".into()]
        } else {
            Vec::new()
        }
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

    // sokf-tests: stories-tool-authors#st-20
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
