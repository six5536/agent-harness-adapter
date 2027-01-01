//! `agent-harness-adapter hook` bridges a harness's hook to a command that
//! follows the hook contract. The contract is Claude Code's protocol: the
//! command reads Claude Code's input on stdin, and answers with its exit code,
//! stdout, and stderr. With `--hooks`, the matching entries of a hooks file run
//! instead of a command (`dispatch.rs`).

use std::{
    ffi::{OsStr, OsString},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

use agent_harness_adapter_core::{
    Harness,
    cli::EXIT_ERRORS,
    harness,
    hook::{Answer, Event, HookInput, ToolKind, emit, wire},
    integration::Background,
};
use clap::Args;
use serde_json::Value;

use crate::{background, dispatch, output, supervisor::Supervised};

/// `agent-harness-adapter hook`.
#[derive(Debug, Args)]
pub struct HookArgs {
    /// The tool's name in messages (default: the command's name).
    #[arg(long, value_name = "NAME")]
    pub tool: Option<String>,
    /// Run the command only for tool calls of this kind (shell, read,
    /// write, mcp, other). Allow the other calls without running it.
    #[arg(long, value_name = "KIND", value_parser = parse_kind)]
    pub tools: Option<ToolKind>,
    /// Run the matching entries of this hooks file, in Claude Code's format,
    /// instead of a command. A relative path is looked for from the hook's
    /// working directory upwards, or, in OpenCode and Kilo Code, in the project
    /// of the plugin that runs the hook, and `~/` is the home directory.
    #[arg(long, value_name = "PATH", conflicts_with_all = ["tool", "tools", "command"])]
    pub hooks: Option<String>,
    /// Run the command, or, with `--hooks`, only the Nth of the event's `async`
    /// entries, as a background hook: the harness gets the output and the exit
    /// code unchanged. Give N with `--hooks`, but not with a command.
    #[arg(long, value_name = "N", num_args = 0..=1, value_parser = clap::value_parser!(u32).range(1..))]
    #[expect(
        clippy::option_option,
        reason = "clap's type for an option whose value is optional"
    )]
    pub background: Option<Option<u32>>,
    /// Like `--background N`, for the event's `asyncRewake` entries, which
    /// wake the agent when they exit with the code 2.
    // clap doesn't apply `requires` when the command, which `--hooks` excludes,
    // is present.
    #[arg(long, value_name = "N", requires = "hooks", conflicts_with_all = ["background", "command"], value_parser = clap::value_parser!(u32).range(1..))]
    pub wake: Option<u32>,
    /// The harness that runs the hook, for example claude.
    pub harness: String,
    /// The event, for example pre-tool.
    pub event: String,
    /// The command and its arguments, after `--`. Not with `--hooks`.
    #[arg(last = true, required_unless_present = "hooks", value_name = "COMMAND")]
    pub command: Vec<OsString>,
}

/// Run one hook: pass the process's stdin to the command or to the entries
/// of the hooks file, and give their answer back in the harness's form, or, for
/// a background hook, the command's output unchanged. Returns the exit code.
///
/// An error of this command itself allows with a note, or exits with the code 1,
/// never 2, because a harness reads a hook's exit code 2 as a block, and a
/// broken hook must not block the agent. An input that doesn't parse is denied,
/// because the hook can't check the tool call.
pub fn run(args: &HookArgs) -> io::Result<u8> {
    let (mut out, mut err) = (io::stdout().lock(), io::stderr().lock());
    let Some((h, event)) = target(args, &mut err)? else {
        // A harness that is still writing the input would get an error.
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
        return Ok(EXIT_ERRORS);
    };
    let input = HookInput::read(h.as_ref(), event, io::stdin());
    let only = match (args.background, args.wake) {
        (Some(Some(n)), _) => Some((Background::Run, n)),
        (_, Some(n)) => Some((Background::Wake, n)),
        _ => None,
    };
    let wrong = match (&args.hooks, args.background) {
        (Some(_), Some(None)) => Some("with `--hooks`, `--background` needs an entry's number"),
        (None, Some(Some(_))) => Some("`--background` takes a number only with `--hooks`"),
        _ => None,
    };
    if let Some(wrong) = wrong {
        writeln!(err, "error: {wrong}")?;
        return Ok(EXIT_ERRORS);
    }
    match &args.hooks {
        Some(hooks) => {
            dispatch::dispatch(hooks, only, h.as_ref(), event, &input, &mut out, &mut err)
        }
        None => bridge(args, h.as_ref(), event, &input, &mut out, &mut err),
    }
}

