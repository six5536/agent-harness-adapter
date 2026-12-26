//! The adapter for GitHub Copilot: the Copilot CLI, the VS Code agent, and
//! the cloud agent.
//!
//! The adapter follows <https://docs.github.com/en/copilot/reference/hooks-configuration>,
//! <https://docs.github.com/copilot/customizing-copilot/adding-custom-instructions-for-github-copilot>,
//! <https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference>,
//! <https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-mcp-servers>,
//! <https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-skills>,
//! <https://code.visualstudio.com/docs/copilot/customization/hooks>, and
//! <https://code.visualstudio.com/docs/copilot/customization/mcp-servers>
//! (checked 2026-10-06).

use serde::Serialize;
use serde_json::{Map, Value, json, ser::PrettyFormatter};

use crate::{
    Result,
    common::{parts, protocol},
    harness::{Context, FolderVariable, Harness, MergeOp, Part, PartResult, Reads, Scope, finds},
    hook::{Answer, Event, HookInput, Output, ToolCall, ToolKind, claude_names},
    integration::{Hook, Integration, Item, McpServer},
};

/// GitHub Copilot (`copilot`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Copilot;

const ID: &str = "copilot";
const LOCAL: &str = ".github/copilot/settings.local.json";

/// Copilot's name for `event`.
// sokf-implements: HAR-5_AC-3
fn event_name(event: Event) -> Option<&'static str> {
    Some(match event {
        Event::SessionStart => "sessionStart",
        Event::SessionEnd => "sessionEnd",
        Event::PromptSubmit => "userPromptSubmitted",
        Event::PreTool => "preToolUse",
        Event::PostTool => "postToolUse",
        Event::Stop => "agentStop",
        Event::PreCompact => "preCompact",
        // Copilot's forms of a sub-agent's start and stop are unchecked, so
        // the library leaves them out.
        Event::SubagentStart | Event::SubagentStop => return None,
    })
}

/// The kind of a Copilot tool. Only some of Copilot's tool names are
/// confirmed, so a name not listed here gets the kind of the Claude Code tool
/// of that name.
fn tool_kind(name: &str) -> ToolKind {
    match name {
        "bash" | "powershell" | "shell" => ToolKind::Shell,
        "view" | "read" | "grep" | "glob" => ToolKind::Read,
        "edit" | "create" | "write" => ToolKind::Write,
        n if n.starts_with("mcp") => ToolKind::Mcp,
        n => crate::claude::tool_kind(n),
    }
}

/// One hook entry, which gives the hook's command for both bash and
/// PowerShell, and its timeout if it has one.
fn entry(h: &Hook) -> Value {
    let command = h.command(ID);
    let mut e = json!({ "type": "command", "bash": command, "powershell": command });
    if let Some(t) = h.timeout_value() {
        e["timeoutSec"] = parts::seconds(t);
    }
    e
}

/// The text of the tool's hook file,
/// `{"version": 1, "hooks": {<event>: [...]}}`, with only the events that
/// have hooks, pretty-printed with an indent of two spaces.
fn hook_file(integration: &Integration) -> String {
    let mut events = Map::new();
    for event in Event::ALL {
        let Some(name) = event_name(event) else {
            continue;
        };
        let hooks: Vec<Value> = integration
            .hooks()
            .iter()
            .filter(|h| h.event() == event && !h.left_out_by(&Copilot))
            .map(entry)
            .collect();
        if !hooks.is_empty() {
            events.insert(name.to_string(), Value::Array(hooks));
        }
    }
    let doc = json!({ "version": 1, "hooks": events });
    let mut buf = Vec::new();
    let mut ser =
        serde_json::Serializer::with_formatter(&mut buf, PrettyFormatter::with_indent(b"  "));
    doc.serialize(&mut ser).expect("a JSON value serialises");
    let mut text = String::from_utf8(buf).expect("serde_json writes UTF-8");
    text.push('\n');
    text
}

/// The merge ops of the hooks in the local settings: for each event, one op
/// with the tool's entries.
fn local_hook_ops(integration: &Integration) -> Result<Vec<MergeOp>> {
    let hooks: Vec<&Hook> = integration.hooks().iter().collect();
    let owned = parts::owner(integration, &hooks)?;
    Ok(Event::ALL
        .into_iter()
        .filter_map(|event| Some((event, event_name(event)?)))
        .map(|(event, name)| {
            let entries = hooks
                .iter()
                .filter(|h| h.event() == event && !h.left_out_by(&Copilot))
                .map(|h| entry(h))
                .collect();
            MergeOp::owned_entries(["hooks", name], "bash", owned.clone(), entries)
        })
        .collect())
}

