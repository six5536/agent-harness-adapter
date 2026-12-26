//! The adapter for the OpenAI Codex CLI.
//!
//! The adapter follows <https://learn.chatgpt.com/docs/agent-configuration/agents-md>,
//! <https://learn.chatgpt.com/docs/hooks>,
//! <https://learn.chatgpt.com/docs/config-file/config-basic>,
//! <https://learn.chatgpt.com/docs/extend/mcp>,
//! <https://learn.chatgpt.com/docs/build-skills>, and
//! <https://learn.chatgpt.com/docs/agent-configuration/subagents>
//! (checked 2026-10-06, and again on 2026-12-08 for a sub-agent's start and
//! stop).

use serde_json::{Value, json};

use crate::{
    Result,
    common::{
        parts::{self, GroupHooks},
        protocol, toml_out,
    },
    harness::{Context, FolderVariable, Harness, Part, PartResult, Reads, Scope},
    hook::{Answer, Event, HookInput, Output, ToolCall, ToolKind, claude_names},
    integration::{Background, Integration, Item, McpServer, Transport},
};

/// OpenAI Codex CLI (`codex`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Codex;

const ID: &str = "codex";

/// Codex's name for `event`, which is Claude Code's name for it.
#[expect(
    clippy::unnecessary_wraps,
    reason = "`GroupHooks::event` takes this shape, as some harnesses lack an event"
)]
// sokf-implements: HAR-2_AC-3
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

/// Codex's matcher for a tool kind: `^Bash$` for the shell, and none for the
/// other kinds, because only the shell tool's name is confirmed.
fn matcher(kind: ToolKind) -> Option<&'static str> {
    (kind == ToolKind::Shell).then_some("^Bash$")
}

fn tool_kind(name: &str) -> ToolKind {
    match name {
        "Bash" | "shell" | "local_shell" => ToolKind::Shell,
        "apply_patch" => ToolKind::Write,
        n if n.starts_with("mcp__") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

const LAYOUT: GroupHooks = GroupHooks {
    path: |e| vec!["hooks".into(), e.into()],
    event: event_name,
    matcher,
    named: parts::no_named,
    timeout: parts::seconds,
    harness: ID,
};

/// An MCP server as a `[mcp_servers.<name>]` table.
// sokf-implements: HAR-2_AC-5
fn mcp_table(s: &McpServer) -> Value {
    match s.transport() {
        Transport::Stdio { .. } => s.to_json(),
        Transport::Http { url, headers } => {
            let mut v = json!({ "url": url });
            if !headers.is_empty() {
                v["http_headers"] = s.to_json()["headers"].clone();
            }
            v
        }
    }
}

fn location(item: Item, cx: &Context) -> Option<&'static str> {
    let user = cx.scope == Scope::User;
    Some(match item {
        Item::Instructions if user => ".codex/AGENTS.md",
        Item::Instructions => "AGENTS.md",
        Item::Skills => ".agents/skills",
        Item::Hooks => ".codex/hooks.json",
        Item::Mcp => ".codex/config.toml",
        Item::Agents => ".codex/agents",
        // No allowed commands, because the syntax of Codex's rule files isn't
        // confirmed. No commands, because Codex deprecates them in favour of
        // skills.
        _ => return None,
    })
}

/// Claude Code's name for a Codex tool (`HAR-15_AC-2`), or `None` for a tool
/// with no Claude Code name.
// sokf-implements: HAR-15_AC-2
fn claude_name(name: &str) -> Option<&'static str> {
    match name {
        "shell" | "local_shell" | "Bash" => Some("Bash"),
        "apply_patch" => Some("Edit"),
        _ => None,
    }
}

impl Harness for Codex {
    fn id(&self) -> &str {
        ID
    }

    /// Every event, a sub-agent's start and stop included.
    // sokf-implements: HAR-2_AC-3
    fn hook_events(&self) -> &[Event] {
        &Event::ALL
    }

