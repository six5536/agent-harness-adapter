//! The hook contract: Claude Code's hook protocol, used in every
//! harness. A hook reads Claude Code's input JSON on stdin, with each tool
//! call under Claude Code's name for the tool, and with `harness`,
//! `tool_kind`, and `parse_error` added. The hook answers through its exit code, stdout,
//! and stderr, which the library reads as Claude Code reads them.
//! `agent-harness-adapter hook` and the bindings use the contract, so that a
//! hook in any language sees one format.

use serde_json::{Map, Value};

use crate::{
    Result,
    common::protocol,
    harness::Harness,
    hook::{Answer, Event, HookInput},
};

/// Claude Code's name for `event`, as `hook_event_name` and a hooks file
/// give it.
pub fn event_name(event: Event) -> &'static str {
    match event {
        Event::SessionStart => "SessionStart",
        Event::SessionEnd => "SessionEnd",
        Event::PromptSubmit => "UserPromptSubmit",
        Event::PreTool => "PreToolUse",
        Event::PostTool => "PostToolUse",
        Event::Stop => "Stop",
        Event::PreCompact => "PreCompact",
        Event::SubagentStart => "SubagentStart",
        Event::SubagentStop => "SubagentStop",
    }
}

/// The event whose name in Claude Code is `name`, or `None` for any other
/// name.
pub fn event_from_name(name: &str) -> Option<Event> {
    Event::ALL.into_iter().find(|e| event_name(*e) == name)
}

/// `input`, which `harness` parsed, as the contract's input. The input's
/// own `harness` replaces `harness` when the two differ and the library
/// knows the input's harness. For Claude Code, when its raw input is a JSON
/// object, the result is that object. Otherwise, the result is Claude Code's
/// fields built from the parsed input, without the absent values. The
/// function adds `harness` to the result, `tool_kind` when the input has
/// a tool call, and `parse_error` when the input has one.
pub fn input_json(harness: &dyn Harness, input: &HookInput) -> Value {
    // The harness that parsed the input replaces `harness`, because the
    // Cursor CLI runs Claude Code's hooks with Cursor's own input, which
    // Claude Code's parser passes to Cursor's parser.
    let found = (input.harness != harness.id())
        .then(|| crate::harness::find(&input.harness))
        .flatten();
    let harness = found.as_deref().unwrap_or(harness);
    let mut out = match (&input.raw, harness.id()) {
        (Value::Object(raw), "claude") => raw.clone(),
        _ => built(harness, input),
    };
    out.insert("harness".into(), harness.id().into());
    if let Some(tool) = &input.tool {
        out.insert("tool_kind".into(), tool.kind.as_str().into());
    }
    if let Some(cause) = &input.parse_error {
        out.insert("parse_error".into(), cause.as_str().into());
    }
    Value::Object(out)
}

/// Claude Code's input fields from `input`.
fn built(harness: &dyn Harness, input: &HookInput) -> Map<String, Value> {
    let mut out = Map::new();
    let mut put = |k: &str, v: Option<Value>| {
        if let Some(v) = v {
            out.insert(k.into(), v);
        }
    };
    let text = |s: &Option<String>| s.clone().map(Value::String);
    put("hook_event_name", input.event.map(|e| event_name(e).into()));
    put("session_id", text(&input.session_id));
    put("transcript_path", text(&input.transcript_path));
    put("cwd", text(&input.cwd));
    put("prompt", text(&input.prompt));
    if let Some(tool) = &input.tool {
        let named = harness.claude_tool(tool);
        put("tool_name", Some(named.name.into()));
        put("tool_input", Some(named.input));
    }
    put("tool_response", input.tool_output.clone());
    put("source", text(&input.source));
    if matches!(input.event, Some(Event::Stop | Event::SubagentStop)) || input.continuing {
        put("stop_hook_active", Some(input.continuing.into()));
    }
    put("last_assistant_message", text(&input.last_message));
    put("agent_id", text(&input.agent_id));
    put("agent_type", text(&input.agent_type));
    out
}

/// A hook's answer as the contract reads it, and the names of the parts of
/// the answer that an [`Answer`] can't express.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reply {
    /// The answer.
    pub answer: Answer,
    /// The names of the parts left out, such as `permissionDecision: ask`.
    pub dropped: Vec<&'static str>,
}

/// The JSON `text` of a hook's answer, parsed as [`parse_answer`] parses it, for
/// a caller that needs an error for an answer that isn't JSON. Each escape of
/// half of a surrogate pair, such as `\udcff`, becomes U+FFFD, and a byte order
/// mark at the start is left out. `serde_json` itself rejects both, so a hook
/// that parses its answer with it can fail, and the harness then allows what
/// the answer denies.
pub fn parse_answer_json(text: &str) -> serde_json::Result<Value> {
    protocol::json(text)
}

