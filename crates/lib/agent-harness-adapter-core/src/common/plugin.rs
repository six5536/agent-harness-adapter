//! The rendering shared by OpenCode and its fork Kilo Code: the generated
//! plugin that runs the tool's hooks, the MCP entries, the tool names, the
//! choice of the instructions file, and the location of each item, from the
//! agent's own paths.

use serde_json::{Value, json};

use crate::{
    common::{extension, parts},
    harness::{Context, MergeOp, Part, Reads, Scope},
    hook::{Event, ToolKind},
    integration::{Command, Integration, Item, McpServer, Transport},
};

// sokf:begin layout
/// An agent of the OpenCode family: its id, its names, and its paths.
pub(crate) struct Layout {
    /// The harness id.
    pub(crate) harness: &'static str,
    /// The agent's name, as it appears in the plugin's comments.
    pub(crate) agent: &'static str,
    /// The package of the plugin's types.
    pub(crate) types: &'static str,
    /// The directory of the agent's own files in the project.
    pub(crate) project_dir: &'static str,
    /// The directory of the agent's own files under the home directory.
    pub(crate) user_dir: &'static str,
    /// The configuration file for the agent's MCP servers and permissions,
    /// relative to the project's root, or to `user_dir` at the user scope.
    pub(crate) config: &'static str,
    /// The other configuration files read by the agent, relative to the same
    /// directory as `config`.
    pub(crate) also_config: &'static [&'static str],
}
// sokf:end layout

impl Layout {
    fn dir(&self, scope: Scope) -> &'static str {
        match scope {
            Scope::User => self.user_dir,
            _ => self.project_dir,
        }
    }

    fn config(&self, scope: Scope, name: &str) -> String {
        match scope {
            Scope::User => format!("{}/{name}", self.user_dir),
            _ => name.to_string(),
        }
    }

    /// The location of `item` at the scope of `cx`.
    pub(crate) fn location(&self, item: Item, cx: &Context) -> String {
        let dir = self.dir(cx.scope);
        match item {
            Item::Instructions => instructions_file(cx, self.user_dir),
            Item::Skills => ".agents/skills".into(),
            Item::Hooks => format!("{dir}/plugins"),
            Item::Mcp | Item::Permissions => self.config(cx.scope, self.config),
            Item::Agents => format!("{dir}/agents"),
            Item::Commands => format!("{dir}/commands"),
        }
    }

    /// The parts of every item of the integration: the instructions region,
    /// the skills, the plugin, the MCP entries and the `permission.bash`
    /// patterns in the configuration file, the agents as subagents
    /// (`mode: subagent`), and the commands. The `permission.bash`
    /// patterns are the allowed commands that aren't denied, then the denied
    /// commands. Each write moves the denied commands after every other
    /// pattern, because the agents apply the last pattern that matches. The
    /// permissions have no part when the integration neither allows nor
    /// denies a command. The allowed MCP tools are left out, because how the
    /// agents match them is unconfirmed.
    pub(crate) fn render(&self, integration: &Integration, cx: &Context) -> Vec<Part> {
        let mut out = Vec::new();
        for item in integration.items() {
            let at = self.location(item, cx);
            out.push(match item {
                Item::Instructions => {
                    parts::instructions(&at, integration.instructions_block().unwrap_or_default())
                }
                Item::Skills => parts::skills(&at, integration),
                Item::Hooks => Part::files(
                    item.as_str(),
                    at,
                    vec![(
                        format!("{}.ts", cx.tool),
                        plugin(self.harness, self.agent, self.types, &cx.tool, integration),
                    )],
                ),
                Item::Mcp => parts::mcp(&at, "mcp", integration, mcp_entry),
                Item::Permissions
                    if integration.allowed_commands().is_empty()
                        && integration.denied_commands().is_empty() =>
                {
                    continue;
                }
                Item::Permissions => {
                    let denied = integration.denied_commands();
                    Part::merge(
                        item.as_str(),
                        at,
                        integration
                            .allowed_commands()
                            .iter()
                            .filter(|p| !denied.contains(p))
                            .map(|p| {
                                MergeOp::object_member(
                                    ["permission", "bash"],
                                    bash_pattern(p),
                                    "allow",
                                )
                            })
                            .chain(denied.iter().map(|p| {
                                MergeOp::last_member(
                                    ["permission", "bash"],
                                    bash_pattern(p),
                                    "deny",
                                )
                            }))
                            .collect(),
                    )
                }
                Item::Agents => parts::agents(&at, ".md", integration, |a| {
                    a.to_markdown(&[("mode", "subagent")])
                }),
                Item::Commands => parts::commands(&at, ".md", integration, Command::to_markdown),
            });
        }
        out
    }

    /// The locations read by the agent for `item`: the item's location,
    /// and also `.claude/skills` and the `skills` directory of the agent's
    /// own files for the skills, and every configuration file for the MCP
    /// servers and the permissions.
    pub(crate) fn reads(&self, item: Item, cx: &Context) -> Reads {
        match item {
            Item::Skills => Reads::always([
                ".agents/skills".to_string(),
                ".claude/skills".to_string(),
                format!("{}/skills", self.dir(cx.scope)),
            ]),
            Item::Mcp | Item::Permissions => Reads::always(
                std::iter::once(self.config)
                    .chain(self.also_config.iter().copied())
                    .map(|n| self.config(cx.scope, n)),
            ),
            _ => Reads::always([self.location(item, cx)]),
        }
    }
}

