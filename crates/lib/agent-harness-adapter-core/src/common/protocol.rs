//! The hook protocol of the Claude family: input fields in `snake_case`, and
//! an answer in JSON with the exit code 0. Claude Code, Codex, Factory
//! Droid, and Qwen Code use it for both. Gemini CLI, Copilot, and Devin read
//! the same input fields with it, and a few fields that differ, but give
//! their answers in other forms.

use serde_json::{Value, json};

use crate::{
    Error, Result,
    hook::{Answer, Event, HookInput, Output, ToolCall, ToolKind},
    jsonc,
};

/// The value of the string field `key` of `raw`, if any.
pub(crate) fn text(raw: &Value, key: &str) -> Option<String> {
    raw.get(key).and_then(Value::as_str).map(str::to_string)
}

/// `text`, sent by a harness or a hook, parsed as JSON. A byte order mark at the
/// start, which a script on Windows can write before its output, is left out,
/// because `serde_json` rejects it. Each escape of half of
/// a surrogate pair, such as `\ud83d`, becomes U+FFFD. JavaScript and Python
/// write such an escape for text that isn't valid Unicode, and `serde_json`
/// rejects it. Without these two steps, the library would deny a tool call that
/// a hook allows, and would miss a hook's answer that denies one.
pub(crate) fn json(text: &str) -> serde_json::Result<Value> {
    let text = jsonc::without_mark(text);
    serde_json::from_str(text).or_else(|_| serde_json::from_str(&without_half_pairs(text)))
}

/// The JSON `text` with U+FFFD for each escape of half of a surrogate pair.
fn without_half_pairs(text: &str) -> String {
    let unit = |s: &str| u16::from_str_radix(s.strip_prefix("\\u")?.get(..4)?, 16).ok();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        let (before, escape) = rest.split_at(at);
        out.push_str(before);
        let next = escape.get(6..).and_then(unit);
        let len = match (unit(escape), next) {
            (Some(0xD800..=0xDBFF), Some(0xDC00..=0xDFFF)) => 12,
            (Some(0xD800..=0xDFFF), _) => {
                out.push(char::REPLACEMENT_CHARACTER);
                rest = &escape[6..];
                continue;
            }
            // The backslash and the character that it escapes, which can be
            // another backslash.
            _ => escape.chars().take(2).map(char::len_utf8).sum(),
        };
        out.push_str(&escape[..len]);
        rest = &escape[len..];
    }
    out.push_str(rest);
    out
}

/// `text` parsed as a JSON object. JSON of any other type is an error, because a
/// hook that got an empty object instead would have no tool call to check.
pub(crate) fn raw_object(text: &str) -> serde_json::Result<Value> {
    let raw = json(text)?;
    if raw.is_object() {
        Ok(raw)
    } else {
        Err(serde::de::Error::custom("expected a JSON object"))
    }
}

/// `text` read as the input of the Claude family, from the fields
/// `session_id`, `transcript_path`, `cwd`, `prompt`, `tool_name`,
/// `tool_input`, `tool_response`, `source`, `stop_hook_active`, `agent_id`,
/// and `agent_type`, with the last message from the field
/// `last_message_key`.
pub(crate) fn parse(
    harness: &str,
    event: Event,
    text: &str,
    kind: fn(&str) -> ToolKind,
    last_message_key: &str,
) -> serde_json::Result<HookInput> {
    let raw = raw_object(text)?;
    let mut input = HookInput::new(harness, event, raw.clone());
    input.session_id = self::text(&raw, "session_id");
    input.transcript_path = self::text(&raw, "transcript_path");
    input.cwd = self::text(&raw, "cwd");
    input.prompt = self::text(&raw, "prompt");
    input.tool = self::text(&raw, "tool_name").map(|name| {
        let k = kind(&name);
        ToolCall::new(
            name,
            k,
            raw.get("tool_input").cloned().unwrap_or(Value::Null),
        )
    });
    input.tool_output = raw.get("tool_response").cloned();
    input.source = self::text(&raw, "source");
    input.continuing = raw
        .get("stop_hook_active")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    input.last_message = self::text(&raw, last_message_key);
    input.agent_id = self::text(&raw, "agent_id");
    input.agent_type = self::text(&raw, "agent_type");
    Ok(input)
}

/// The error for an answer that the harness can't give at an event.
pub(crate) fn unsupported(harness: &str, event: Event, answer: &Answer) -> Error {
    Error::Unsupported {
        harness: harness.to_string(),
        what: format!("answer {} at {event}", answer.as_str()),
    }
}

