//! Hook events and tool calls, the same for every harness.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Error;

// sokf:begin event
/// A hook event. Each harness installs a hook for the event under the
/// harness's own name for it, and installs none for an event that the
/// harness lacks.
// sokf-implements: KIT-11_AC-1
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Event {
    /// A session starts or resumes.
    SessionStart,
    /// A session ends.
    SessionEnd,
    /// The user submits a prompt.
    PromptSubmit,
    /// Before a tool runs.
    PreTool,
    /// After a tool has run.
    PostTool,
    /// The agent is about to stop.
    Stop,
    /// Before the context is compacted.
    PreCompact,
    /// A sub-agent starts or resumes.
    SubagentStart,
    /// A sub-agent is about to stop.
    SubagentStop,
}
// sokf:end event

impl Event {
    /// Every event, in the order listed here.
    pub const ALL: [Event; 9] = [
        Event::SessionStart,
        Event::SessionEnd,
        Event::PromptSubmit,
        Event::PreTool,
        Event::PostTool,
        Event::Stop,
        Event::PreCompact,
        Event::SubagentStart,
        Event::SubagentStop,
    ];

    /// The event's name, such as `pre-tool`, which replaces `{event}` in a
    /// hook command.
    pub fn as_str(self) -> &'static str {
        match self {
            Event::SessionStart => "session-start",
            Event::SessionEnd => "session-end",
            Event::PromptSubmit => "prompt-submit",
            Event::PreTool => "pre-tool",
            Event::PostTool => "post-tool",
            Event::Stop => "stop",
            Event::PreCompact => "pre-compact",
            Event::SubagentStart => "subagent-start",
            Event::SubagentStop => "subagent-stop",
        }
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Event {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Error> {
        Event::ALL
            .into_iter()
            .find(|e| e.as_str() == s)
            .ok_or_else(|| Error::UnknownEvent {
                name: s.to_string(),
            })
    }
}

// sokf:begin tool-call
/// What a tool call does, found from the harness's name for the tool.
// sokf-implements: KIT-11_AC-6
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ToolKind {
    /// Runs a shell command.
    Shell,
    /// Reads or searches files.
    Read,
    /// Creates or edits a file.
    Write,
    /// Calls an MCP server's tool.
    Mcp,
    /// Anything else.
    Other,
}

impl ToolKind {
    /// The kind's name, such as `shell`, as the JSON and the `--tools`
    /// option give it.
    pub fn as_str(self) -> &'static str {
        match self {
            ToolKind::Shell => "shell",
            ToolKind::Read => "read",
            ToolKind::Write => "write",
            ToolKind::Mcp => "mcp",
            ToolKind::Other => "other",
        }
    }
}

/// The tool call that a hook is about.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ToolCall {
    /// The harness's name for the tool, such as `Bash`.
    pub name: String,
    /// What the call does.
    pub kind: ToolKind,
    /// The call's input, as the harness gives it.
    #[serde(default)]
    pub input: Value,
}
// sokf:end tool-call

impl ToolCall {
    /// A tool call with the given name, kind, and input.
    pub fn new(name: impl Into<String>, kind: ToolKind, input: Value) -> Self {
        ToolCall {
            name: name.into(),
            kind,
            input,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_kinds_print_as_their_json() {
        for k in [
            ToolKind::Shell,
            ToolKind::Read,
            ToolKind::Write,
            ToolKind::Mcp,
            ToolKind::Other,
        ] {
            assert_eq!(
                serde_json::to_value(k).unwrap(),
                serde_json::json!(k.as_str())
            );
        }
    }

    #[test]
    fn events_parse_and_print() {
        for e in Event::ALL {
            assert_eq!(e.as_str().parse::<Event>().unwrap(), e);
            assert_eq!(e.to_string(), e.as_str());
            assert_eq!(
                serde_json::to_value(e).unwrap(),
                serde_json::json!(e.as_str())
            );
        }
        assert_eq!(
            "nope".parse::<Event>().unwrap_err().to_string(),
            "no hook event named `nope`"
        );
        assert_eq!(
            serde_json::to_value(ToolKind::Shell).unwrap(),
            serde_json::json!("shell")
        );
        let c = ToolCall::new("Bash", ToolKind::Shell, serde_json::json!({}));
        assert_eq!(c.name, "Bash");
    }
}
