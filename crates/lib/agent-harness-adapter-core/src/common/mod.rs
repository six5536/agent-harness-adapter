//! The code shared by several harnesses: the Claude family's hook protocol,
//! the hook format of the extensions generated for Pi, OpenCode, and Kilo
//! Code, the rendering of the OpenCode family with its plugin, the settings
//! of the Gemini family, the parts built the same way by several harnesses
//! (the instructions, the skills, the MCP JSON, the Markdown agents and
//! commands, and the group hooks), the writing of small TOML documents, and
//! the check of whether a harness is in use.
// sokf-implements: HAR-9_AC-1

use crate::hook::Event;

pub(crate) mod extension;
pub(crate) mod parts;
pub(crate) mod plugin;
pub(crate) mod protocol;
pub(crate) mod settings;
pub(crate) mod toml_out;
pub(crate) mod used;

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
