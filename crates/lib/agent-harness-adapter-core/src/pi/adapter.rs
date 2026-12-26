//! The adapter for Pi, whose package is `@earendil-works/pi-coding-agent`.
//!
//! The adapter follows the pages `extensions.md`, `configuration.md`,
//! `settings.md`, `skills.md`, `prompt-templates.md`, `mcp.md`,
//! `security.md`, and `session-format.md` under `packages/coding-agent/docs/`
//! of <https://github.com/earendil-works/pi>, and the package's
//! `dist/core/extensions/types.d.ts`, for version 1.0.4 (checked
//! 2026-10-07). For how a session started, the adapter follows the package's
//! `src/core/session-manager.ts`, `src/core/agent-session.ts`, and
//! `src/core/agent-session-runtime.ts` (checked 2026-12-23).

use crate::{
    Result,
    common::{
        extension,
        first_file::{self, FirstFile},
        parts,
    },
    harness::{Context, FolderVariable, Harness, Part, PartResult, Reads, Scope},
    hook::{Answer, Event, HookInput, Output, ToolCall, ToolKind, claude_names},
    integration::{Command, Integration, Item, McpServer},
};

/// Pi (`pi`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Pi;

const ID: &str = "pi";

/// The template of the extension for Pi.
// sokf-implements: HAR-7_AC-8
// sokf-implements: HAR-7_AC-9
const TEMPLATE: &str = include_str!("extension.ts");

/// The directory of Pi's files at `scope`: `.pi` in the project, or
/// `~/.pi/agent` at the user scope.
fn base(scope: Scope) -> &'static str {
    match scope {
        Scope::User => ".pi/agent",
        _ => ".pi",
    }
}

/// The instructions files that Pi can load at `scope`, in the order in which it
/// looks for them. The files are in the project's root, or in `.pi/agent` at
/// the user scope.
fn instructions_files(scope: Scope) -> [String; 3] {
    let dir = match scope {
        Scope::User => ".pi/agent/",
        _ => "",
    };
    ["AGENTS.override.md", "AGENTS.md", "CLAUDE.md"].map(|n| format!("{dir}{n}"))
}

/// Pi's instructions file at `cx`: the first of [`instructions_files`] that
/// exists, else `AGENTS.md`. A file that another harness of the run creates
/// counts as existing when a file after it in that order exists. Pi loads only
/// the chosen file.
// sokf-implements: HAR-7_AC-2
fn instructions_file(cx: &Context) -> String {
    let names = instructions_files(cx.scope);
    cx.first_file(&names, &names[1])
}

/// The text of the extension, for `tool`, that runs the integration's hooks.
// sokf-implements: HAR-7_AC-3
fn extension(tool: &str, integration: &Integration) -> String {
    extension::fill(TEMPLATE, ID, &crate::common::MAIN_EVENTS, tool, integration)
}

fn tool_kind(name: &str) -> ToolKind {
    match name {
        "bash" | "powershell" => ToolKind::Shell,
        "read" | "grep" | "find" | "ls" => ToolKind::Read,
        "edit" | "write" => ToolKind::Write,
        n if n.starts_with("mcp") => ToolKind::Mcp,
        _ => ToolKind::Other,
    }
}

fn location(item: Item, cx: &Context) -> Option<String> {
    let base = base(cx.scope);
    Some(match item {
        Item::Instructions => instructions_file(cx),
        Item::Skills => ".agents/skills".into(),
        Item::Hooks => format!("{base}/extensions"),
        Item::Mcp => format!("{base}/mcp.json"),
        Item::Commands => format!("{base}/prompts"),
        // No agents and no permissions, because Pi has no subagents and no
        // allow-list of commands.
        _ => return None,
    })
}

/// Claude Code's name for a Pi tool (`HAR-15_AC-2`), or `None` for a tool
/// with no Claude Code name.
// sokf-implements: HAR-15_AC-2
fn claude_name(name: &str) -> Option<&'static str> {
    match name {
        "bash" | "powershell" => Some("Bash"),
        "read" => Some("Read"),
        "grep" => Some("Grep"),
        "find" => Some("Glob"),
        "ls" => Some("LS"),
        "edit" => Some("Edit"),
        "write" => Some("Write"),
        _ => None,
    }
}

impl Harness for Pi {
    fn id(&self) -> &str {
        ID
    }

    // sokf-implements: HAR-15_AC-1
    fn program(&self) -> Option<&str> {
        Some("pi")
    }

    fn claude_tool(&self, call: &ToolCall) -> ToolCall {
        claude_names::named(call, claude_name(&call.name))
    }

    // sokf-implements: HAR-7_AC-1
    fn scopes(&self) -> &[Scope] {
        &[Scope::Project, Scope::User]
    }

    // sokf-implements: HAR-18_AC-5
    fn default_user_folder(&self) -> Option<&str> {
        Some(".pi/agent")
    }

