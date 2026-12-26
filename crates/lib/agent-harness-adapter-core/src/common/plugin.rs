//! The rendering shared by OpenCode and Kilo Code, a fork of OpenCode 1, from
//! each agent's own paths and plugin template: the generated plugin that runs
//! the tool's hooks, the MCP entries, the choice of the instructions file, the
//! reference to the instructions' source, and the location of each item.

use serde_json::{Value, json};

use crate::{
    common::{extension, parts},
    harness::{ArrayRules, Context, Lists, MergeOp, Part, Reads, Scope},
    hook::Event,
    integration::{Command, Integration, Item, McpServer, Transport},
};

// sokf:begin layout
/// An agent of the OpenCode family: its id, its plugin, and its paths.
pub(crate) struct Layout {
    /// The harness id.
    pub(crate) harness: &'static str,
    /// The template of the plugin that runs the tool's hooks, filled by
    /// `extension::fill`.
    pub(crate) template: &'static str,
    /// The directory of the agent's own files in the project.
    pub(crate) project_dir: &'static str,
    /// The directory of the agent's own files under the home directory.
    pub(crate) user_dir: &'static str,
    /// The configuration file for the agent's MCP servers, its permissions,
    /// and the reference to the instructions' source, relative to the
    /// project's root, or to `user_dir` at the user scope.
    pub(crate) config: &'static str,
    /// The other configuration files read by the agent, relative to the same
    /// directory as `config`.
    pub(crate) also_config: &'static [&'static str],
    /// The settings files that the agent reads in `user_dir`, in the order in
    /// which it reads them.
    pub(crate) user_config: &'static [&'static str],
    /// Whether the agent merges its settings files by key. Another agent reads
    /// the rules of each file after those of the file before it.
    pub(crate) merges_files: bool,
    /// Where the configuration file has the permission rules for a shell
    /// command.
    pub(crate) rules: Lists,
    /// Where the configuration file has the policies, which the agent applies
    /// after every permission rule, or `None` for an agent without policies.
    pub(crate) policies: Option<ArrayRules>,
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
            // The first file that exists, or else the first one. An
            // `AGENTS.md` that another harness of the run creates counts as
            // existing.
            Item::Instructions => {
                let names = self.instructions_files(cx.scope);
                cx.first_file(&names, &names[0])
            }
            Item::Skills => ".agents/skills".into(),
            Item::Hooks => format!("{dir}/plugins"),
            Item::Mcp | Item::Permissions => self.config(cx.scope, self.config),
            Item::Agents => format!("{dir}/agents"),
            Item::Commands => format!("{dir}/commands"),
        }
    }

    /// The names of the instructions files that the agent can load by itself,
    /// in the order in which it looks for them. It loads only the first that
    /// exists.
    // sokf-implements: HAR-10_AC-2
    // sokf-implements: HAR-12_AC-2
    pub(crate) fn instructions_files(&self, scope: Scope) -> [String; 2] {
        match scope {
            Scope::User => [
                format!("{}/AGENTS.md", self.user_dir),
                ".claude/CLAUDE.md".into(),
            ],
            _ => ["AGENTS.md".into(), "CLAUDE.md".into()],
        }
    }

    /// The reference to the instructions' source: the source's path as an
    /// entry of the array `instructions` in the configuration file, relative
    /// to the project's root, or starting with `~/` at the user scope. The
    /// result is `None` in these cases:
    ///
    /// - The instructions have no source under the root.
    /// - The source is one of the files that the agent can load by itself,
    ///   whichever of these files exist. Otherwise, the choice would change
    ///   when a tool creates `AGENTS.md`.
    /// - The source's path contains a character of a glob pattern, because
    ///   the agent reads each entry as such a pattern.
    // sokf-implements: HAR-14_AC-7
    // sokf-implements: HAR-14_AC-8
    // sokf-implements: HAR-14_AC-9
    fn reference(&self, integration: &Integration, cx: &Context) -> Option<Part> {
        let item = Item::Instructions;
        let source = cx.relative(&integration.source(item)?.path)?;
        let names = self.instructions_files(cx.scope);
        if names.iter().any(|n| cx.location(n) == source) || source.contains(GLOB) {
            return None;
        }
        let entry = match cx.scope {
            Scope::User => format!("~/{source}"),
            _ => source,
        };
        let entry = MergeOp::array_entry(["instructions"], entry);
        let at = self.config(cx.scope, self.config);
        Some(Part::merge(item.as_str(), at, vec![entry]).reference())
    }

    /// The parts of every item of the integration: the instructions, the
    /// skills, the plugin, the MCP entries and the command rules in the
    /// configuration file, the agents as subagents (`mode: subagent`), and the
    /// commands. The instructions are the reference to their source, or else a
    /// region. The permissions have no part when the integration neither
    /// allows nor denies a command. The allowed MCP tools are left out, because
    /// how the agents match them is unconfirmed.
    pub(crate) fn render(&self, integration: &Integration, cx: &Context) -> Vec<Part> {
        let mut out = Vec::new();
        for item in integration.items() {
            let at = self.location(item, cx);
            out.push(match item {
                Item::Instructions => self.reference(integration, cx).unwrap_or_else(|| {
                    parts::instructions(&at, integration.instructions_block().unwrap_or_default())
                }),
                Item::Skills => parts::skills(&at, integration),
                Item::Hooks => Part::files(
                    item.as_str(),
                    at,
                    vec![(
                        format!("{}.ts", cx.tool),
                        self.plugin(&cx.tool, integration),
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
                    Part::merge(item.as_str(), at, self.command_rules(integration))
                }
                Item::Agents => parts::agents(&at, ".md", integration, |a| {
                    a.to_markdown(&[("mode", "subagent")])
                }),
                Item::Commands => parts::commands(&at, ".md", integration, Command::to_markdown),
            });
        }
        out
    }

    /// The plugin that runs the integration's hooks in the agent.
    pub(crate) fn plugin(&self, tool: &str, integration: &Integration) -> String {
        extension::fill(self.template, self.harness, &EVENTS, tool, integration)
    }

    /// The locations read by the agent for `item`: the item's location, and
    /// also `.claude/skills` and the `skills` directory of the agent's own
    /// files for the skills, and every configuration file for the MCP servers
    /// and the permissions. For the instructions, the location is the file that
    /// the agent loads by itself, even when their part is a reference.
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

/// The characters that the agents can read as part of a glob pattern.
const GLOB: [char; 10] = ['*', '?', '[', ']', '{', '}', '!', '(', ')', '\\'];

/// The events run by the plugins: every event but the session end and a
/// sub-agent's start and stop.
pub(crate) const EVENTS: [Event; 6] = [
    Event::SessionStart,
    Event::PromptSubmit,
    Event::PreTool,
    Event::PostTool,
    Event::Stop,
    Event::PreCompact,
];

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
}
