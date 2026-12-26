//! `agent-harness-adapter hook` bridges a harness's hook to a command that
//! follows the hook contract (`AHA-2`). The contract is Claude Code's
//! protocol: the command reads Claude Code's input on stdin, and answers with
//! its exit code, stdout, and stderr. With `--hooks`, the matching entries of
//! a hooks file run instead of a command (`dispatch.rs`).

use std::{
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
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

use crate::{background, dispatch};

// sokf:begin args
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
    // sokf-implements: AHA-10_AC-16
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
// sokf:end args

/// Run one hook: pass the process's stdin to the command or to the entries
/// of the hooks file, and give their answer back in the harness's form, or, for
/// a background hook, the command's output unchanged. Returns the exit code.
pub fn run(args: &HookArgs) -> io::Result<u8> {
    let mut input = String::new();
    // If the harness sends nothing, or something that can't be read or
    // parsed, the command gets an input with only the harness and the event
    // (`AHA-4_AC-3`).
    let _ = io::stdin().read_to_string(&mut input);
    let (mut out, mut err) = (io::stdout().lock(), io::stderr().lock());
    let Some((h, event)) = target(args, &mut err)? else {
        return Ok(EXIT_ERRORS);
    };
    let only = match (args.background, args.wake) {
        (Some(Some(n)), _) => Some((Background::Run, n)),
        (_, Some(n)) => Some((Background::Wake, n)),
        _ => None,
    };
    // sokf-implements: AHA-4_AC-6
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
// sokf-implements: AHA-4_AC-4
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

// sokf-implements: AHA-4_AC-1
fn bridge(
    args: &HookArgs,
    h: &dyn Harness,
    event: Event,
    text: &str,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<u8> {
    let input = parse(h, event, text);
    let tool = args.tool.clone().unwrap_or_else(|| name(&args.command[0]));
    let background = args.background.is_some();
    if background && background::waits(h, event, &input) {
        return allow(h, event, &tool, None, stdout, stderr);
    }
    if other_kind(args.tools, &input) {
        return if background {
            background::allow(None, stderr)
        } else {
            allow(h, event, &tool, None, stdout, stderr)
        };
    }
    let program = &args.command[0];
    let mut cmd = Command::new(resolve(program));
    cmd.args(&args.command[1..]);
    let run = if background {
        background::run
    } else {
        run_child
    };
    match run(&mut cmd, &stdin_text(h, &input), None) {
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
/// for Claude Code (`AHA-2_AC-5`) and for a background hook. An exit code
/// outside 0 to 255 becomes 1.
// sokf-implements: AHA-2_AC-5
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
/// answer at `event`, write a note on stderr and allow instead
/// (`AHA-2_AC-4`).
// sokf-implements: AHA-2_AC-4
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
// sokf-implements: AHA-4_AC-5
fn other_kind(tools: Option<ToolKind>, input: &HookInput) -> bool {
    matches!((tools, &input.tool), (Some(k), Some(t)) if t.kind != k)
}

/// Parse the value of `--tools`, the name of a tool kind.
fn parse_kind(s: &str) -> Result<ToolKind, String> {
    serde_json::from_value(Value::String(s.into()))
        .map_err(|_| format!("no tool kind `{s}`: shell, read, write, mcp or other"))
}

/// The harness's input `text`, parsed. If it doesn't parse, an input with
/// only the harness and `event`.
// sokf-implements: AHA-4_AC-3
pub(crate) fn parse(h: &dyn Harness, event: Event, text: &str) -> HookInput {
    HookInput::parse(h, event, text).unwrap_or_else(|_| HookInput::new(h.id(), event, Value::Null))
}

// sokf:begin ran
/// What a command did: its exit code (1 when killed) and its output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ran {
    pub exit: i32,
    pub stdout: String,
    pub stderr: String,
}
// sokf:end ran

/// Run `cmd` with `input` on its stdin. If it runs past `timeout`, kill it
/// and return an error.
// sokf-implements: AHA-4_AC-2
pub(crate) fn run_child(
    cmd: &mut Command,
    input: &str,
    timeout: Option<Duration>,
) -> Result<Ran, String> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().expect("piped");
    let input = input.to_string();
    // Write stdin, and read stdout and stderr, on separate threads, so that a
    // command that answers before it reads all its input can't deadlock on a
    // full pipe.
    let writer = thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let drain = |mut r: Box<dyn Read + Send>| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = r.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    };
    let out = drain(Box::new(child.stdout.take().expect("piped")));
    let err = drain(Box::new(child.stderr.take().expect("piped")));
    let deadline = timeout.map(|t| Instant::now() + t);
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "timed out after {}s",
                timeout.unwrap_or_default().as_secs()
            ));
        }
        thread::sleep(Duration::from_millis(5));
    };
    let _ = writer.join();
    Ok(Ran {
        exit: status.code().unwrap_or(1),
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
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
