//! `agent-harness-adapter hook --hooks PATH HARNESS EVENT` runs the matching
//! entries of a hooks file, in Claude Code's format, when the hook fires. It
//! runs each entry through the shell with the hook contract's input, combines
//! their answers, and gives the result back in the harness's form
//! (`AHA-4.1`).

use std::{
    fmt::Write as _,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use agent_harness_adapter_core::{
    Harness, fs,
    hook::{
        Answer, Event, HooksFile,
        file::{DEFAULT_TIMEOUT, Entry},
        wire,
    },
    manifest::project_dirs,
};
use regex::Regex;

use crate::bridge::{self, Ran};

/// The name that starts each note of a dispatch on stderr.
const ME: &str = "agent-harness-adapter";

/// The environment variable set for each entry run by a dispatch. A dispatch
/// started by such an entry allows without running anything, because a hooks
/// file whose entry dispatches again would otherwise never end.
const DISPATCHING: &str = "AGENT_HARNESS_ADAPTER_DISPATCHING";

/// Dispatch one hook: `hooks` is the `--hooks` path, `text` the harness's
/// input.
// sokf-implements: AHA-10_AC-1
// sokf-implements: AHA-10_AC-6
pub fn dispatch(
    hooks: &str,
    h: &dyn Harness,
    event: Event,
    text: &str,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<u8> {
    let input = bridge::parse(h, event, text);
    let cwd = input
        .cwd
        .as_deref()
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let allow = |why: String| Answer::Allow {
        stderr: Some(format!("{ME}: {why}\n")),
    };
    // sokf-implements: AHA-10_AC-7
    if std::env::var_os(DISPATCHING).is_some() {
        let a = allow(format!("{hooks} is not dispatched from inside a dispatch"));
        return bridge::answer(h, event, ME, a, stdout, stderr);
    }
    let Some(file) = locate(hooks, &cwd, fs::home_dir().as_deref()) else {
        let a = allow(format!(
            "no hooks file {hooks} at or above {}",
            cwd.display()
        ));
        return bridge::answer(h, event, ME, a, stdout, stderr);
    };
    let parsed = match HooksFile::read(&file) {
        Ok(Some(f)) => f,
        Ok(None) => HooksFile::default(),
        Err(e) => return bridge::answer(h, event, ME, allow(e.to_string()), stdout, stderr),
    };
    // sokf-implements: AHA-10_AC-8
    // Take the tool's Claude Code name from the harness that parsed the
    // input, because the Cursor CLI runs Claude Code's hooks with its own
    // input.
    let parser = agent_harness_adapter_core::harness::find(&input.harness);
    let named_by = parser.as_deref().unwrap_or(h);
    let tool = input.tool.as_ref().map(|t| named_by.claude_tool(t).name);
    // At a sub-agent's start and stop, a matcher must match the sub-agent's
    // type, as in Claude Code, and an absent type counts as an empty one. At
    // a session's start, at its end, and before a compaction, a matcher must
    // match the input's `source`, `reason`, or `trigger`, as in Claude Code,
    // but only when the field's value is one of Claude Code's. Otherwise
    // every group runs, because another harness can give the field other
    // values, which a matcher written for Claude Code never matches.
    let known = |key: &str, values: &[&str]| {
        input
            .raw
            .get(key)
            .and_then(|v| v.as_str())
            .filter(|v| values.contains(v))
            .map(str::to_string)
    };
    let subject = match event {
        Event::SubagentStart | Event::SubagentStop => {
            Some(input.agent_type.clone().unwrap_or_default())
        }
        Event::SessionStart => known("source", &["startup", "resume", "clear", "compact", "fork"]),
        Event::SessionEnd => known(
            "reason",
            &[
                "clear",
                "resume",
                "logout",
                "prompt_input_exit",
                "bypass_permissions_disabled",
                "other",
            ],
        ),
        Event::PreCompact => known("trigger", &["manual", "auto"]),
        _ => tool,
    };
    let mut entries = Vec::new();
    for group in parsed.groups(event) {
        match matches(group.matcher.as_deref(), subject.as_deref()) {
            Ok(true) => entries.extend(group.hooks.iter().filter(|e| e.dispatched())),
            Ok(false) => {}
            Err(e) => writeln!(
                stderr,
                "{ME}: matcher `{}` is not a regular expression: {e}",
                group.matcher.as_deref().unwrap_or_default()
            )?,
        }
    }
    let project = project_dir(hooks, &file, &cwd);
    let json = bridge::stdin_text(h, &input);
    let run = |e: &Entry| run_entry(e, &json, &cwd, &project);
    if h.id() == "claude" && entries.len() == 1 {
        // sokf-implements: AHA-10_AC-4
        return match run(entries[0]) {
            Ok(ran) => bridge::pass_through(&ran, stdout, stderr),
            Err(why) => {
                writeln!(stderr, "{ME}: `{}`: {why}", command(entries[0]))?;
                Ok(0)
            }
        };
    }
    let answer = combine(event, h.id(), &entries, run, stderr)?;
    if h.id() == "claude" {
        if let Answer::Allow { stderr: Some(text) } = &answer {
            stderr.write_all(text.as_bytes())?;
        }
        let json = wire::answer_json(event, &answer).unwrap_or_else(|_| serde_json::json!({}));
        writeln!(stdout, "{json}")?;
        stdout.flush()?;
        return Ok(0);
    }
    bridge::answer(h, event, ME, answer, stdout, stderr)
}

/// Run `entries` in order, and combine their answers. The first deny or
/// continue stops the run and is the answer. Otherwise, the answer is the
/// entries' contexts joined by a blank line, or, with no context, an allow
/// with every entry's stderr.
// sokf-implements: AHA-10_AC-3
fn combine(
    event: Event,
    harness: &str,
    entries: &[&Entry],
    mut run: impl FnMut(&Entry) -> Result<Ran, String>,
    stderr: &mut impl Write,
) -> io::Result<Answer> {
    let mut contexts = Vec::new();
    let mut notes = String::new();
    for e in entries {
        let ran = match run(e) {
            Ok(ran) => ran,
            Err(why) => {
                let _ = writeln!(notes, "{ME}: `{}`: {why}", command(e));
                continue;
            }
        };
        let reply = bridge::read(event, command(e), &ran);
        for d in &reply.dropped {
            writeln!(stderr, "{}: {d} is not supported by {harness}", command(e))?;
        }
        match reply.answer {
            a @ (Answer::Deny { .. } | Answer::Continue { .. }) => {
                stderr.write_all(notes.as_bytes())?;
                return Ok(a);
            }
            Answer::Context { text } => contexts.push(text),
            Answer::Allow { stderr: Some(text) } => notes.push_str(&text),
            _ => {}
        }
    }
    Ok(if contexts.is_empty() {
        Answer::Allow {
            stderr: (!notes.is_empty()).then_some(notes),
        }
    } else {
        stderr.write_all(notes.as_bytes())?;
        Answer::Context {
            text: contexts.join("\n\n"),
        }
    })
}

/// Whether a group's `matcher` matches `subject`: the Claude Code tool name,
/// a sub-agent's type, or the input's `source` at a session's start, its
/// `reason` at a session's end, or its `trigger` before a compaction, when
/// the value is one of Claude Code's. An absent or empty matcher, or `*`,
/// matches every subject. Any matcher matches an absent subject. The subject
/// is absent at a session's start, at its end, or before a compaction when
/// the field is absent or its value isn't one of Claude Code's, and at any
/// other event without a tool call, except a sub-agent's start and stop.
/// Any other matcher is a regular expression that must match the whole
/// subject.
fn matches(matcher: Option<&str>, subject: Option<&str>) -> Result<bool, regex::Error> {
    let (Some(m), Some(subject)) = (matcher.filter(|m| !m.is_empty() && *m != "*"), subject) else {
        return Ok(true);
    };
    Ok(Regex::new(&format!("^(?:{m})$"))?.is_match(subject))
}

/// The hooks file at the path `hooks`, or `None` if it doesn't exist. A path
/// under `~/` is in the home directory, and an absolute path is used as it
/// is. A relative path is looked for in the project, from `cwd` up to the
/// repository's root, or, outside git, up to the first directory that has
/// the path's first part, such as `.agents`. The search stops below the home
/// directory, so that a file outside the project never runs.
// sokf-implements: AHA-10_AC-5
fn locate(hooks: &str, cwd: &Path, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(rest) = hooks.strip_prefix("~/") {
        return Some(home?.join(rest)).filter(|p| p.is_file());
    }
    let path = Path::new(hooks);
    if path.is_absolute() {
        return Some(path.to_path_buf()).filter(|p| p.is_file());
    }
    let first = path
        .components()
        .next()?
        .as_os_str()
        .to_string_lossy()
        .into_owned();
    project_dirs(cwd, home, &first)
        .into_iter()
        .map(|d| d.join(path))
        .find(|p| p.is_file())
}

/// The project directory given to the entries as `CLAUDE_PROJECT_DIR`. For a
/// relative `hooks` path, it is the directory in which the path was found.
/// For a path under `~/` or an absolute path, it is the hook's working
/// directory.
fn project_dir(hooks: &str, file: &Path, cwd: &Path) -> PathBuf {
    if hooks.starts_with("~/") || Path::new(hooks).is_absolute() {
        return cwd.to_path_buf();
    }
    let depth = Path::new(hooks).components().count();
    file.ancestors()
        .nth(depth)
        .map_or_else(|| cwd.to_path_buf(), Path::to_path_buf)
}

/// Run one entry through the shell in `cwd`, with `input` on its stdin,
/// `CLAUDE_PROJECT_DIR` set to `project`, and [`DISPATCHING`] set. Stop it
/// after its timeout.
// sokf-implements: AHA-10_AC-2
fn run_entry(e: &Entry, input: &str, cwd: &Path, project: &Path) -> Result<Ran, String> {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.arg("/C");
        c
    } else {
        let mut c = Command::new("sh");
        c.arg("-c");
        c
    };
    cmd.arg(command(e))
        .current_dir(cwd)
        .env("CLAUDE_PROJECT_DIR", project)
        .env(DISPATCHING, "1");
    let timeout = Duration::from_secs(e.timeout.unwrap_or(DEFAULT_TIMEOUT));
    bridge::run_child(&mut cmd, input, Some(timeout))
}

fn command(e: &Entry) -> &str {
    e.command.as_deref().unwrap_or_default()
}

#[cfg(test)]
mod tests;