const TEMPLATE: &str = include_str!("plugin.ts");

/// The events run by the plugin: every event but the session end and a
/// sub-agent's start and stop.
pub(crate) const EVENTS: [Event; 6] = [
    Event::SessionStart,
    Event::PromptSubmit,
    Event::PreTool,
    Event::PostTool,
    Event::Stop,
    Event::PreCompact,
];

/// The plugin that runs the integration's hooks in `harness`, with `agent`,
/// the harness's display name, in its comments, and its types from the
/// package `types`.
pub(crate) fn plugin(
    harness: &str,
    agent: &str,
    types: &str,
    tool: &str,
    integration: &Integration,
) -> String {
    extension::fill(TEMPLATE, harness, &EVENTS, tool, integration)
        .replace("__AGENT__", agent)
        .replace("__PLUGIN_TYPES__", types)
}

/// The instructions file: the first of `AGENTS.md` and `CLAUDE.md` that
/// exists, or of `<user_dir>/AGENTS.md` and `.claude/CLAUDE.md` at the user
/// scope, else the first of the two. The agent loads only that file.
pub(crate) fn instructions_file(cx: &Context, user_dir: &str) -> String {
    let names = match cx.scope {
        Scope::User => [format!("{user_dir}/AGENTS.md"), ".claude/CLAUDE.md".into()],
        _ => ["AGENTS.md".into(), "CLAUDE.md".into()],
    };
    names
        .iter()
        .find(|p| cx.is_file(p))
        .unwrap_or(&names[0])
        .clone()
}

/// The `mcp` entry of `server`: `{type: "local", command: [command,
/// ...args], environment?}` for a server on standard input and output, or
/// `{type: "remote", url, headers?}` for a server over HTTP.
pub(crate) fn mcp_entry(server: &McpServer) -> Value {
    let pairs = |kv: &[(String, String)]| -> Value {
        Value::Object(
            kv.iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect(),
        )
    };
    match server.transport() {
        Transport::Stdio { command, args, env } => {
            let mut v = json!({
                "type": "local",
                "command": std::iter::once(command).chain(args).collect::<Vec<_>>(),
            });
            if !env.is_empty() {
                v["environment"] = pairs(env);
            }
            v
        }
        Transport::Http { url, headers } => {
            let mut v = json!({ "type": "remote", "url": url });
            if !headers.is_empty() {
                v["headers"] = pairs(headers);
            }
            v
        }
    }
}

/// The kind of one of the agents' tools, from its name. An MCP tool, named
/// `<server>_<tool>`, is `Other`, because its name can't be told from the
/// names of the agents' own tools.
pub(crate) fn tool_kind(name: &str) -> ToolKind {
    match name {
        "bash" => ToolKind::Shell,
        "read" | "glob" | "grep" | "list" => ToolKind::Read,
        "edit" | "write" | "apply_patch" => ToolKind::Write,
        _ => ToolKind::Other,
    }
}

/// Claude Code's name for a tool of the OpenCode family (`HAR-15_AC-2`), or
/// `None` for a tool with no Claude Code name.
// sokf-implements: HAR-15_AC-2
pub(crate) fn claude_name(name: &str) -> Option<&'static str> {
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

/// A command prefix as a `permission.bash` pattern.
fn bash_pattern(prefix: &str) -> String {
    format!("{prefix} *")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_entries() {
        assert_eq!(
            mcp_entry(&McpServer::stdio("t", "t", ["mcp"]).env("K", "v")),
            json!({ "type": "local", "command": ["t", "mcp"], "environment": { "K": "v" } })
        );
        assert_eq!(
            mcp_entry(&McpServer::http("w", "https://w.example").header("H", "h")),
            json!({ "type": "remote", "url": "https://w.example", "headers": { "H": "h" } })
        );
        assert_eq!(
            mcp_entry(&McpServer::http("w", "https://w.example")),
            json!({ "type": "remote", "url": "https://w.example" })
        );
    }

    #[test]
    fn tool_kinds() {
        for (n, k) in [
            ("bash", ToolKind::Shell),
            ("grep", ToolKind::Read),
            ("apply_patch", ToolKind::Write),
            ("t_run", ToolKind::Other),
        ] {
            assert_eq!(tool_kind(n), k);
        }
    }

    #[test]
    fn the_plugin_names_its_agent() {
        let ts = plugin(
            "kilo",
            "Kilo Code",
            "@kilocode/plugin",
            "t",
            &Integration::new(),
        );
        assert!(ts.contains("import type { Plugin } from \"@kilocode/plugin\";"));
        assert!(ts.contains("on Kilo Code's events"));
        assert!(!ts.contains("__"), "every placeholder filled: {ts}");
    }
}
