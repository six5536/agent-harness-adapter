//! Runs the command of a background hook, for which the harness doesn't wait.
//! The harness gets the command's output and exit code unchanged. On Unix, the
//! command replaces this process, so that a harness that ends the hook also
//! ends the command.

use std::{
    io::{self, Write},
    process::Command,
    time::Duration,
};

use agent_harness_adapter_core::{
    Harness, harness,
    hook::{Event, HookInput},
};

use crate::bridge::Ran;

/// Whether `input` comes from a harness other than `h` that has no background
/// hooks at `event`. That harness waits for the hook, so the hook must do
/// nothing. For example, Cursor's CLI runs the hooks of Claude Code's settings
/// with its own input.
// sokf-implements: AHA-4_AC-9
pub(crate) fn waits(h: &dyn Harness, event: Event, input: &HookInput) -> bool {
    input.harness != h.id()
        && harness::find(&input.harness).is_some_and(|by| by.background_hooks(event).is_empty())
}

/// Allow without running the command, with `note` on stderr and nothing on
/// stdout, because a harness can give the output of a background hook to the
/// model.
// sokf-implements: AHA-4_AC-10
// sokf-implements: AHA-4_AC-11
// sokf-implements: AHA-10_AC-11
pub(crate) fn allow(note: Option<&str>, stderr: &mut impl Write) -> io::Result<u8> {
    stderr.write_all(note.unwrap_or_default().as_bytes())?;
    Ok(0)
}

/// Replace this process with `cmd`, with `input` on its stdin. Return only
/// when that fails, with the reason. The harness enforces the timeout, so
/// `_timeout` has no effect.
// sokf-implements: AHA-4_AC-7
// sokf-implements: AHA-4_AC-8
// sokf-implements: AHA-10_AC-12
#[cfg(unix)]
pub(crate) fn run(
    cmd: &mut Command,
    input: &str,
    _timeout: Option<Duration>,
) -> Result<Ran, String> {
    use std::os::unix::process::CommandExt;

    let stdin = input_file(input).map_err(|e| format!("could not pass the input on: {e}"))?;
    Err(cmd.stdin(stdin).exec().to_string())
}

/// Run `cmd` as a child process, with `input` on its stdin, because a process
/// can't replace itself on this system. If it runs past `timeout`, kill it
/// and return an error.
#[cfg(not(unix))]
pub(crate) fn run(
    cmd: &mut Command,
    input: &str,
    timeout: Option<Duration>,
) -> Result<Ran, String> {
    crate::bridge::run_child(cmd, input, timeout)
}

/// An open file that contains `input`, and whose name is already deleted. A
/// pipe has room for only a short input, and after the command replaces this
/// process, no process is left to write the rest. Only the user can read the
/// file, because the input can contain the prompt.
#[cfg(unix)]
fn input_file(input: &str) -> std::io::Result<std::fs::File> {
    use std::{
        io::{Seek, Write},
        os::unix::fs::OpenOptionsExt,
        time::SystemTime,
    };

    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let path = std::env::temp_dir().join(format!(
        "agent-harness-adapter-{}-{}",
        std::process::id(),
        now.as_nanos()
    ));
    // `create_new` fails if another user already put a file or a link at the
    // path.
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    std::fs::remove_file(&path)?;
    file.write_all(input.as_bytes())?;
    file.rewind()?;
    Ok(file)
}