    /// Hooks that only run in the background, at every event but the
    /// session's end, where Codex runs each hook as an ordinary one.
    // sokf-implements: HAR-2_AC-8
    fn background_hooks(&self, event: Event) -> &[Background] {
        match event {
            Event::SessionEnd => &[],
            _ => &[Background::Run],
        }
    }

    // sokf-implements: HAR-15_AC-1
    fn program(&self) -> Option<&str> {
        Some("codex")
    }

    fn claude_tool(&self, call: &ToolCall) -> ToolCall {
        claude_names::named(call, claude_name(&call.name))
    }

    // sokf-implements: HAR-2_AC-1
    fn scopes(&self) -> &[Scope] {
        &[Scope::Project, Scope::User]
    }

    // sokf-implements: HAR-18_AC-5
    fn default_user_folder(&self) -> Option<&str> {
        Some(".codex")
    }

    // sokf-implements: HAR-18_AC-1
    fn folder_variables(&self) -> &[FolderVariable] {
        const { &[FolderVariable::new("CODEX_HOME", ".codex")] }
    }

    // sokf-implements: HAR-16_AC-2
    fn used(&self, cx: &Context) -> bool {
        crate::common::used::used(cx, &[".codex"], &[".codex"])
    }

    // sokf-implements: HAR-2_AC-2
    // sokf-implements: HAR-2_AC-4
    // sokf-implements: HAR-2_AC-6
    fn render(&self, integration: &Integration, cx: &Context) -> Result<Vec<Part>> {
        let mut out = Vec::new();
        for item in integration.items() {
            let Some(at) = location(item, cx) else {
                continue;
            };
            out.push(match item {
                Item::Instructions => {
                    parts::instructions(at, integration.instructions_block().unwrap_or_default())
                }
                Item::Skills => parts::skills(at, integration),
                Item::Hooks => {
                    Part::merge(item.as_str(), at, parts::group_hooks(&LAYOUT, integration)?)
                }
                Item::Mcp => parts::mcp(at, "mcp_servers", integration, mcp_table),
                Item::Agents => parts::agents(at, ".toml", integration, |a| {
                    toml_out::strings(&[
                        ("name", a.name()),
                        ("description", a.description()),
                        ("developer_instructions", a.prompt()),
                    ])
                }),
                _ => continue,
            });
        }
        Ok(out)
    }

    fn reads(&self, item: Item, cx: &Context) -> Result<Reads> {
        Ok(Reads::always(location(item, cx)))
    }

    fn parse_hook(&self, event: Event, text: &str) -> serde_json::Result<HookInput> {
        protocol::parse(ID, event, text, tool_kind, "last_assistant_message")
    }

    fn answer(&self, event: Event, answer: &Answer) -> Result<Output> {
        protocol::answer(ID, event, event_name(event), answer)
    }

