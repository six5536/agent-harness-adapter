//! agent-harness-adapter-core: the code shared by the command-line tools
//! that plug into the harnesses of large language model (LLM) agents
//! (Claude Code, Codex, Gemini CLI, GitHub Copilot, Cursor, Factory Droid,
//! Pi, OpenCode, Kilo Code, Qwen Code, Devin, and any agent that reads
//! `AGENTS.md`).
//!
//! **This crate is unstable.** It is at a 0.x version, and its interface can
//! change in any release.
//!
//! - [`integration`]: what a tool installs, declared once without naming a
//!   harness.
//! - [`harness`]: the [`Harness`] trait, the parts rendered by a harness and
//!   their states, and [`install`] and [`status`], which work on a set of
//!   harnesses and write the content shared by several harnesses once.
//! - [`hook`]: the hook events, the input sent by a harness, the answer
//!   given by a hook, [`emit`](hook::emit), and the
//!   [`LoopGuard`](hook::LoopGuard).
//! - One module for each harness: [`claude`], [`codex`], [`factory`],
//!   [`gemini`], [`copilot`], [`cursor`], [`pi`], [`opencode`], [`kilo`],
//!   [`qwen`], [`devin`], and [`agents_md`].
//! - [`manifest`]: an integration declared in a TOML or JSON file, for tools
//!   not written in Rust. Their hooks use the hook contract, which
//!   [`hook::wire`] implements.
//! - [`report`]: findings, with the severities error, warning, and info, and
//!   the text and JSON forms of a report.
//! - [`cli`]: the exit codes, the writes to standard output, the detection
//!   of a broken pipe, and the exit code of a command's result, with an
//!   `error:` line for a failure.
//! - [`fs`]: whole-file reads and atomic writes that keep symlinks,
//!   permissions, and groups, the home directory, and the paths shown to a user.
//! - [`jsonc`]: JSON with comments and trailing commas, as several harnesses
//!   read their settings files.
//! - [`follow()`]: a tool's instructions in every harness used by the
//!   project, for a tool that gives no harness.
#![warn(missing_docs)]

#[doc = include_str!("../README.md")]
#[cfg(doctest)]
pub struct ReadmeDoctests;

mod common;
mod eol;
mod error;
mod follow;
mod parse;
#[cfg(test)]
mod test_support;
mod toml_array;

pub mod agents_md;
pub mod claude;
pub mod cli;
pub mod codex;
pub mod copilot;
pub mod cursor;
pub mod devin;
pub mod factory;
pub mod fs;
pub mod gemini;
pub mod harness;
pub mod hook;
pub mod integration;
pub mod jsonc;
pub mod kilo;
pub mod manifest;
pub mod opencode;
pub mod pi;
pub mod qwen;
pub mod report;

pub use error::{Error, Result};
pub use follow::{Outcome, Request, follow};
pub use harness::{
    Action, DeclinedStore, Edit, EntryMatch, ExternalPart, Force, Harness, HarnessResult,
    InstallOptions, InstallResult, Kept, MergeOp, Part, PartResult, Scope, State, TomlDeclined,
    Tool, UninstallOptions, edits, install, installed, keep_instructions, status, uninstall,
};
pub use integration::{BlockOrder, Integration, Item};
pub use report::{Finding, Report, Severity};