fn location(item: Item, cx: &Context) -> Option<&'static str> {
    Some(match (item, cx.scope) {
        (Item::Hooks, Scope::Local) => LOCAL,
        (_, Scope::Local) => return None,
        (Item::Instructions, Scope::User) => ".copilot/copilot-instructions.md",
        (Item::Instructions, _) => "AGENTS.md",
        (Item::Skills, _) => ".agents/skills",
        (Item::Hooks, Scope::User) => ".copilot/hooks",
        (Item::Hooks, _) => ".github/hooks",
        (Item::Mcp, Scope::User) => ".copilot/mcp-config.json",
        (Item::Mcp, _) => ".mcp.json",
        (Item::Agents, Scope::User) => ".copilot/agents",
        (Item::Agents, _) => ".github/agents",
        // No allowed commands, because no Copilot file contains them. No
        // commands, because Copilot's slash commands are prompt files, which
        // are deprecated.
        _ => return None,
    })
}

/// The agents as `<name>.agent.md` files under `dir`. Copilot loads
/// `<name>.md` too, and takes the agent's id from the file's name, so an agent
/// that Copilot finds in the source through a link gets no second file.
// sokf-implements: HAR-5_AC-6
fn agents(dir: &str, integration: &Integration, cx: &Context) -> Part {
    let mut files = Vec::new();
    for agent in integration.agents() {
        let source = format!("{}.md", agent.name());
        let own = format!("{}.agent.md", agent.name());
        let names = [source.as_str(), own.as_str()];
        if !finds(integration, cx, (Item::Agents, &source), dir, &names) {
            files.push((own, agent.to_markdown(&[])));
        }
    }
    Part::files(Item::Agents.as_str(), dir, files)
}

/// Claude Code's name for a Copilot tool (`HAR-15_AC-2`), or `None` for a
/// tool with no Claude Code name.
// sokf-implements: HAR-15_AC-2
fn claude_name(name: &str) -> Option<&'static str> {
    match name {
        "bash" | "powershell" | "shell" => Some("Bash"),
        "view" | "read" => Some("Read"),
        "grep" => Some("Grep"),
        "glob" => Some("Glob"),
        "edit" => Some("Edit"),
        "create" | "write" => Some("Write"),
        _ => None,
    }
}

impl Harness for Copilot {
    fn id(&self) -> &str {
        ID
    }

    // sokf-implements: HAR-15_AC-1
    fn program(&self) -> Option<&str> {
        Some("copilot")
    }

    fn claude_tool(&self, call: &ToolCall) -> ToolCall {
        claude_names::named(call, claude_name(&call.name))
    }

    // sokf-implements: HAR-5_AC-1
    fn scopes(&self) -> &[Scope] {
        &[Scope::Project, Scope::User, Scope::Local]
    }

    // sokf-implements: HAR-18_AC-5
    fn default_user_folder(&self) -> Option<&str> {
        Some(".copilot")
    }

    /// With `COPILOT_HOME` set, Copilot loads the user's skills from
    /// `skills` in that folder, and no longer from `~/.agents/skills`.
    // sokf-implements: HAR-18_AC-1
    fn folder_variables(&self) -> &[FolderVariable] {
        const {
            &[
                FolderVariable::new("COPILOT_HOME", ".copilot"),
                FolderVariable::new("COPILOT_HOME", ".agents/skills").inside("skills"),
            ]
        }
    }

    // sokf-implements: HAR-16_AC-2
    fn used(&self, cx: &Context) -> bool {
        crate::common::used::used(
            cx,
            &[".github/copilot-instructions.md", ".github/copilot"],
            &[".copilot"],
        )
    }

