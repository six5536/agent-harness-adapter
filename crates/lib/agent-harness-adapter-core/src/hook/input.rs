//! A hook's input, the same for every harness.

use std::{fmt::Display, io::Read};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    harness::Harness,
    hook::{Answer, Event, ToolCall},
    jsonc,
};

/// What a harness sends a hook command, parsed by that harness into one
/// shape. Every field is optional, and `raw` contains the whole JSON, with
/// the fields that the shape lacks.
///
/// As JSON, the input leaves out each absent value. It also leaves out
/// `continuing` when it is false, and `raw` when it is null.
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
    /// Why the input, or the part of it with the tool call's arguments,
    /// doesn't parse, when it doesn't. A hook can't check what the other
    /// fields then lack ([`HookInput::denial`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parse_error: Option<String>,
    /// The JSON as the harness sent it.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub raw: Value,
}

impl HookInput {
    /// What `harness` sent for `event`, read from `input`, such as the
    /// process's stdin, to its end. Each sequence of bytes that isn't UTF-8
    /// becomes U+FFFD, so that the hook can check the rest of the tool call. The
    /// function never fails: for an input that can't be read or doesn't parse,
    /// `parse_error` gives the cause, and every other field except the harness
    /// and the event is empty. An input that is empty or contains only white
    /// space has no `parse_error`, because it contains no tool call to check,
    /// and a user who runs a hook by hand often gives no input.
    pub fn read(harness: &dyn Harness, event: Event, mut input: impl Read) -> Self {
        let mut bytes = Vec::new();
        if let Err(e) = input.read_to_end(&mut bytes) {
            return Self::unreadable(harness, event, e);
        }
        let text = String::from_utf8_lossy(&bytes);
        if jsonc::without_mark(&text).trim().is_empty() {
            return Self::new(harness.id(), event, Value::Null);
        }
        Self::parse(harness, event, &text).unwrap_or_else(|e| Self::unreadable(harness, event, e))
    }

    fn unreadable(harness: &dyn Harness, event: Event, cause: impl Display) -> Self {
        HookInput {
            parse_error: Some(cause.to_string()),
            ..Self::new(harness.id(), event, Value::Null)
        }
    }

    /// The answer that a hook gives without checking anything: a denial with
    /// the cause, when the input has a `parse_error` and `harness` lets a hook
    /// deny at the input's event. A guard that can't read a tool call can't
    /// check it, so allowing the call would let it past the guard. Don't ask for
    /// a denial in a background hook, which can't block anything.
    pub fn denial(&self, harness: &dyn Harness) -> Option<Answer> {
        let (cause, event) = (self.parse_error.as_ref()?, self.event?);
        let what = match event {
            Event::PromptSubmit => "prompt",
            _ => "tool call",
        };
        let deny = Answer::Deny {
            reason: format!(
                "agent-harness-adapter blocked this {what}, because it can't parse the hook's \
                 input: {cause}"
            ),
        };
        harness.answer(event, &deny).is_ok().then_some(deny)
    }

    /// `text` parsed by `harness` for `event`. A byte order mark at the start
    /// changes nothing for a built-in harness. For input that isn't JSON,
    /// the function returns an error. Don't replace the error with an empty
    /// input, because a hook that denies a command then allows the call. A hook
    /// command uses [`HookInput::read`] instead.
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

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::harness;

    #[test]
    fn a_failed_read_is_an_input_that_does_not_parse() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("broken pipe"))
            }
        }
        let claude = harness::find("claude").unwrap();
        // The text before the failure can lack the tool call.
        let input = HookInput::read(claude.as_ref(), Event::PreTool, b"{}".chain(Broken));
        assert_eq!(input.parse_error.as_deref(), Some("broken pipe"));
        let reason = match input.denial(claude.as_ref()) {
            Some(Answer::Deny { reason }) => reason,
            other => panic!("{other:?}"),
        };
        assert!(reason.ends_with("input: broken pipe"), "{reason}");
    }

    #[test]
    fn only_an_input_that_does_not_parse_is_denied() {
        let claude = harness::find("claude").unwrap();
        for (text, event, denied) in [
            ("nope", Event::PreTool, true),
            ("nope", Event::PromptSubmit, true),
            ("nope", Event::Stop, false),
            ("{}", Event::PreTool, false),
            (" \r\n", Event::PreTool, false),
            ("", Event::PreTool, false),
            ("\u{feff}", Event::PreTool, false),
            ("\u{feff}{}", Event::PreTool, false),
            ("\u{feff}nope", Event::PreTool, true),
        ] {
            let input = HookInput::read(claude.as_ref(), event, text.as_bytes());
            let denial = input.denial(claude.as_ref());
            assert_eq!(denial.is_some(), denied, "{text:?} {event}");
        }
    }
}
