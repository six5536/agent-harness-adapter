//! `agent-harness-adapter`: one agent setup for every coding agent. The
//! command installs a setup kept in `AGENTS.md` and `.agents/`, or in a
//! tool's manifest, into the harnesses of large language model (LLM) agents,
//! and runs hooks in Claude Code's format in each harness.
//!
//! **This crate is unstable.** It is at a 0.x version, and its commands,
//! options, and file formats can change in any release.

mod background;
mod bridge;
mod checkout;
mod diff;
mod dispatch;
mod error;
mod install;
mod migrate;
mod output;
mod pick;
mod schema;
mod supervisor;
mod toggle;

use std::process::ExitCode;

use agent_harness_adapter_core::cli;
use clap::{Parser, Subcommand};

/// One agent setup, every coding agent.
#[derive(Debug, Parser)]
// The `about` text is the crate's description without its last sentence, the
// mark of an unstable crate, which crates.io shows but the help leaves out. A
// test of the help checks that the two texts still agree.
#[command(
    name = "agent-harness-adapter",
    version,
    about = "One agent setup, every coding agent: instructions, skills and hooks kept once in AGENTS.md and .agents/, installed into Claude Code, Codex, Gemini CLI, Copilot, Cursor, OpenCode and more; hooks in Claude Code's format run everywhere."
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Install the setup (or a manifest's integration) into harnesses. The
    /// first time, write the config and ask which agents you use.
    Install(install::InstallArgs),
    /// Remove the setup (or a manifest's integration) from harnesses, and
    /// keep your own files.
    Uninstall(install::UninstallArgs),
    /// Report the state of the setup (or a manifest's integration) in
    /// harnesses. Exits 1 when an install would change something.
    Status(install::StatusArgs),
    /// Turn parts off in harnesses: list them in the setup's `config.toml`, and
    /// remove them from the harnesses' files. Every install then skips them.
    Disable(toggle::ToggleArgs),
    /// Turn parts on again in harnesses: take them off the list in the setup's
    /// `config.toml`, and install them.
    Enable(toggle::ToggleArgs),
    /// Show how each part edited by hand differs from what install would
    /// write, as a unified diff.
    Diff(diff::DiffArgs),
    /// Run a harness's hook in Claude Code's hook protocol: through a
    /// command (after `--`), or the matching entries of a hooks file
    /// (`--hooks`).
    Hook(bridge::HookArgs),
    /// Print the JSON Schema of a contract.
    Schema {
        /// The contract.
        contract: schema::Contract,
    },
}

fn main() -> ExitCode {
    let args = match Cli::try_parse() {
        Ok(args) => args,
        Err(e) => return usage_error(&e, std::env::args_os().nth(1).as_deref()),
    };
    cli::finish(match args.command {
        Cmd::Install(a) => install::run_install(&a),
        Cmd::Uninstall(a) => install::run_uninstall(&a),
        Cmd::Status(a) => install::run_status(&a),
        Cmd::Disable(a) => toggle::run_disable(&a),
        Cmd::Enable(a) => toggle::run_enable(&a),
        Cmd::Diff(a) => diff::run(&a),
        Cmd::Hook(a) => bridge::run(&a).map_err(error::Error::from),
        Cmd::Schema { contract } => schema::run(contract).map_err(error::Error::from),
    })
}

/// Prints clap's message for a command line that doesn't parse: a usage
/// error, the help, or the version. Returns clap's exit code: 0 for the help
/// or the version, and 2 for a usage error. Returns 1 instead for a usage
/// error of `hook`, because a harness treats a hook's exit code 2 as a
/// decision to block.
/// `first` is the first argument of the command line, such as `hook`.
fn usage_error(e: &clap::Error, first: Option<&std::ffi::OsStr>) -> ExitCode {
    let _ = e.print();
    if e.use_stderr() && first == Some("hook".as_ref()) {
        return ExitCode::from(cli::EXIT_ERRORS);
    }
    ExitCode::from(u8::try_from(e.exit_code()).unwrap_or(cli::EXIT_ERRORS))
}
