//! A hook's input, the same for every harness.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    harness::Harness,
    hook::{Event, ToolCall},
};

// sokf:begin hook-input
/// What a harness sends a hook command, parsed by that harness into one
/// shape. Every field is optional, and `raw` contains the whole JSON, with
/// the fields that the shape lacks.
///
/// As JSON, the input leaves out each absent value. It also leaves out
/// `continuing` when it is false, and `raw` when it is null.
// sokf-implements: KIT-11_AC-3
// sokf-implements: AHA-2_AC-1
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct HookInput {
    /// The harness that ran the hook, such as `claude`.
    pub harness: String,
    /// The event, when it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<Event>,
    /// The id of the session or of the conversation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The working directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The folder of the project in which the plugin that ran the hook is
    /// installed, from a plugin of the library for OpenCode or Kilo Code. The
    /// agent can run the plugins of several projects in one session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// The session transcript's path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcript_path: Option<String>,
    /// At prompt submit, the user's prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// At pre tool and at post tool, the tool call.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<ToolCall>,
    /// At post tool, the tool's output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_output: Option<Value>,
    /// What started the session, such as `startup`, `resume`, or `clear`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Whether the agent, or at a sub-agent's stop the sub-agent, is already
    /// continuing because a stop hook asked it to, from Claude Code's
    /// `stop_hook_active`, or from Cursor's `loop_count` when it is above 0.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub continuing: bool,
    /// At stop, the agent's last message, and at a sub-agent's stop, the
    /// sub-agent's last message, when the harness sends it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_message: Option<String>,
    /// At a sub-agent's start and stop, the sub-agent's id, which stays the
    /// same when the sub-agent resumes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// At a sub-agent's start and stop, the sub-agent's type, such as
    /// `Explore`. The harness's own agents can give an empty type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    /// The JSON as the harness sent it.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub raw: Value,
}
// sokf:end hook-input

impl HookInput {
    /// `text` parsed by `harness` for `event`. For input that isn't JSON,
    /// the function returns an error, which the caller handles, such as with
    /// `unwrap_or_default()`.
    pub fn parse(harness: &dyn Harness, event: Event, text: &str) -> serde_json::Result<Self> {
        harness.parse_hook(event, text)
    }

    /// An input of `harness` for `event` that contains `raw`, with every
    /// other field empty, for a harness's parser to fill.
    pub fn new(harness: impl Into<String>, event: Event, raw: Value) -> Self {
        HookInput {
            harness: harness.into(),
            event: Some(event),
            raw,
            ..HookInput::default()
        }
    }
}