/// `answer` in Claude Code's form, in which `name` is the harness's name for
/// `event`. When the harness lacks the event, so that `name` is `None`, every
/// answer but an allow is unsupported.
pub(crate) fn answer(
    harness: &str,
    event: Event,
    name: Option<&str>,
    answer: &Answer,
) -> Result<Output> {
    let Some(name) = name else {
        return match answer {
            Answer::Allow { stderr } => Ok(Output::json(json!({})).stderr(stderr.clone())),
            _ => Err(unsupported(harness, event, answer)),
        };
    };
    let context = |text: &str| {
        Output::json(json!({
            "hookSpecificOutput": { "hookEventName": name, "additionalContext": text }
        }))
    };
    Ok(match (answer, event) {
        (Answer::Allow { stderr }, _) => Output::json(json!({})).stderr(stderr.clone()),
        (Answer::Deny { reason }, Event::PreTool) => Output::json(json!({
            "hookSpecificOutput": {
                "hookEventName": name,
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        })),
        (Answer::Deny { reason }, Event::PromptSubmit)
        | (Answer::Continue { reason }, Event::Stop | Event::SubagentStop) => {
            Output::json(json!({ "decision": "block", "reason": reason }))
        }
        (
            Answer::Context { text },
            Event::SessionStart | Event::SubagentStart | Event::PromptSubmit | Event::PostTool,
        ) => context(text),
        _ => return Err(unsupported(harness, event, answer)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(name: &str) -> ToolKind {
        if name == "Bash" {
            ToolKind::Shell
        } else {
            ToolKind::Other
        }
    }

    #[test]
    fn claude_family_input() {
        let i = parse(
            "claude",
            Event::PreTool,
            r#"{"session_id":"s","cwd":"/p","transcript_path":"/t","tool_name":"Bash","tool_input":{"command":"ls"},"other":1}"#,
            kind,
            "last_assistant_message",
        )
        .unwrap();
        assert_eq!(i.harness, "claude");
        assert_eq!(i.event, Some(Event::PreTool));
        assert_eq!(i.session_id.as_deref(), Some("s"));
        assert_eq!(i.cwd.as_deref(), Some("/p"));
        assert_eq!(i.transcript_path.as_deref(), Some("/t"));
        let tool = i.tool.unwrap();
        assert_eq!((tool.name.as_str(), tool.kind), ("Bash", ToolKind::Shell));
        assert_eq!(tool.input, json!({"command": "ls"}));
        assert_eq!(i.raw["other"], 1);
        let i = parse(
            "claude",
            Event::Stop,
            r#"{"stop_hook_active":true,"last_assistant_message":"done","source":"clear","prompt":"p","tool_response":"r"}"#,
            kind,
            "last_assistant_message",
        )
        .unwrap();
        assert!(i.continuing);
        assert_eq!(i.last_message.as_deref(), Some("done"));
        assert_eq!(i.source.as_deref(), Some("clear"));
        assert_eq!(i.prompt.as_deref(), Some("p"));
        assert_eq!(i.tool_output, Some(json!("r")));
        let i = parse(
            "claude",
            Event::SubagentStop,
            r#"{"agent_id":"a1","agent_type":"Explore","stop_hook_active":true}"#,
            kind,
            "last_assistant_message",
        )
        .unwrap();
        assert_eq!(i.agent_id.as_deref(), Some("a1"));
        assert_eq!(i.agent_type.as_deref(), Some("Explore"));
        assert!(i.continuing);
        assert!(parse("c", Event::Stop, "nope", kind, "x").is_err());
        let e = parse("c", Event::Stop, "[]", kind, "x").unwrap_err();
        assert_eq!(e.to_string(), "expected a JSON object");
    }

    #[test]
    fn half_of_a_surrogate_pair_becomes_a_replacement_character() {
        for (text, want) in [
            (r#"["rm \ud83d"]"#, json!(["rm \u{FFFD}"])),
            (
                r#"["\uDE00\ud83d\ud83d\ude00é\n"]"#,
                json!(["\u{FFFD}\u{FFFD}😀é\n"]),
            ),
            (
                r#"{"\ud83dx": "\\ud83d\\\ud83d"}"#,
                json!({"\u{FFFD}x": "\\ud83d\\\u{FFFD}"}),
            ),
        ] {
            assert_eq!(json(text).unwrap(), want, "{text}");
        }
        for text in ["nope", r#"["\ud83d"#, r#"["\ud83"]"#, r#"["\"#, r#"["\é"]"#] {
            assert!(json(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_harness_without_the_event_only_allows() {
        let allow = Answer::Allow { stderr: None };
        assert_eq!(
            answer("gemini", Event::SubagentStart, None, &allow)
                .unwrap()
                .stdout,
            "{}"
        );
        let context = Answer::Context { text: "x".into() };
        assert!(answer("gemini", Event::SubagentStart, None, &context).is_err());
    }
}