    // sokf-implements: HAR-2_AC-7
    fn notes(&self, cx: &Context, parts: &[PartResult]) -> Vec<String> {
        let written = |name: &str| parts.iter().any(|p| p.part == name && p.wrote());
        let mut out = Vec::new();
        if !parts.iter().any(PartResult::changed) {
            return out;
        }
        // The notes on trust and approval apply only if the install wrote a
        // part, not if it only removed parts.
        if cx.scope == Scope::Project && parts.iter().any(PartResult::wrote) {
            out.push(
                "Codex reads the project's .codex files only once you trust the project".into(),
            );
        }
        if written("hooks") {
            out.push("new hooks run only once approved in Codex's /hooks".into());
        }
        out.push("restart Codex to load the changes".into());
        out
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{
        harness::{Action, MergeOp, Profile, State},
        integration::{Agent, Command, Hook, Skill},
    };

    fn full() -> Integration {
        Integration::new()
            .instructions("Use t.\n")
            .skill(Skill::new("t", "Use t.", "# T\n"))
            .hook(Hook::new(Event::Stop, "t hook {harness} {event}"))
            .hook(
                Hook::new(Event::PreTool, "t hook {harness} {event}")
                    .tools(ToolKind::Shell)
                    .timeout(Duration::from_secs(9)),
            )
            .hook(Hook::new(Event::PostTool, "t hook {harness} {event}").tools(ToolKind::Write))
            .mcp_server(McpServer::stdio("t", "t", ["mcp"]))
            .mcp_server(McpServer::http("w", "https://w").header("A", "b"))
            .allow_command("t")
            .agent(Agent::new("r", "Reviews.", "Review.\n"))
            .command(Command::new("c", "Checks.", "Check.\n"))
    }

    fn rendered(scope: Scope) -> Profile {
        let cx = Context::new("t", scope, "/nowhere", None);
        Profile::new(Codex.render(&full(), &cx).unwrap())
    }

    // sokf-tests: HAR-2_AC-1
    // sokf-tests: HAR-2_AC-2
    // sokf-tests: HAR-2_AC-3
    // sokf-tests: HAR-2_AC-4
    // sokf-tests: HAR-2_AC-5
    // sokf-tests: HAR-2_AC-6
    #[test]
    fn renders_every_item_it_takes() {
        let names = |s| -> Vec<String> {
            rendered(s)
                .parts()
                .iter()
                .map(|p| format!("{} {}", p.name(), p.location()))
                .collect()
        };
        assert_eq!(
            names(Scope::Project),
            [
                "instructions AGENTS.md",
                "skills .agents/skills",
                "hooks .codex/hooks.json",
                "mcp .codex/config.toml",
                "agents .codex/agents"
            ]
        );
        assert_eq!(names(Scope::User)[0], "instructions .codex/AGENTS.md");
        assert_eq!(Codex.scopes(), [Scope::Project, Scope::User]);
        let p = rendered(Scope::Project);
        let hooks = p.part("hooks").unwrap().ops();
        assert_eq!(hooks.len(), 9);
        assert_eq!(
            hooks[3].value(),
            &json!([{ "matcher": "^Bash$", "hooks": [{ "type": "command", "command": "t hook codex pre-tool", "timeout": 9 }] }])
        );
        // Writes have no confirmed matcher, so the hook runs for every tool.
        assert_eq!(
            hooks[4].value(),
            &json!([{ "hooks": [{ "type": "command", "command": "t hook codex post-tool" }] }])
        );
        assert_eq!(
            p.part("mcp").unwrap().ops(),
            &[
                MergeOp::object_member(
                    ["mcp_servers"],
                    "t",
                    json!({ "command": "t", "args": ["mcp"] })
                ),
                MergeOp::object_member(
                    ["mcp_servers"],
                    "w",
                    json!({ "url": "https://w", "http_headers": { "A": "b" } })
                ),
            ]
        );
        let cx = Context::new("t", Scope::Project, "/nowhere", None);
        assert_eq!(
            Codex.reads(Item::Permissions, &cx).unwrap(),
            Reads::default()
        );
        assert_eq!(
            Codex.reads(Item::Skills, &cx).unwrap(),
            Reads::always([".agents/skills"])
        );
    }

    #[test]
    fn agents_are_toml_files() {
        let i = Integration::new().agent(Agent::new("r", "Reviews.", "Review.\n"));
        let cx = Context::new("t", Scope::Project, "/nowhere", None);
        let parts = Codex.render(&i, &cx).unwrap();
        assert_eq!(parts[0].location(), ".codex/agents");
        assert!(parts[0].same_content(&Part::files(
            "agents",
            ".codex/agents",
            vec![(
                "r.toml".into(),
                "name = \"r\"\ndescription = \"Reviews.\"\ndeveloper_instructions = \"\"\"\nReview.\n\"\"\"\n".into()
            )]
        )));
    }

    #[test]
    fn input_and_answers_are_claudes() {
        let i = Codex
            .parse_hook(
                Event::PreTool,
                r#"{"tool_name":"apply_patch","tool_input":{}}"#,
            )
            .unwrap();
        assert_eq!(
            (i.harness.as_str(), i.tool.unwrap().kind),
            ("codex", ToolKind::Write)
        );
        assert_eq!(tool_kind("shell"), ToolKind::Shell);
        assert_eq!(tool_kind("mcp__a__b"), ToolKind::Mcp);
        assert_eq!(tool_kind("x"), ToolKind::Other);
        assert_eq!(
            Codex
                .answer(Event::Stop, &Answer::Continue { reason: "r".into() })
                .unwrap()
                .stdout,
            r#"{"decision":"block","reason":"r"}"#
        );
    }

    // sokf-tests: HAR-2_AC-3
    #[test]
    fn a_subagents_hooks_are_claudes() {
        let i = Integration::new()
            .hook(
                Hook::new(Event::SubagentStart, "t hook {harness} {event}").tools(ToolKind::Shell),
            )
            .hook(
                Hook::new(Event::SubagentStop, "t hook {harness} {event}").tools(ToolKind::Shell),
            );
        let cx = Context::new("t", Scope::Project, "/nowhere", None);
        let parts = Codex.render(&i, &cx).unwrap();
        let hooks = parts.iter().find(|p| p.name() == "hooks").unwrap();
        let at = |event: &str| {
            hooks
                .ops()
                .iter()
                .find(|o| {
                    o.value()
                        .to_string()
                        .contains(&format!("t hook codex {event}"))
                })
                .unwrap()
                .value()
                .clone()
        };
        // No matcher, so that the hooks run for every type of sub-agent.
        assert_eq!(
            at("subagent-start"),
            serde_json::json!([{ "hooks": [{ "type": "command", "command": "t hook codex subagent-start" }] }])
        );
        assert_eq!(
            at("subagent-stop"),
            serde_json::json!([{ "hooks": [{ "type": "command", "command": "t hook codex subagent-stop" }] }])
        );
        let input = Codex
            .parse_hook(
                Event::SubagentStop,
                r#"{"agent_id":"a1","agent_type":"worker","stop_hook_active":true}"#,
            )
            .unwrap();
        assert_eq!(
            (
                input.agent_id.as_deref(),
                input.agent_type.as_deref(),
                input.continuing
            ),
            (Some("a1"), Some("worker"), true)
        );
        let out = |e, a: Answer| Codex.answer(e, &a).unwrap().stdout;
        assert_eq!(
            out(Event::SubagentStart, Answer::Context { text: "c".into() }),
            r#"{"hookSpecificOutput":{"hookEventName":"SubagentStart","additionalContext":"c"}}"#
        );
        assert_eq!(
            out(Event::SubagentStop, Answer::Continue { reason: "r".into() }),
            r#"{"decision":"block","reason":"r"}"#
        );
    }

    // sokf-tests: HAR-2_AC-7
    #[test]
    fn notes_after_writes() {
        let cx = Context::new("t", Scope::Project, "/nowhere", None);
        let part = |name: &str, action| PartResult {
            part: name.into(),
            state: State::Absent,
            action,
            path: String::new(),
            by: None,
            in_place: false,
        };
        let notes = Codex.notes(&cx, &[part("hooks", None)]);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(
            Codex.notes(&cx, &[part("hooks", Some(Action::Created))]),
            [
                "Codex reads the project's .codex files only once you trust the project",
                "new hooks run only once approved in Codex's /hooks",
                "restart Codex to load the changes"
            ]
        );
        let user = Context::new("t", Scope::User, "/nowhere", None);
        assert_eq!(
            Codex.notes(&user, &[part("skills", Some(Action::Created))]),
            ["restart Codex to load the changes"]
        );
        // After an uninstall: no trust or approval, only the restart.
        assert_eq!(
            Codex.notes(&cx, &[part("hooks", Some(Action::Removed))]),
            ["restart Codex to load the changes"]
        );
        let notes = Codex.notes(&cx, &[part("hooks", Some(Action::Kept))]);
        assert!(notes.is_empty(), "{notes:?}");
    }
}
