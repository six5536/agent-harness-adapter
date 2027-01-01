//! The code shared by several harnesses: the Claude family's hook protocol,
//! the hook format of the extensions generated for Pi, OpenCode, and Kilo
//! Code, the rendering of the OpenCode family with its plugins and its
//! command rules, the settings of the Gemini family, the notes for an agent
//! that loads only the first of its instructions files, the parts built the
//! same way by several harnesses (the instructions, the skills, the MCP JSON,
//! the Markdown agents and commands, and the group hooks), the writing of
//! small TOML documents, and the check of whether a harness is in use.
//!
//! These rules apply to every harness's module:
//!
//! - Render nothing, and answer `Error::Unsupported`, where an item or an
//!   answer depends on a fact that the agent's documentation or source doesn't
//!   confirm. Never guess.
//! - Render each item at one location: the most shared one that the agent always
//!   loads, such as `AGENTS.md` or `.agents/skills`. Equal locations must get
//!   equal parts, because the harness core then writes them once. A list of
//!   several candidate locations would give the same results with more search.
//! - Give a reference to a source only where the agent has a confirmed way to
//!   point at a file, and a copy elsewhere.
//! - Give a matcher for a tool kind only where the agent's tool names are
//!   confirmed. Elsewhere, the hook runs for every tool, and checks the kind
//!   itself, which costs one more process for each tool call.
//! - Say in the module's header which pages or source files it follows, and when
//!   they were checked, because only a person who runs the checks with the real
//!   agents notices that a release of an agent has changed them.

use crate::{hook::Event, jsonc};

pub(crate) mod command_rules;
pub(crate) mod extension;
pub(crate) mod first_file;
pub(crate) mod parts;
pub(crate) mod plugin;
pub(crate) mod protocol;
pub(crate) mod settings;
pub(crate) mod toml_out;
pub(crate) mod used;

/// The note that `agent` no longer loads the instructions of `tool` from
/// `files`, which are separated by commas.
pub(crate) fn lost_note(agent: &str, tool: &str, files: &str) -> String {
    format!("{agent} no longer loads {tool}'s instructions in {files}: run {tool}'s install again")
}

/// The warning about the file `at`, with the text `text`, when it starts with a
/// byte order mark, for `agent`, the harness `id`, which can't read such a file.
/// An install keeps the mark, because the file is the user's, and its content
/// would then look installed although the agent never reads it.
pub(crate) fn mark_warning(id: &str, agent: &str, at: &str, text: Option<&str>) -> Option<String> {
    let (mark, _) = jsonc::split_mark(text?);
    (!mark.is_empty()).then(|| {
        format!(
            "{id}: {at} starts with a byte order mark, so {agent} can't read the file: save it as UTF-8 without the mark"
        )
    })
}

/// Every event but a sub-agent's start and stop: the default of
/// `Harness::hook_events`.
pub(crate) const MAIN_EVENTS: [Event; 7] = [
    Event::SessionStart,
    Event::SessionEnd,
    Event::PromptSubmit,
    Event::PreTool,
    Event::PostTool,
    Event::Stop,
    Event::PreCompact,
];
