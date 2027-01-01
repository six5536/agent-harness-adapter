//! `agent-harness-adapter disable` and `enable`: turn parts of a setup off and on
//! in harnesses. The library writes the file of the declined parts and installs,
//! and this module says what changed in the file.
//!
//! The commands are called `disable` and `enable`, as in other tools, although
//! the library and its reports call such a part _declined_.

use std::io::Write;

use agent_harness_adapter_core::{
    Error as CoreError, Tool as _,
    harness::part_names,
    installed,
    manifest::{Change, Setup, Toggled},
};
use clap::Args;

use crate::{
    error::{Result, say},
    install::{Common, load, print, quoted, same_setup},
};

/// `agent-harness-adapter disable` and `enable`.
#[derive(Debug, Args)]
pub struct ToggleArgs {
    /// The parts, as `status` lists them: instructions, skills, hooks, mcp,
    /// permissions, agents, commands, or a part of the manifest's own.
    #[arg(required = true, value_name = "PART")]
    pub parts: Vec<String>,
    #[command(flatten)]
    pub common: Common,
    /// The harnesses, comma-separated or repeated: ids, or `all` (default: the
    /// installed ones).
    #[arg(long, value_name = "IDS", value_delimiter = ',')]
    pub harness: Vec<String>,
}

pub fn run_disable(args: &ToggleArgs) -> Result<u8> {
    run(args, "disable", Setup::disable)
}

pub fn run_enable(args: &ToggleArgs) -> Result<u8> {
    run(args, "enable", Setup::enable)
}

/// Runs `toggle`, the operation of the subcommand `command`.
fn run(
    args: &ToggleArgs,
    command: &str,
    toggle: impl Fn(&mut Setup, &[String], &[String]) -> agent_harness_adapter_core::Result<Toggled>,
) -> Result<u8> {
    let done = format!("{command}d");
    let mut setup = load(&args.common, None)?;
    let scope = args.common.scope;
    let file = setup.tool().declined_store(scope)?.location();
    let mut err = std::io::stderr();
    let toggled = match toggle(&mut setup, &args.harness, &args.parts) {
        Ok(toggled) => toggled,
        Err(e) => {
            if matches!(e, CoreError::Unfinished(_)) {
                unfinished(args, command, &setup, &file, &mut err)?;
            }
            return Err(e.into());
        }
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in &args.parts {
        if !parts.contains(&part.as_str()) {
            parts.push(part);
        }
    }
    for part in &parts {
        let changed = toggled.changed.iter().filter(|(_, p)| p == *part);
        let ids: Vec<&str> = changed.map(|(id, _)| id.as_str()).collect();
        if !ids.is_empty() {
            say(
                &mut err,
                &format!("{done} {part} in {} ({file})", ids.join(", ")),
            )?;
        }
    }
    if toggled.changed.is_empty() {
        let are = if parts.len() == 1 { "is" } else { "are" };
        let parts = parts.join(", ");
        say(
            &mut err,
            &format!("note: {file} stays as it is, because {parts} {are} already {done}"),
        )?;
    }
    print(
        &args.common,
        &toggled.result,
        &setup,
        &Change::default(),
        false,
        &mut err,
    )
}

/// Writes the note about an install that failed after the write of `file`, with
/// the command that finishes the work. That is the same command, because an
/// `install` could also change the config's list, or remove the setup from a
/// harness off the list.
fn unfinished(
    args: &ToggleArgs,
    command: &str,
    setup: &Setup,
    file: &str,
    err: &mut impl Write,
) -> Result<()> {
    let scope = args.common.scope;
    let all = args.harness.is_empty() || args.harness.iter().any(|id| id == "all");
    let ids = if all {
        installed(setup.tool(), scope)?
    } else {
        args.harness.clone()
    };
    // The run has taken each name that is no part out of the file, so the same
    // command would refuse the name.
    let mut names = Vec::new();
    for id in &ids {
        names.extend(part_names(setup.tool(), id, scope)?);
    }
    let mut line = format!("agent-harness-adapter {command}");
    for part in args.parts.iter().filter(|p| names.contains(p)) {
        line.push(' ');
        line.push_str(&quoted(part));
    }
    if !args.harness.is_empty() {
        line.push_str(" --harness ");
        line.push_str(&args.harness.join(","));
    }
    line.push_str(&same_setup(&args.common, scope));
    say(
        err,
        &format!(
            "note: {file} is written, but the install failed: after you correct the error, `{line}` applies the change"
        ),
    )
}
