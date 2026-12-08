//! The settings shared by Gemini CLI and its fork Qwen Code: the context
//! files listed in `context.fileName`, and the MCP entries, in which the URL
//! of a server over HTTP is `httpUrl`.

use serde_json::{Value, json};

use crate::{
    Error, Result,
    fs::read_text,
    harness::{Context, MergeOp, Part, Scope},
    integration::{Integration, Item, McpServer, Transport},
};

/// The settings file that lists an agent's context files, and where the
/// files are.
pub(crate) struct ContextLayout {
    /// The settings file, relative to the scope's root.
    pub(crate) settings: &'static str,
    /// The user's settings file, as errors give its path.
    pub(crate) user_display: &'static str,
    /// The directory of the context files at the user scope, with a trailing
    /// `/`.
    pub(crate) user_dir: &'static str,
    /// The context files when no settings list them.
    pub(crate) default: &'static [&'static str],
}

/// The context file names listed by `text` in `context.fileName`, a string
/// or an array. The result is `None` when there's no text, or when the text
/// doesn't set the key to a string or to an array with a string. A text that
/// doesn't parse as JSON gives a refusal for the file `display`.
fn file_names(text: Option<String>, display: &str) -> Result<Option<Vec<String>>> {
    let Some(text) = text else {
        return Ok(None);
    };
    let doc: Value = serde_json::from_str(&text)
        .map_err(|e| Error::file(display, format!("does not parse as JSON: {e}")))?;
    Ok(match &doc["context"]["fileName"] {
        Value::String(s) => Some(vec![s.clone()]),
        Value::Array(a) => Some(
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
        )
        .filter(|v: &Vec<String>| !v.is_empty()),
        _ => None,
    })
}

/// The context file for the instructions, and every context file loaded by
/// the agent at `cx`. The agent loads the files listed by the
/// scope's settings, else, at the project scope, by the user's settings,
/// else the defaults. The instructions go to `AGENTS.md` when it's listed,
/// else to the first file.
pub(crate) fn context_files(cx: &Context, layout: &ContextLayout) -> Result<(String, Vec<String>)> {
    let mut names = file_names(read_text(&cx.path(layout.settings))?, layout.settings)?;
    if names.is_none()
        && cx.scope == Scope::Project
        && let Some(path) = cx.user_path(layout.settings)
    {
        names = file_names(read_text(&path)?, layout.user_display)?;
    }
    let names = names.unwrap_or_else(|| layout.default.iter().map(|n| (*n).to_string()).collect());
    let dir = if cx.scope == Scope::User {
        layout.user_dir
    } else {
        ""
    };
    let all: Vec<String> = names.iter().map(|n| format!("{dir}{n}")).collect();
    let chosen = names
        .iter()
        .position(|n| n == "AGENTS.md")
        .map_or_else(|| all[0].clone(), |i| all[i].clone());
    Ok((chosen, all))
}

/// The reference to the instructions' source (`HAR-14_AC-2`). At the
/// project scope, when the source is a file at the root that isn't one of
/// the agent's default context files, the reference is a merge of the
/// defaults, and then of the source's file name, as entries of
/// `context.fileName`. Otherwise the result is `None`. The entries are
/// always the same, so an earlier install never changes the choice.
// sokf-implements: HAR-14_AC-2
pub(crate) fn context_reference(
    integration: &Integration,
    cx: &Context,
    layout: &ContextLayout,
) -> Option<Part> {
    if cx.scope != Scope::Project {
        return None;
    }
    let rel = cx.relative(&integration.source(Item::Instructions)?.path)?;
    if rel.contains('/') || layout.default.contains(&rel.as_str()) {
        return None;
    }
    let ops = layout
        .default
        .iter()
        .map(|n| (*n).to_string())
        .chain([rel])
        .map(|n| MergeOp::array_entry(["context", "fileName"], n))
        .collect();
    Some(Part::merge(Item::Instructions.as_str(), layout.settings, ops).reference())
}

/// The entry of an MCP server, in which the URL of a server over HTTP is
/// `httpUrl`.
pub(crate) fn mcp_entry(s: &McpServer) -> Value {
    match s.transport() {
        Transport::Stdio { .. } => s.to_json(),
        Transport::Http { url, headers } => {
            let mut v = json!({ "httpUrl": url });
            if !headers.is_empty() {
                v["headers"] = s.to_json()["headers"].clone();
            }
            v
        }
    }
}
