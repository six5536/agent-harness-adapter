//! The settings shared by Gemini CLI and its fork Qwen Code: the context
//! files listed in `context.fileName`, and the MCP entries, in which the URL
//! of a server over HTTP is `httpUrl`.

use serde_json::{Value, json};

use crate::{
    Error, Result,
    common::{lost_note, mark_warning},
    fs::{read_text, shown_from_home},
    harness::{
        Companion, Context, Markers, MergeOp, Part, PartResult, Remarks, Scope, State,
        holds_nothing, render_restored, render_unmerge,
    },
    integration::{Integration, Item, McpServer, Transport},
    jsonc,
};

/// The settings file that lists an agent's context files, and where the
/// files are.
pub(crate) struct ContextLayout {
    /// The harness's id, with which a warning to the user starts.
    pub(crate) harness: &'static str,
    /// The agent's name, as a note or a warning to the user gives it.
    pub(crate) agent: &'static str,
    /// The settings file, relative to the scope's root.
    pub(crate) settings: &'static str,
    /// The directory of the context files at the user scope, with a trailing
    /// `/`.
    pub(crate) user_dir: &'static str,
    /// The context files when no settings list them.
    pub(crate) default: &'static [&'static str],
}

/// The context file names listed by `text` in `context.fileName`, a string
/// or an array. The result is `None` when there's no text, or when the text
/// doesn't set the key to a string or to an array with a string. A text that
/// departs from JSON, other than with comments and trailing commas, gives a
/// refusal for the file `display`.
fn file_names(text: Option<String>, display: &str) -> Result<Option<Vec<String>>> {
    let Some(text) = text else {
        return Ok(None);
    };
    let doc = jsonc::parse(&text)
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

/// The names listed by the user's settings, and the path of these settings as a
/// message shows it, or `None` when they list none.
fn user_names(cx: &Context, layout: &ContextLayout) -> Result<Option<(Vec<String>, String)>> {
    let Some(path) = cx.user_path(layout.settings) else {
        return Ok(None);
    };
    // `user_path` gives a path only when the home directory is known, so the
    // root is never used here.
    let home = cx.user_root.as_deref().unwrap_or(&cx.root);
    let display = shown_from_home(home, &path);
    let names = file_names(read_text(&path)?, &display)?;
    Ok(names.map(|names| (names, display)))
}

/// The context file for the instructions, and every context file loaded by
/// the agent at `cx`. The agent loads the files listed by the
/// scope's settings, else, at the project scope, by the user's settings,
/// else the defaults. The instructions go to `AGENTS.md` when it's listed,
/// else to the first file.
pub(crate) fn context_files(cx: &Context, layout: &ContextLayout) -> Result<(String, Vec<String>)> {
    let mut names = file_names(cx.settings(layout.settings)?, &cx.location(layout.settings))?;
    if names.is_none() && cx.scope == Scope::Project {
        names = user_names(cx, layout)?.map(|(names, _)| names);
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

/// The reference to the instructions' source. At the project scope, when the
/// source is a file at the root that isn't one of the agent's default context
/// files, the reference is a merge of the defaults, and then of the source's
/// file name, as entries of `context.fileName`. Otherwise the result is `None`.
/// The entries are always the same, so an earlier install never changes the
/// choice. A removal leaves the defaults in a list that the library started for
/// as long as the list has a name of the user's.
pub(crate) fn context_reference(
    integration: &Integration,
    cx: &Context,
    layout: &ContextLayout,
) -> Option<Part> {
    let path = ["context", "fileName"];
    let names = reference_names(integration, cx, layout)?.into_iter();
    let ops = names
        .map(|n| {
            if layout.default.contains(&n.as_str()) {
                MergeOp::default_entry(path, n)
            } else {
                MergeOp::array_entry(path, n)
            }
        })
        .collect();
    Some(Part::merge(Item::Instructions.as_str(), layout.settings, ops).reference())
}

/// The names that [`context_reference`] adds, or `None` when it gives no
/// reference.
fn reference_names(
    integration: &Integration,
    cx: &Context,
    layout: &ContextLayout,
) -> Option<Vec<String>> {
    if cx.scope != Scope::Project {
        return None;
    }
    let rel = cx.relative(&integration.source(Item::Instructions)?.path)?;
    if rel.contains('/') || layout.default.contains(&rel.as_str()) {
        return None;
    }
    let defaults = layout.default.iter().map(|n| (*n).to_string());
    Some(defaults.chain([rel]).collect())
}

/// One warning that lists each name in the user's `context.fileName` that the
/// project's list lacks, because the agent uses the project's list instead of
/// the user's. The library doesn't add the names to the project's list, because
/// one user's names would then affect everyone who works on the project. There
/// is a warning only when the project's list contains every name added by the
/// reference for `integration`, and none when `parts` say that the user
/// declined the instructions. `after` gives a file's text, as
/// [`Harness::remarks`](crate::harness::Harness::remarks) says.
pub(crate) fn hidden_names(
    cx: &Context,
    layout: &ContextLayout,
    integration: &Integration,
    parts: &[PartResult],
    after: &dyn Fn(&str) -> Option<String>,
) -> Remarks {
    let mut out = Remarks::default();
    let file = layout.settings;
    let is_wanted =
        |p: &PartResult| p.part == Item::Instructions.as_str() && p.state != State::Skipped;
    let entries = reference_names(integration, cx, layout);
    let Some(entries) = entries.filter(|_| parts.iter().any(is_wanted)) else {
        return out;
    };
    // Settings that don't parse give no warning here, because the library
    // already refused them, or didn't need them.
    let Some(listed) = file_names(after(file), file).ok().flatten() else {
        return out;
    };
    let Some((names, display)) = user_names(cx, layout).ok().flatten() else {
        return out;
    };
    if !entries.iter().all(|name| listed.contains(name)) {
        return out;
    }
    let mut hidden: Vec<String> = Vec::new();
    for name in names {
        if !listed.contains(&name) && !hidden.contains(&name) {
            hidden.push(name);
        }
    }
    if !hidden.is_empty() {
        out.status_warnings.push(format!(
            "{}: in this project, {} doesn't load {}, which {display} lists, because the project's `context.fileName`, in {file}, replaces that list. Add each file that you also want here to the project's list, which everyone who works on the project shares",
            layout.harness,
            layout.agent,
            hidden.join(", "),
        ));
    }
    out
}

/// A [`mark_warning`] about each settings file that the agent loads at `cx`,
/// whatever the tool's parts are: the scope's own, and the user's outside the user
/// scope. `after` gives a file's text, as
/// [`Harness::remarks`](crate::harness::Harness::remarks) says.
pub(crate) fn mark_warnings(
    cx: &Context,
    layout: &ContextLayout,
    after: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let about = |at: &str, text: Option<String>| {
        mark_warning(layout.harness, layout.agent, at, text.as_deref())
    };
    let own = about(&cx.location(layout.settings), after(layout.settings));
    let users = cx.user_root.as_deref().filter(|_| cx.scope != Scope::User);
    let users = users.and_then(|home| {
        let path = cx.user_path(layout.settings)?;
        about(&shown_from_home(home, &path), read_text(&path).ok()?)
    });
    own.into_iter().chain(users).collect()
}

/// At the project scope, the settings file with every name that it listed in
/// `context.fileName` before the run, when a listed file contains another
/// tool's block, and the agent would otherwise load no block of that tool
/// after the run. The result is empty when the agent still loads a block of
/// each such tool. The result is also empty when the agent still loads the
/// tool's own instructions after the run, from another source or from a block,
/// such as Codex's copy in `AGENTS.md`, because the agent could otherwise load
/// the instructions twice. The function keeps every name, in the same order,
/// because an array replaces the agent's default names, and a tool can write its
/// block to the first file. `before` and `after` give a file's text before the
/// run and after it, as
/// [`Harness::kept_companions`](crate::harness::Harness::kept_companions)
/// says.
pub(crate) fn kept_names(
    cx: &Context,
    layout: &ContextLayout,
    before: &dyn Fn(&str) -> Option<String>,
    after: &dyn Fn(&str) -> Option<String>,
) -> Vec<Companion> {
    if cx.scope != Scope::Project || cx.still_instructed {
        return Vec::new();
    }
    // When the harness's settings don't parse, the run removed no name from
    // them, because every edit of the file parses it first.
    kept_settings(cx, layout, before, after)
        .ok()
        .flatten()
        .into_iter()
        .collect()
}

/// At the project scope, a note about each other tool that has a block in a
/// file listed in `context.fileName` before the run, when the agent loads no
/// block of that tool after the run. `before` and `after` are those of
/// [`Harness::lost_blocks`](crate::harness::Harness::lost_blocks).
pub(crate) fn lost_blocks(
    cx: &Context,
    layout: &ContextLayout,
    before: &dyn Fn(&str) -> Option<String>,
    after: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    if cx.scope != Scope::Project {
        return Vec::new();
    }
    // As in `kept_names`, the run removed no name from settings that don't
    // parse.
    let change = Change::of(cx, layout, before, after).ok().flatten();
    let lost = change.map_or_else(Vec::new, |c| c.lost);
    lost.into_iter()
        .map(|(tool, files)| lost_note(layout.agent, &tool, &files.join(", ")))
        .collect()
}

/// What a run changes in the context files that an agent loads.
struct Change {
    /// The settings file's text before the run.
    old: String,
    /// The settings file's text after the run, which is empty when the file is
    /// then absent.
    new: String,
    /// The names in `context.fileName` before the run.
    listed: Vec<String>,
    /// The tools with a block in a file that the agent loads after the run.
    still: Vec<String>,
    /// Each other tool that has a block in a listed file, but no block in a
    /// file that the agent loads after the run, with the listed files that
    /// contain the tool's block.
    lost: Vec<(String, Vec<String>)>,
}

impl Change {
    /// The change at `cx`, or `None` when the settings listed no names before
    /// the run.
    fn of(
        cx: &Context,
        layout: &ContextLayout,
        before: &dyn Fn(&str) -> Option<String>,
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>> {
        let file = layout.settings;
        let Some(old) = before(file) else {
            return Ok(None);
        };
        let Some(listed) = file_names(Some(old.clone()), file)? else {
            return Ok(None);
        };
        let new = after(file).unwrap_or_default();
        let mut cx = cx.clone();
        cx.replaced = Some((file.to_string(), new.clone()));
        // The agent reads the home directory's settings when the project's list
        // no names. If the home directory's settings don't parse, the agent
        // loads only its default files.
        let defaults = || layout.default.iter().map(|n| (*n).to_string()).collect();
        let loaded: Vec<String> =
            context_files(&cx, layout).map_or_else(|_| defaults(), |(_, all)| all);
        let tools =
            |name: &String| after(name).map_or_else(Vec::new, |t| Markers::tools_with_blocks(&t));
        let still: Vec<String> = loaded.iter().flat_map(tools).collect();
        let mut lost: Vec<(String, Vec<String>)> = Vec::new();
        for name in listed.iter().filter(|name| !loaded.contains(name)) {
            for tool in tools(name) {
                if tool == cx.tool || still.contains(&tool) {
                    continue;
                }
                match lost.iter_mut().find(|(t, _)| *t == tool) {
                    Some((_, files)) if files.contains(name) => {}
                    Some((_, files)) => files.push(name.clone()),
                    None => lost.push((tool, vec![name.clone()])),
                }
            }
        }
        Ok(Some(Change {
            old,
            new,
            listed,
            still,
            lost,
        }))
    }
}

/// The companion file of [`kept_names`].
fn kept_settings(
    cx: &Context,
    layout: &ContextLayout,
    before: &dyn Fn(&str) -> Option<String>,
    after: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<Companion>> {
    let file = layout.settings;
    let Some(change) = Change::of(cx, layout, before, after)? else {
        return Ok(None);
    };
    if change.lost.is_empty() || change.still.contains(&cx.tool) {
        return Ok(None);
    }
    let Change {
        old, new, listed, ..
    } = change;
    let left = file_names(Some(new.clone()).filter(|t| !t.is_empty()), file)?.unwrap_or_default();
    let path = ["context", "fileName"].map(str::to_string);
    let ops: Vec<MergeOp> = listed
        .iter()
        .filter(|name| !left.contains(name))
        .map(|name| MergeOp::array_entry(path.clone(), name.clone()))
        .collect();
    // When the run took out only these names, the whole file stays as it was.
    // Otherwise, only the array does.
    let is_new = |t: String| t == new || new.is_empty() && holds_nothing(file, &t);
    let text = if render_unmerge(file, &old, &ops)?.is_some_and(is_new) {
        old
    } else {
        render_restored(&new, &old, &path, file)?
    };
    Ok(Some(Companion::new(
        file,
        text,
        format!(
            "kept the names {} in context.fileName of {file}, so that {} still loads other tools' blocks",
            listed.join(", "),
            layout.agent
        ),
    )))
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