/// A hook's exit code, stdout, and stderr for `event`, read as Claude Code
/// reads them. The function never fails: what it can't read becomes an
/// allow, which passes the hook's stderr on.
pub fn parse_answer(event: Event, exit: i32, stdout: &str, stderr: &str) -> Reply {
    let err = (!stderr.trim().is_empty()).then(|| stderr.to_string());
    let allow = || Answer::Allow {
        stderr: err.clone(),
    };
    let mut dropped = Vec::new();
    // A block becomes a deny before a tool call or a prompt, and a continue
    // at stop and at a sub-agent's stop. After a tool call, it becomes
    // context, because Claude Code shows the reason to the model.
    let block = |reason: String| match event {
        Event::PreTool | Event::PromptSubmit => Some(Answer::Deny { reason }),
        Event::Stop | Event::SubagentStop => Some(Answer::Continue { reason }),
        Event::PostTool => Some(Answer::Context { text: reason }),
        _ => None,
    };
    if exit == 2 {
        let reason = non_empty(stderr.trim()).unwrap_or("blocked by a hook");
        return Reply {
            answer: block(reason.to_string()).unwrap_or_else(allow),
            dropped,
        };
    }
    if exit != 0 {
        return Reply {
            answer: allow(),
            dropped,
        };
    }
    let out = stdout.trim();
    let Some(Value::Object(obj)) = parse_answer_json(out).ok() else {
        let answer = match (non_empty(out), event) {
            (Some(text), Event::SessionStart | Event::PromptSubmit) => Answer::Context {
                text: text.to_string(),
            },
            _ => allow(),
        };
        return Reply { answer, dropped };
    };
    if obj.get("continue") == Some(&Value::Bool(false)) {
        dropped.push("continue: false");
    }
    if obj
        .get("suppressOutput")
        .is_some_and(|v| v != &Value::Bool(false))
    {
        dropped.push("suppressOutput");
    }
    if obj.get("systemMessage").is_some() {
        dropped.push("systemMessage");
    }
    let specific = obj.get("hookSpecificOutput").and_then(Value::as_object);
    let field = |k: &str| specific.and_then(|s| s.get(k)).and_then(Value::as_str);
    if specific.is_some_and(|s| s.contains_key("updatedInput")) {
        dropped.push("updatedInput");
    }
    let mut answer = None;
    match field("permissionDecision") {
        Some("deny") if event == Event::PreTool => {
            let reason = field("permissionDecisionReason").unwrap_or("denied by a hook");
            answer = Some(Answer::Deny {
                reason: reason.to_string(),
            });
        }
        Some("ask") => dropped.push("permissionDecision: ask"),
        _ => {}
    }
    if answer.is_none() && obj.get("decision").and_then(Value::as_str) == Some("block") {
        let reason = obj.get("reason").and_then(Value::as_str);
        answer = block(reason.unwrap_or("blocked by a hook").to_string());
        if answer.is_none() {
            dropped.push("decision: block");
        }
    }
    if let (None, Some(text)) = (&answer, field("additionalContext")) {
        match event {
            Event::SessionStart | Event::SubagentStart | Event::PromptSubmit | Event::PostTool => {
                answer = Some(Answer::Context {
                    text: text.to_string(),
                });
            }
            _ => dropped.push("additionalContext"),
        }
    }
    Reply {
        answer: answer.unwrap_or_else(allow),
        dropped,
    }
}

fn non_empty(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}

/// `answer` to `event` as Claude Code's answer JSON, for the exit code 0. An
/// answer that Claude Code can't give for the event is an error.
pub fn answer_json(event: Event, answer: &Answer) -> Result<Value> {
    let out = protocol::answer("claude", event, Some(event_name(event)), answer)?;
    Ok(serde_json::from_str(&out.stdout).expect("the Claude answer is JSON"))
}

/// The JSON Schema of the contract's input.
// No type gives this schema or the answer's, so a new field of the contract
// must be added here by hand.
#[cfg(feature = "schemars")]
pub fn input_schema() -> Value {
    let text = serde_json::json!({ "type": "string" });
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "AHA hook input",
        "description": "Claude Code's hook input, in every harness, with the added fields `harness`, `tool_kind`, and `parse_error`.",
        "type": "object",
        "properties": {
            "hook_event_name": { "enum": Event::ALL.map(event_name) },
            "session_id": text, "transcript_path": text, "cwd": text,
            "prompt": { "type": "string", "description": "prompt submit" },
            "tool_name": { "type": "string", "description": "the tool's name in Claude Code, such as Bash" },
            "tool_input": { "description": "as Claude Code gives it: `command` for Bash, `file_path` for a file tool" },
            "tool_response": { "description": "post tool" },
            "source": { "type": "string", "description": "session start" },
            "stop_hook_active": { "type": "boolean", "description": "stop and sub-agent stop: whether the agent, or the sub-agent, is already continuing because a stop hook asked it to" },
            "last_assistant_message": text,
            "agent_id": { "type": "string", "description": "sub-agent start and stop: the sub-agent's id" },
            "agent_type": { "type": "string", "description": "sub-agent start and stop: the sub-agent's type, such as Explore" },
            "harness": { "type": "string", "description": "the harness that ran the hook, such as codex" },
            "tool_kind": { "enum": ["shell", "read", "write", "mcp", "other"] },
            "parse_error": { "type": "string", "description": "why the harness's input, or the part of it with the tool call's arguments, doesn't parse, when it doesn't" },
        },
        "required": ["hook_event_name", "harness"],
    })
}

/// The JSON Schema of the contract's answer JSON, on stdout with the exit
/// code 0.
#[cfg(feature = "schemars")]
pub fn answer_schema() -> Value {
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "AHA hook answer",
        "description": "Claude Code's hook answer on stdout with the exit code 0. The exit code 2, with a reason on stderr, blocks, as `decision` does. Plain text on stdout at session start and prompt submit is context.",
        "type": "object",
        "properties": {
            "decision": { "const": "block", "description": "`block` blocks a prompt or a tool call, or, at stop and sub-agent stop, keeps the agent or the sub-agent going" },
            "reason": { "type": "string" },
            "hookSpecificOutput": {
                "type": "object",
                "properties": {
                    "hookEventName": { "enum": Event::ALL.map(event_name) },
                    "permissionDecision": { "enum": ["allow", "deny", "ask"] },
                    "permissionDecisionReason": { "type": "string" },
                    "additionalContext": { "type": "string" },
                    "updatedInput": {},
                },
            },
            "continue": { "type": "boolean" },
            "stopReason": { "type": "string" },
            "suppressOutput": { "type": "boolean" },
            "systemMessage": { "type": "string" },
        },
    })
}

#[cfg(test)]
mod tests;