    // sokf-implements: HAR-18_AC-1
    fn folder_variables(&self) -> &[FolderVariable] {
        const { &[FolderVariable::new("PI_CODING_AGENT_DIR", ".pi/agent").expands_tilde()] }
    }

    // sokf-implements: HAR-16_AC-2
    fn used(&self, cx: &Context) -> bool {
        crate::common::used::used(cx, &[".pi"], &[".pi"])
    }

    // sokf-implements: HAR-7_AC-5
    // sokf-implements: HAR-7_AC-6
    fn render(&self, integration: &Integration, cx: &Context) -> Result<Vec<Part>> {
        let mut out = Vec::new();
        for item in integration.items() {
            let Some(at) = location(item, cx) else {
                continue;
            };
            out.push(match item {
                Item::Instructions => {
                    parts::instructions(&at, integration.instructions_block().unwrap_or_default())
                }
                Item::Skills => parts::skills(&at, integration),
                Item::Hooks => Part::files(
                    item.as_str(),
                    at,
                    vec![(format!("{}.ts", cx.tool), extension(&cx.tool, integration))],
                ),
                Item::Mcp => parts::mcp(&at, "mcpServers", integration, McpServer::to_json),
                Item::Commands => parts::commands(&at, ".md", integration, Command::to_markdown),
                _ => continue,
            });
        }
        Ok(out)
    }

    fn earlier_locations(&self, item: Item, scope: Scope) -> Vec<String> {
        match item {
            Item::Instructions => instructions_files(scope).into(),
            _ => Vec::new(),
        }
    }

