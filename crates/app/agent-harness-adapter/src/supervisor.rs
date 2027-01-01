//! Runs a hook's command so that the command, and every process that it
//! starts, ends when this process ends before the command does, or when the
//! command runs past its timeout.
//!
//! On Unix, a second process, the supervisor, reads from a pipe whose other end
//! only this process has, and ends the command's process group when the pipe
//! closes. A handler of signals would need another crate, and can't handle
//! `SIGKILL`, with which Codex ends the process group of a hook. The command
//! and the supervisor each run in a separate process group, so that the
//! supervisor can end every process started by the command, and keeps running
//! when a harness ends this process's group. As a result, the command can't
//! read from the terminal.
//!
//! On Windows, the command ends with this process only when the harness ends
//! the whole process tree, as Gemini CLI and Codex do there.

#[cfg(unix)]
use std::{
    ffi::OsStr,
    fmt::Display,
    io::Write,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::Path,
    process::ChildStdin,
};
use std::{
    io,
    process::{Child, Command, Stdio},
};

use crate::output::Output;

/// The supervisor's script. It reads the process group's id, and then one word:
/// `done` leaves the group alone, and `kill` ends it with `SIGKILL`. If the
/// pipe closes first, the group gets `SIGTERM`, and `SIGKILL` if a process of
/// it still runs after two seconds. The supervisor ignores the signals with
/// which a harness can end the whole process tree, because the command can
/// ignore them too.
#[cfg(unix)]
const SUPERVISOR: &str = r#"
trap '' TERM INT HUP
read -r group || exit 0
if read -r word; then
  [ "$word" = kill ] && kill -s KILL -- "-$group"
  exit 0
fi
kill -s TERM -- "-$group"
tries=20
while [ "$tries" -gt 0 ]; do
  sleep 0.1
  # After the group has ended, another group can get its id.
  kill -s 0 -- "-$group" || exit 0
  tries=$((tries - 1))
done
kill -s KILL -- "-$group"
"#;

/// A script that runs its arguments as a command. It first waits for an empty
/// line on its input, which this process writes after the supervisor has the
/// group's id, so that the command never runs without the supervisor. If this
/// process ends before that, the command doesn't run.
///
/// The command ignores the signals sent by the system to a process that uses
/// the terminal from outside its foreground process group. They would stop the
/// command, and nothing would continue it. Without them, a read from the
/// terminal fails.
#[cfg(unix)]
const COMMAND: &str = r#"trap '' TTIN TTOU; read -r go && exec "$0" "$@""#;

/// A started command. On Unix, it ends when this value is dropped before a call
/// of [`Supervised::done`].
pub(crate) struct Supervised {
    pub child: Child,
    stdout: Output,
    stderr: Output,
    /// The supervisor and the pipe to it, or `None` when the supervisor didn't
    /// start or has ended.
    #[cfg(unix)]
    supervisor: Option<(Child, ChildStdin)>,
}

#[cfg(unix)]
impl Supervised {
    /// Start `cmd` with a pipe for each standard stream. If the supervisor
    /// can't start, the command stays in this process's group, where a harness
    /// that ends the group also ends the command. If the system can't find or
    /// run the program, the command doesn't go through [`COMMAND`], so that the
    /// start fails with the system's reason.
    pub fn spawn(cmd: &mut Command) -> io::Result<Self> {
        if !runs(cmd.get_program()) {
            return piped(cmd);
        }
        let supervisor = Command::new("sh")
            .args(["-c", SUPERVISOR])
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .and_then(|mut supervisor| supervisor.stdin.take().map(|pipe| (supervisor, pipe)));
        if supervisor.is_none() {
            return piped(cmd);
        }
        // A failure drops the pipe, and the supervisor ends, because it has no
        // group.
        let mut started = Self {
            supervisor,
            ..piped(&mut through_script(cmd))?
        };
        let group = started.child.id();
        started.tell(group);
        if let Some(stdin) = &mut started.child.stdin {
            let _ = stdin.write_all(b"\n");
        }
        Ok(started)
    }

    /// End the supervisor, because the command has finished, and return the
    /// command's stdout and stderr. A process left running by the command, such
    /// as a server, keeps running.
    pub fn done(mut self) -> (Output, Output) {
        // First, because what a process left running writes before the mark
        // counts as the command's.
        self.stdout.mark();
        self.stderr.mark();
        self.tell("done");
        self.wait();
        (self.stdout, self.stderr)
    }

    /// End the command and every process of its group.
    pub fn kill(mut self) {
        // The supervisor ends the group before this process waits for the
        // command, because after that, another group can get the id.
        self.tell("kill");
        self.wait();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Write `line` to the supervisor, if it still runs.
    fn tell(&mut self, line: impl Display) {
        if let Some((_, pipe)) = &mut self.supervisor {
            let _ = pipe.write_all(format!("{line}\n").as_bytes());
        }
    }

    /// Wait for the supervisor to end.
    fn wait(&mut self) {
        if let Some((mut supervisor, pipe)) = self.supervisor.take() {
            drop(pipe);
            let _ = supervisor.wait();
        }
    }
}

/// Start `cmd` with a pipe for each standard stream, and without a supervisor.
fn piped(cmd: &mut Command) -> io::Result<Supervised> {
    let (stdout, out) = Output::new()?;
    let (stderr, err) = Output::new()?;
    let child = cmd.stdin(Stdio::piped()).stdout(out).stderr(err).spawn();
    // `cmd` keeps its ends of the pipes open until it gets others.
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    Ok(Supervised {
        child: child?,
        stdout,
        stderr,
        #[cfg(unix)]
        supervisor: None,
    })
}

/// Whether the system can find and run `program`: a path, or a name on `PATH`.
#[cfg(unix)]
fn runs(program: &OsStr) -> bool {
    let executable = |p: &Path| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if Path::new(program).components().count() > 1 {
        return executable(Path::new(program));
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| executable(&dir.join(program)))
}

/// `cmd` run through [`COMMAND`], in a separate process group.
#[cfg(unix)]
fn through_script(cmd: &Command) -> Command {
    let mut out = Command::new("sh");
    out.args(["-c", COMMAND])
        .arg(cmd.get_program())
        .args(cmd.get_args())
        .process_group(0);
    for (name, value) in cmd.get_envs() {
        match value {
            Some(value) => out.env(name, value),
            None => out.env_remove(name),
        };
    }
    if let Some(dir) = cmd.get_current_dir() {
        out.current_dir(dir);
    }
    out
}

#[cfg(not(unix))]
impl Supervised {
    /// Start `cmd` with a pipe for each standard stream.
    pub fn spawn(cmd: &mut Command) -> io::Result<Self> {
        piped(cmd)
    }

    /// The command has finished, so there is nothing to end. Return its stdout
    /// and stderr.
    pub fn done(mut self) -> (Output, Output) {
        self.stdout.mark();
        self.stderr.mark();
        (self.stdout, self.stderr)
    }

    /// End the command and every process that it started. `Child::kill` alone
    /// would end only the shell of an entry of a hooks file.
    pub fn kill(mut self) {
        let _ = Command::new("taskkill")
            .args(["/PID", &self.child.id().to_string(), "/T", "/F"])
            .output();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