/// The harness and the event given in `args`. If either is unknown, write an
/// `error:` line on stderr and return `None`.
fn target(
    args: &HookArgs,
    stderr: &mut impl Write,
) -> io::Result<Option<(std::sync::Arc<dyn Harness>, Event)>> {
    let Some(h) = harness::find(&args.harness) else {
        writeln!(stderr, "error: no harness named `{}`", args.harness)?;
        return Ok(None);
    };
    match args.event.parse() {
        Ok(e) => Ok(Some((h, e))),
        Err(e) => {
            writeln!(stderr, "error: {e}")?;
            Ok(None)
        }
    }
}

fn bridge(
    args: &HookArgs,
    h: &dyn Harness,
    event: Event,
    input: &HookInput,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<u8> {
    let tool = args.tool.clone().unwrap_or_else(|| name(&args.command[0]));
    let background = args.background.is_some();
    if background && background::waits(h, event, input) {
        return allow(h, event, &tool, None, stdout, stderr);
    }
    if other_kind(args.tools, input) {
        return if background {
            background::allow(None, stderr)
        } else {
            allow(h, event, &tool, None, stdout, stderr)
        };
    }
    if let Some(denial) = input.denial(h).filter(|_| !background) {
        return answer(h, event, &tool, denial, stdout, stderr);
    }
    let program = &args.command[0];
    // The command needs no shell, because the harness already ran the hook's
    // command line through one.
    let mut cmd = Command::new(resolve(program));
    cmd.args(&args.command[1..]);
    let run = if background {
        background::run
    } else {
        run_child
    };
    match run(&mut cmd, &stdin_text(h, input), None) {
        Err(reason) => {
            let reason = format!(
                "{tool}: could not run `{}`: {reason}\n",
                program.to_string_lossy()
            );
            if background {
                background::allow(Some(&reason), stderr)
            } else {
                allow(h, event, &tool, Some(reason), stdout, stderr)
            }
        }
        // The harnesses with background hooks read the same fields of the output
        // as Claude Code, so a background hook's output needs no translation.
        Ok(ran) if background || h.id() == "claude" => pass_through(&ran, stdout, stderr),
        Ok(ran) => {
            let reply = read(event, &tool, &ran);
            for d in &reply.dropped {
                writeln!(stderr, "{tool}: {d} is not supported by {}", h.id())?;
            }
            answer(h, event, &tool, reply.answer, stdout, stderr)
        }
    }
}

/// The contract's input for `input`, as one JSON line.
pub(crate) fn stdin_text(h: &dyn Harness, input: &HookInput) -> String {
    let mut json = wire::input_json(h, input).to_string();
    json.push('\n');
    json
}

/// A command's answer, read by the rules of the contract. If the command
/// exits with a code other than 0 or 2 and writes nothing on stderr, an
/// allowing answer gets a note with the tool's name and the exit code, so
/// that the user sees why the hook allowed.
pub(crate) fn read(event: Event, tool: &str, ran: &Ran) -> wire::Reply {
    let mut reply = wire::parse_answer(event, ran.exit, &ran.stdout, &ran.stderr);
    if !matches!(ran.exit, 0 | 2)
        && ran.stderr.trim().is_empty()
        && let Answer::Allow { stderr } = &mut reply.answer
    {
        *stderr = Some(format!("{tool}: exited with {}\n", ran.exit));
    }
    reply
}

/// Pass the command's stderr, stdout, and exit code to the harness unchanged,
/// for Claude Code and for a background hook. An exit code outside 0 to 255
/// becomes 1.
pub(crate) fn pass_through(
    ran: &Ran,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<u8> {
    stderr.write_all(ran.stderr.as_bytes())?;
    stdout.write_all(ran.stdout.as_bytes())?;
    stdout.flush()?;
    Ok(u8::try_from(ran.exit).unwrap_or(1))
}

/// Emit `answer` in the harness's form. If the harness can't express the
/// answer at `event`, write a note on stderr and allow instead.
pub(crate) fn answer(
    h: &dyn Harness,
    event: Event,
    tool: &str,
    answer: Answer,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<u8> {
    let answer = if h.answer(event, &answer).is_err() {
        writeln!(
            stderr,
            "{tool}: {} at {event} is not supported by {}",
            answer.as_str(),
            h.id()
        )?;
        Answer::Allow { stderr: None }
    } else {
        answer
    };
    emit(
        h,
        event,
        Ok::<_, std::convert::Infallible>(answer),
        stdout,
        stderr,
    )
}

/// Allow in the harness's form, with `note` on stderr.
pub(crate) fn allow(
    h: &dyn Harness,
    event: Event,
    tool: &str,
    note: Option<String>,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<u8> {
    answer(
        h,
        event,
        tool,
        Answer::Allow { stderr: note },
        stdout,
        stderr,
    )
}

/// Whether `input` is a tool call of a kind other than `tools`.
fn other_kind(tools: Option<ToolKind>, input: &HookInput) -> bool {
    matches!((tools, &input.tool), (Some(k), Some(t)) if t.kind != k)
}

/// Parse the value of `--tools`, the name of a tool kind.
fn parse_kind(s: &str) -> Result<ToolKind, String> {
    serde_json::from_value(Value::String(s.into()))
        .map_err(|_| format!("no tool kind `{s}`: shell, read, write, mcp or other"))
}

/// What a command did: its exit code (1 when killed) and its output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ran {
    pub exit: i32,
    pub stdout: String,
    pub stderr: String,
}

/// How long a hook waits, after its command has ended, for a process left
/// running by the command to close the output. Claude Code waits for at most
/// the same time, and also leaves the process running, because a hook can start
/// a server on purpose.
const OUTPUT_LIMIT: Duration = Duration::from_secs(10);

/// The same limit for a command that has already answered. Only the rest of the
/// text on stderr can still come, such as from `exec 2> >(tee log >&2)`.
const ANSWERED_LIMIT: Duration = Duration::from_secs(1);

/// Run `cmd` with `input` on its stdin. If it runs past `timeout`, kill it
/// with every process that it started, and return an error. If this process
/// ends first, they end too (`supervisor.rs`). After the command has ended, its
/// exit code and its own output count, even if a process that it left running
/// keeps the output open.
pub(crate) fn run_child(
    cmd: &mut Command,
    input: &str,
    timeout: Option<Duration>,
) -> Result<Ran, String> {
    run_until(cmd, input, timeout, true)
}

/// [`run_child`], where the agent waits for the hook only if `waits` is set. If
/// not, the output counts until each process has closed it, or until `timeout`.
pub(crate) fn run_until(
    cmd: &mut Command,
    input: &str,
    timeout: Option<Duration>,
    waits: bool,
) -> Result<Ran, String> {
    let mut supervised = Supervised::spawn(cmd).map_err(|e| e.to_string())?;
    let child = &mut supervised.child;
    // On a separate thread, so that a command that answers before it reads all
    // its input can't deadlock on a full pipe.
    let written = feed(child.stdin.take().expect("piped"), input.to_string());
    let deadline = timeout.map(|t| Instant::now() + t);
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            supervised.kill();
            return Err(format!(
                "timed out after {}s",
                timeout.unwrap_or_default().as_secs()
            ));
        }
        thread::sleep(Duration::from_millis(5));
    };
    let ended = Instant::now();
    let (stdout, stderr) = supervised.done();
    let exit = status.code().unwrap_or(1);
    let (own, reason) = (stdout.own(), stderr.own());
    let json = waits && exit == 0 && is_json_answer(&own);
    let answered = json || (exit == 2 && !reason.trim().is_empty());
    let wait = if answered {
        ANSWERED_LIMIT
    } else {
        OUTPUT_LIMIT
    };
    let most = waits.then_some(ended + wait);
    let limit = deadline.into_iter().chain(most).min();
    // A process left running can also read the input, or keep it open without
    // reading.
    output::wait(&written, limit);
    let all = stdout.until(limit);
    Ok(Ran {
        exit,
        // Later output could only spoil the JSON, such as a server's log line
        // after a denial.
        stdout: if json { own } else { all },
        stderr: stderr.until(limit),
    })
}

/// Write `input` to `stdin` on a separate thread, which drops the sender of the
/// returned channel when it ends.
fn feed(mut stdin: impl Write + Send + 'static, input: String) -> Receiver<()> {
    let (writing, written) = mpsc::channel();
    thread::spawn(move || {
        let _writing = writing;
        let _ = stdin.write_all(input.as_bytes());
    });
    written
}

/// Whether `stdout` is one JSON object, which is an answer. Any text after the
/// object makes it plain text.
fn is_json_answer(stdout: &str) -> bool {
    wire::parse_answer_json(stdout.trim()).is_ok_and(|v| v.is_object())
}

/// The command's name, for messages: its file name without extension.
fn name(program: &OsString) -> String {
    Path::new(program)
        .file_stem()
        .map_or_else(|| program.to_string_lossy(), |s| s.to_string_lossy())
        .into_owned()
}

/// The program to start. On Windows, a bare name is looked up on `PATH` with
/// each `PATHEXT` extension, so that an npm `.cmd` shim runs. `Command`
/// alone finds only `.exe`. A name with an extension or a directory, a name
/// not found, and any name on another system are used as given.
fn resolve(program: &OsString) -> PathBuf {
    let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    let path = std::env::var_os("PATH").unwrap_or_default();
    resolve_in(program, cfg!(windows), &path, &exts)
}

/// [`resolve`], with the operating system, `PATH`, and `PATHEXT` given as
/// arguments.
fn resolve_in(program: &OsString, windows: bool, path: &OsStr, exts: &str) -> PathBuf {
    let given = PathBuf::from(program);
    if !windows || given.extension().is_some() || given.components().count() > 1 {
        return given;
    }
    let base = given.display().to_string();
    std::env::split_paths(path)
        .flat_map(|dir| {
            exts.split(';')
                .filter(|e| !e.is_empty())
                .map(|e| dir.join(format!("{base}{e}")))
                .collect::<Vec<_>>()
        })
        .find(|p| p.is_file())
        .unwrap_or(given)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_programs() {
        assert_eq!(name(&"/usr/bin/mytool".into()), "mytool");
        assert_eq!(name(&"mytool.cmd".into()), "mytool");
        if !cfg!(windows) {
            assert_eq!(resolve(&"mytool".into()), PathBuf::from("mytool"));
        }
    }

    #[test]
    fn only_one_json_object_is_a_json_answer() {
        for text in ["{}", " {\"reason\": \"no \\ud83d\"}\n"] {
            assert!(is_json_answer(text), "{text}");
        }
        for text in ["", "1", "{", "{}\nlistening", "text"] {
            assert!(!is_json_answer(text), "{text}");
        }
    }

    #[test]
    fn windows_finds_a_bare_name_with_its_extension_on_the_path() {
        let dir = std::env::temp_dir().join(format!("aha-resolve-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mytool.CMD"), "").unwrap();
        let path = std::env::join_paths([dir.join("none"), dir.clone()]).unwrap();
        let exts = ".EXE;.CMD;";
        let found = |p: &str| resolve_in(&p.into(), true, &path, exts);
        assert_eq!(found("mytool"), dir.join("mytool.CMD"));
        // A name with an extension or a directory, or not found: as given.
        assert_eq!(found("mytool.exe"), PathBuf::from("mytool.exe"));
        assert_eq!(found("bin/mytool"), PathBuf::from("bin/mytool"));
        assert_eq!(found("other"), PathBuf::from("other"));
        assert_eq!(
            resolve_in(&"mytool".into(), false, &path, exts),
            PathBuf::from("mytool")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