    fn reads(&self, item: Item, cx: &Context) -> Result<Reads> {
        Ok(Reads::always(location(item, cx)))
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
            agent: "Pi",
            files: &instructions_files(cx.scope),
        };
        first_file::lost(cx, &agent, before, after)
    }

    // sokf-implements: HAR-7_AC-4
    fn parse_hook(&self, event: Event, text: &str) -> serde_json::Result<HookInput> {
        extension::parse(ID, event, text, tool_kind)
    }

    // sokf-implements: AHA-2_AC-3
    fn answer(&self, event: Event, answer: &Answer) -> Result<Output> {
        extension::answer(ID, event, answer)
    }

    // sokf-implements: HAR-7_AC-7
    fn notes(&self, cx: &Context, parts: &[PartResult]) -> Vec<String> {
        if !parts.iter().any(PartResult::changed) {
            return Vec::new();
        }
        let mut out = Vec::new();
        if cx.scope == Scope::Project && parts.iter().any(PartResult::wrote) {
            out.push("Pi loads the project's .pi files only once you trust the project".into());
        }
        out.push("run /reload in Pi to load the changes".into());
        out
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use super::*;
    use crate::{
        harness::{Action, Profile, State},
        integration::{Agent, Command, Hook, McpServer, Skill},
        test_support::temp_dir,
    };

    fn full() -> Integration {
        Integration::new()
            .instructions("Use t.\n")
            .skill(Skill::new("t", "Use t.", "# T\n"))
            .hook(Hook::new(Event::Stop, "t hook {harness} {event}"))
            .hook(
                Hook::new(Event::PreTool, "t hook {harness} {event}")
                    .timeout(Duration::from_secs(5)),
            )
            .mcp_server(McpServer::stdio("t", "t", ["mcp"]))
            .allow_command("t")
            .agent(Agent::new("r", "Reviews.", "Review.\n"))
            .command(Command::new("c", "Checks.", "Check $ARGUMENTS.\n"))
    }

    // sokf-tests: HAR-7_AC-1
    // sokf-tests: HAR-7_AC-3
    // sokf-tests: HAR-7_AC-5
    // sokf-tests: HAR-7_AC-6
    #[test]
    fn renders_every_item_per_scope() {
        let names = |scope| -> Vec<String> {
            let cx = Context::new("t", scope, "/nowhere", None);
            Pi.render(&full(), &cx)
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
                "hooks .pi/extensions",
                "mcp .pi/mcp.json",
                "commands .pi/prompts"
            ]
        );
        assert_eq!(
            names(Scope::User),
            [
                "instructions .pi/agent/AGENTS.md",
                "skills .agents/skills",
                "hooks .pi/agent/extensions",
                "mcp .pi/agent/mcp.json",
                "commands .pi/agent/prompts"
            ]
        );
        assert_eq!(Pi.scopes(), [Scope::Project, Scope::User]);
        let cx = Context::new("t", Scope::Project, "/nowhere", None);
        let p = Profile::new(Pi.render(&full(), &cx).unwrap());
        assert!(p.part("hooks").unwrap().same_content(&Part::files(
            "hooks",
            ".pi/extensions",
            vec![("t.ts".into(), extension("t", &full()))]
        )));
    }

    #[test]
    fn the_extension_carries_the_hooks() {
        let ts = extension("my\ntool", &full());
        assert!(
            ts.starts_with("// Written by my tool harness install"),
            "{ts}"
        );
        assert!(ts.contains("const TOOL: string = \"my\\ntool\";"), "{ts}");
        assert!(
            ts.contains(r#"const HOOKS: Spec[] = [{"event":"pre-tool","command":"t hook pi pre-tool","timeout":5000},{"event":"stop","command":"t hook pi stop"}];"#)
                || ts.contains(r#"const HOOKS: Spec[] = [{"event":"stop","command":"t hook pi stop"},{"event":"pre-tool","command":"t hook pi pre-tool","timeout":5000}];"#),
            "{ts}"
        );
        assert!(!ts.contains("__"), "every placeholder filled: {ts}");
    }

    // sokf-tests: HAR-7_AC-2
    #[test]
    fn the_first_instructions_file_wins() {
        let dir = temp_dir("pi-rule");
        let cx = Context::new("t", Scope::Project, &dir, None);
        assert_eq!(instructions_file(&cx), "AGENTS.md");
        fs::write(dir.join("CLAUDE.md"), "c").unwrap();
        assert_eq!(instructions_file(&cx), "CLAUDE.md");
        fs::write(dir.join("AGENTS.md"), "a").unwrap();
        assert_eq!(instructions_file(&cx), "AGENTS.md");
        fs::write(dir.join("AGENTS.override.md"), "o").unwrap();
        assert_eq!(instructions_file(&cx), "AGENTS.override.md");
        assert_eq!(
            Pi.reads(Item::Instructions, &cx).unwrap(),
            Reads::always(["AGENTS.override.md"])
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    // sokf-tests: HAR-7_AC-4
    #[test]
    fn input_and_answers() {
        let i = Pi
            .parse_hook(
                Event::PreTool,
                r#"{"event":"pre-tool","session_id":"s","transcript_path":"/t","cwd":"/w","tool_name":"bash","tool_input":{"command":"ls"},"continuing":false}"#,
            )
            .unwrap();
        assert_eq!(i.cwd.as_deref(), Some("/w"));
        assert_eq!(
            (i.session_id.as_deref(), i.transcript_path.as_deref()),
            (Some("s"), Some("/t"))
        );
        assert_eq!(i.tool.unwrap().kind, ToolKind::Shell);
        assert!(
            Pi.parse_hook(Event::Stop, r#"{"continuing":true}"#)
                .unwrap()
                .continuing
        );
        for (n, k) in [
            ("grep", ToolKind::Read),
            ("edit", ToolKind::Write),
            ("mcp_x", ToolKind::Mcp),
            ("x", ToolKind::Other),
        ] {
            assert_eq!(tool_kind(n), k);
        }
        let out = |e, a: Answer| Pi.answer(e, &a).map(|o| o.stdout);
        assert_eq!(
            out(Event::Stop, Answer::Allow { stderr: None }).unwrap(),
            r#"{"answer":"allow"}"#
        );
        assert_eq!(
            out(Event::PreTool, Answer::Deny { reason: "r".into() }).unwrap(),
            r#"{"answer":"deny","reason":"r"}"#
        );
        assert_eq!(
            out(Event::Stop, Answer::Continue { reason: "r".into() }).unwrap(),
            r#"{"answer":"continue","reason":"r"}"#
        );
        assert_eq!(
            out(Event::PostTool, Answer::Context { text: "c".into() }).unwrap(),
            r#"{"answer":"context","text":"c"}"#
        );
        // The extension keeps the context of the session start, and adds it
        // to the first prompt.
        assert_eq!(
            out(Event::SessionStart, Answer::Context { text: "c".into() }).unwrap(),
            r#"{"answer":"context","text":"c"}"#
        );
        assert!(out(Event::Stop, Answer::Context { text: "c".into() }).is_err());
        assert!(out(Event::PromptSubmit, Answer::Deny { reason: "r".into() }).is_err());
    }

    // sokf-tests: HAR-7_AC-7
    #[test]
    fn notes_after_writes() {
        let part = |action| PartResult {
            part: "hooks".into(),
            state: State::Absent,
            action,
            path: String::new(),
            by: None,
            in_place: false,
        };
        let cx = Context::new("t", Scope::Project, "/nowhere", None);
        let notes = Pi.notes(&cx, &[part(None)]);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(Pi.notes(&cx, &[part(Some(Action::Created))]).len(), 2);
        assert_eq!(
            Pi.notes(&cx, &[part(Some(Action::Removed))]),
            ["run /reload in Pi to load the changes"]
        );
        let user = Context::new("t", Scope::User, "/nowhere", None);
        assert_eq!(
            Pi.notes(&user, &[part(Some(Action::Created))]),
            ["run /reload in Pi to load the changes"]
        );
    }
}