    // sokf-implements: HAR-5_AC-2
    // sokf-implements: HAR-5_AC-6
    // sokf-implements: HAR-5_AC-7
    // sokf-implements: HAR-5_AC-8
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
                Item::Hooks if at == LOCAL => {
                    Part::merge(item.as_str(), at, local_hook_ops(integration)?)
                }
                Item::Hooks => Part::files(
                    item.as_str(),
                    at,
                    vec![(format!("{}.json", cx.tool), hook_file(integration))],
                ),
                Item::Mcp => parts::mcp(at, "mcpServers", integration, McpServer::to_json),
                Item::Agents => agents(at, integration, cx),
                _ => continue,
            });
        }
        Ok(out)
    }

    // sokf-implements: HAR-5_AC-9
    fn reads(&self, item: Item, cx: &Context) -> Result<Reads> {
        let own = Reads::always(location(item, cx));
        Ok(match (item, cx.scope) {
            (Item::Instructions, Scope::Project) => {
                Reads::always(["AGENTS.md", "CLAUDE.md", ".github/copilot-instructions.md"])
            }
            (Item::Skills, Scope::Project) => {
                Reads::always([".agents/skills", ".github/skills", ".claude/skills"])
            }
            (Item::Skills, Scope::User) => {
                Reads::always([".agents/skills", ".copilot/skills"]).maybe([".claude/skills"])
            }
            (Item::Hooks, Scope::Project) => own.maybe([".claude/settings.json"]),
            (Item::Agents, Scope::Project) => own.maybe([".claude/agents"]),
            _ => own,
        })
    }

    // sokf-implements: HAR-5_AC-4
    fn parse_hook(&self, event: Event, text: &str) -> serde_json::Result<HookInput> {
        // VS Code sends the fields with Claude Code's names. The CLI and the
        // cloud agent send fields in camelCase.
        let mut input = protocol::parse(ID, event, text, tool_kind, "last_assistant_message")?;
        let raw = input.raw.clone();
        let text = |k: &str| protocol::text(&raw, k);
        if let Some(s) = text("sessionId") {
            input.session_id = Some(s);
        }
        if let Some(name) = text("toolName") {
            let args = match raw.get("toolArgs") {
                Some(Value::String(s)) => {
                    serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.clone()))
                }
                Some(v) => v.clone(),
                None => Value::Null,
            };
            input.tool = Some(ToolCall::new(name.clone(), tool_kind(&name), args));
        }
        if let Some(r) = raw.get("toolResult") {
            input.tool_output = Some(r.clone());
        }
        Ok(input)
    }

    // sokf-implements: HAR-5_AC-5
    // sokf-implements: HAR-5_AC-10
    fn notes(&self, cx: &Context, parts: &[PartResult]) -> Vec<String> {
        let hooks = parts.iter().any(|p| p.part == "hooks" && p.wrote());
        if hooks && cx.scope != Scope::User {
            vec!["Copilot runs the repository's hooks only in a trusted folder".into()]
        } else {
            Vec::new()
        }
    }

    fn answer(&self, event: Event, answer: &Answer) -> Result<Output> {
        Ok(match (answer, event) {
            (Answer::Allow { stderr }, _) => Output::json(json!({})).stderr(stderr.clone()),
            (Answer::Deny { reason }, Event::PreTool) => Output::json(json!({
                "permissionDecision": "deny", "permissionDecisionReason": reason
            })),
            (Answer::Continue { reason }, Event::Stop) => {
                Output::json(json!({ "decision": "block", "reason": reason }))
            }
            // Copilot's answers that deny a prompt or add context aren't
            // confirmed.
            _ => return Err(protocol::unsupported(ID, event, answer)),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{
        harness::Profile,
        integration::{Agent, Command, McpServer, Skill},
    };

    fn full() -> Integration {
        Integration::new()
            .instructions("Use t.\n")
            .skill(Skill::new("t", "Use t.", "# T\n"))
            .hook(Hook::new(Event::Stop, "t hook {harness} {event}"))
            .hook(
                Hook::new(Event::PreTool, "t hook {harness} {event}")
                    .timeout(Duration::from_secs(10)),
            )
            .mcp_server(McpServer::stdio("t", "t", ["mcp"]))
            .allow_command("t")
            .agent(Agent::new("r", "Reviews.", "Review.\n"))
            .command(Command::new("c", "Checks.", "Check.\n"))
    }

    fn names(scope: Scope) -> Vec<String> {
        let cx = Context::new("t", scope, "/nowhere", None);
        Copilot
            .render(&full(), &cx)
            .unwrap()
            .iter()
            .map(|p| format!("{} {}", p.name(), p.location()))
            .collect()
    }

    // sokf-tests: HAR-5_AC-1
    // sokf-tests: HAR-5_AC-2
    // sokf-tests: HAR-5_AC-3
    // sokf-tests: HAR-5_AC-6
    // sokf-tests: HAR-5_AC-7
    // sokf-tests: HAR-5_AC-8
    // sokf-tests: HAR-5_AC-9
    #[test]
    fn renders_every_item_per_scope() {
        assert_eq!(
            names(Scope::Project),
            [
                "instructions AGENTS.md",
                "skills .agents/skills",
                "hooks .github/hooks",
                "mcp .mcp.json",
                "agents .github/agents"
            ]
        );
        assert_eq!(
            names(Scope::User),
            [
                "instructions .copilot/copilot-instructions.md",
                "skills .agents/skills",
                "hooks .copilot/hooks",
                "mcp .copilot/mcp-config.json",
                "agents .copilot/agents"
            ]
        );
        assert_eq!(
            names(Scope::Local),
            ["hooks .github/copilot/settings.local.json"]
        );
        assert_eq!(
            hook_file(&full()),
            "{\n  \"version\": 1,\n  \"hooks\": {\n    \"preToolUse\": [\n      {\n        \"type\": \"command\",\n        \"bash\": \"t hook copilot pre-tool\",\n        \"powershell\": \"t hook copilot pre-tool\",\n        \"timeoutSec\": 10\n      }\n    ],\n    \"agentStop\": [\n      {\n        \"type\": \"command\",\n        \"bash\": \"t hook copilot stop\",\n        \"powershell\": \"t hook copilot stop\"\n      }\n    ]\n  }\n}\n"
        );
        let cx = Context::new("t", Scope::Local, "/nowhere", None);
        let p = Profile::new(Copilot.render(&full(), &cx).unwrap());
        let ops = p.part("hooks").unwrap().ops();
        assert_eq!(ops.len(), 7);
        assert_eq!(ops[5].path(), ["hooks", "agentStop"]);
        let project = Context::new("t", Scope::Project, "/nowhere", None);
        assert!(
            Copilot
                .reads(Item::Instructions, &project)
                .unwrap()
                .loads("CLAUDE.md")
        );
        assert!(
            Copilot
                .reads(Item::Skills, &project)
                .unwrap()
                .loads(".claude/skills")
        );
        assert!(
            Copilot
                .reads(Item::Agents, &project)
                .unwrap()
                .may_load(".claude/agents")
        );
        assert!(
            Copilot
                .reads(Item::Hooks, &project)
                .unwrap()
                .may_load(".claude/settings.json")
        );
        let user = Context::new("t", Scope::User, "/nowhere", None);
        assert!(
            Copilot
                .reads(Item::Skills, &user)
                .unwrap()
                .loads(".copilot/skills")
        );
        assert_eq!(Copilot.scopes().len(), 3);
    }

    // sokf-tests: HAR-5_AC-4
    #[test]
    fn input_in_either_casing() {
        let i = Copilot
            .parse_hook(
                Event::PreTool,
                r#"{"sessionId":"s","cwd":"/w","toolName":"bash","toolArgs":"{\"command\":\"ls\"}"}"#,
            )
            .unwrap();
        assert_eq!(i.session_id.as_deref(), Some("s"));
        let tool = i.tool.unwrap();
        assert_eq!(
            (tool.kind, tool.input),
            (ToolKind::Shell, json!({"command": "ls"}))
        );
        let i = Copilot
            .parse_hook(
                Event::PreTool,
                r#"{"toolName":"edit","toolArgs":{"p":1},"toolResult":"ok"}"#,
            )
            .unwrap();
        assert_eq!(i.tool.unwrap().input, json!({"p": 1}));
        assert_eq!(i.tool_output, Some(json!("ok")));
        let i = Copilot
            .parse_hook(
                Event::PreTool,
                r#"{"toolName":"view","toolArgs":"not json"}"#,
            )
            .unwrap();
        assert_eq!(i.tool.unwrap().input, json!("not json"));
        let i = Copilot
            .parse_hook(
                Event::Stop,
                r#"{"session_id":"v","stop_hook_active":true,"tool_name":"Bash"}"#,
            )
            .unwrap();
        assert_eq!((i.session_id.as_deref(), i.continuing), (Some("v"), true));
        assert_eq!(i.tool.unwrap().kind, ToolKind::Shell);
        assert_eq!(tool_kind("create"), ToolKind::Write);
        assert_eq!(tool_kind("mcp_x"), ToolKind::Mcp);
    }

    // sokf-tests: HAR-5_AC-5
    // sokf-tests: HAR-5_AC-10
    #[test]
    fn notes_say_hooks_need_a_trusted_folder() {
        let part = |action| PartResult {
            part: "hooks".into(),
            state: crate::harness::State::Absent,
            action,
            path: String::new(),
            by: None,
            in_place: false,
        };
        let cx = Context::new("t", Scope::Project, "/nowhere", None);
        assert_eq!(
            Copilot.notes(&cx, &[part(Some(crate::harness::Action::Created))]),
            ["Copilot runs the repository's hooks only in a trusted folder"]
        );
        let notes = Copilot.notes(&cx, &[part(Some(crate::harness::Action::Removed))]);
        assert!(notes.is_empty(), "{notes:?}");
        let user = Context::new("t", Scope::User, "/nowhere", None);
        let notes = Copilot.notes(&user, &[part(Some(crate::harness::Action::Created))]);
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn answers() {
        let out = |e, a: Answer| Copilot.answer(e, &a).map(|o| o.stdout);
        assert_eq!(
            out(Event::PreTool, Answer::Deny { reason: "r".into() }).unwrap(),
            r#"{"permissionDecision":"deny","permissionDecisionReason":"r"}"#
        );
        assert_eq!(
            out(Event::Stop, Answer::Continue { reason: "r".into() }).unwrap(),
            r#"{"decision":"block","reason":"r"}"#
        );
        assert_eq!(
            out(Event::Stop, Answer::Allow { stderr: None }).unwrap(),
            "{}"
        );
        assert!(out(Event::PromptSubmit, Answer::Deny { reason: "r".into() }).is_err());
        assert!(out(Event::SessionStart, Answer::Context { text: "c".into() }).is_err());
    }
}
