//! `agent-harness-adapter hook --hooks PATH HARNESS EVENT` runs the matching
//! entries of a hooks file, in Claude Code's format, when the hook fires. It
//! runs each entry through the shell with the hook contract's input, combines
//! their answers, and gives the result back in the harness's form. With
//! `--background N` or `--wake N`, it runs one background entry instead, and
//! gives the entry's output and exit code back unchanged.
//!
//! Each entry runs through the code of `bridge.rs`, so that the answer of a hook
//! is read in one way, whether it comes from a tool's command or from a hooks
//! file.

use std::{
    fmt::Write as _,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    process::Command,
    time::Duration,
};

use agent_harness_adapter_core::{
    Harness, fs,
    hook::{
        Answer, Event, HookInput, HooksFile,
        file::{DEFAULT_TIMEOUT, Entry, Group},
        wire,
    },
    integration::Background,
    manifest::{project_dirs, why_untrusted},
};
use regex::Regex;

use crate::{
    background,
    bridge::{self, Ran},
    checkout,
};

/// The name that starts each note of a dispatch on stderr.
const ME: &str = "agent-harness-adapter";

/// The environment variable set for each entry run by a dispatch. A dispatch
/// started by such an entry allows without running anything, because a hooks
/// file whose entry dispatches again would otherwise never end.
const DISPATCHING: &str = "AGENT_HARNESS_ADAPTER_DISPATCHING";

/// Dispatch one hook: `hooks` is the `--hooks` path, and `input` the harness's
/// input. `only` gives a kind of background entry, and a place, counted from
/// 1, among the event's entries of that kind. With `only`, that entry alone
/// runs, as a background hook. Without it, the event's ordinary entries run.
pub fn dispatch(
    hooks: &str,
    only: Option<(Background, u32)>,
    h: &dyn Harness,
    event: Event,
    input: &HookInput,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> io::Result<u8> {
    if only.is_some() && background::waits(h, event, input) {
        return bridge::allow(h, event, ME, None, stdout, stderr);
    }
    let denial = input.denial(h).filter(|_| only.is_none());
    // Without the tool, every matcher could match. The input also gives the
    // folder in which the search for the hooks file starts, so a search without
    // it can miss the file.
    if input.tool.is_none()
        && let Some(denial) = denial
    {
        return bridge::answer(h, event, ME, denial, stdout, stderr);
    }
    let cwd = working_dir(input);
    let allow = |why: String, stdout: &mut _, stderr: &mut _| {
        let note = format!("{ME}: {why}\n");
        if only.is_some() {
            background::allow(Some(&note), stderr)
        } else {
            bridge::allow(h, event, ME, Some(note), stdout, stderr)
        }
    };
    if std::env::var_os(DISPATCHING).is_some() {
        let why = format!("{hooks} is not dispatched from inside a dispatch");
        return allow(why, stdout, stderr);
    }
    if let Some(denial) = lost_folder(hooks, h, input, &cwd).filter(|_| only.is_none()) {
        return bridge::answer(h, event, ME, denial, stdout, stderr);
    }
    let (file, project) = match find(hooks, input.root.as_deref(), &cwd) {
        Ok(found) => found,
        // Another user can plant a file that isn't trusted. A denial would let
        // that user stop every tool call.
        Err(why) => return allow(why, stdout, stderr),
    };
    let parsed = match HooksFile::read(&file) {
        Ok(Some(f)) => f,
        Ok(None) => HooksFile::default(),
        Err(e) => return allow(e.to_string(), stdout, stderr),
    };
    let picked: Vec<(&Group, &Entry)> = match only {
        None => parsed.entries(event, None).collect(),
        Some((kind, n)) => parsed
            .entries(event, Some(kind))
            .skip(n as usize - 1)
            .take(1)
            .collect(),
    };
    let subject = subject(h, event, input);
    let mut entries = Vec::new();
    let mut broken = Vec::new();
    for (group, entry) in picked {
        let matcher = group.matcher.as_deref();
        match matches(matcher, subject.as_deref()) {
            Ok(true) => entries.push(entry),
            Ok(false) => {}
            Err(_) if broken.contains(&matcher) => {}
            Err(e) => {
                broken.push(matcher);
                writeln!(
                    stderr,
                    "{ME}: matcher `{}` is not a regular expression: {e}",
                    matcher.unwrap_or_default()
                )?;
            }
        }
    }
    if only.is_some() && entries.is_empty() {
        return background::allow(None, stderr);
    }
    if let Some(denial) = denial.filter(|_| !entries.is_empty()) {
        return bridge::answer(h, event, ME, denial, stdout, stderr);
    }
    let json = bridge::stdin_text(h, input);
    let runner = if only.is_some() {
        background::run
    } else {
        bridge::run_child
    };
    let run = |e: &Entry| run_entry(e, &json, &cwd, &project, runner);
    if entries.len() == 1 && (only.is_some() || h.id() == "claude") {
        return match run(entries[0]) {
            Ok(ran) => bridge::pass_through(&ran, stdout, stderr),
            Err(why) => {
                let why = format!("`{}`: {why}", command(entries[0]));
                writeln!(stderr, "{ME}: {why}")?;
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

/// The subject that a group's matcher must match at `event` ([`matches()`]).
fn subject(h: &dyn Harness, event: Event, input: &HookInput) -> Option<String> {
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
    match event {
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
    }
}

/// Run `entries` in order, and combine their answers. The first deny or
/// continue stops the run and is the answer. Otherwise, the answer is the
/// entries' contexts joined by a blank line, or, with no context, an allow
/// with every entry's stderr.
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

/// The folder of `input` in which the agent works, or this process's own if the
/// input has none that exists.
fn working_dir(input: &HookInput) -> PathBuf {
    input
        .cwd
        .as_deref()
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The denial of a call when no file is found at the relative path `hooks`, and
/// `input` has a folder that doesn't exist and whose path contains U+FFFD, which
/// replaces what isn't valid Unicode. The path of the real folder is lost, so
/// the search doesn't show that there is no hook.
fn lost_folder(hooks: &str, h: &dyn Harness, input: &HookInput, cwd: &Path) -> Option<Answer> {
    let folder = [&input.cwd, &input.root]
        .into_iter()
        .filter_map(|dir| dir.as_deref())
        .find(|dir| dir.contains(char::REPLACEMENT_CHARACTER) && !Path::new(dir).is_dir())?;
    if !is_relative(hooks) || locate(hooks, cwd, fs::home_dir().as_deref()).is_some() {
        return None;
    }
    let mut unread = input.clone();
    unread.parse_error = Some(format!("the folder `{folder}` isn't valid Unicode"));
    unread.denial(h)
}

/// The hooks file at the path `hooks`, and the project directory given to the
/// entries as `CLAUDE_PROJECT_DIR`, or the reason why the file wasn't found or
/// isn't used. A relative path is looked for only in the hook input's `root`
/// when [`project_root`] accepts it, and otherwise from `cwd` upwards
/// ([`locate`]).
fn find(hooks: &str, root: Option<&str>, cwd: &Path) -> Result<(PathBuf, PathBuf), String> {
    let home = fs::home_dir();
    let root = root.filter(|_| is_relative(hooks));
    if let Some(root) = project_root(root, cwd, home.as_deref()) {
        let file = root.join(hooks);
        return if file.is_file() {
            Ok((file, root))
        } else {
            // A search in other folders would run another project's hooks twice,
            // because that project's own plugin runs them too.
            Err(format!("no hooks file {hooks} in {}", root.display()))
        };
    }
    let found = locate(hooks, cwd, home.as_deref())
        .ok_or_else(|| format!("no hooks file {hooks} at or above {}", cwd.display()))?;
    // Claude Code's `cwd` follows the agent, even into a folder that the agent
    // made as another user, such as root in a container. `CLAUDE_PROJECT_DIR`
    // still gives the folder in which the user started the session.
    let session = std::env::var_os("CLAUDE_PROJECT_DIR").map(PathBuf::from);
    let session = session.as_deref().filter(|dir| dir.is_absolute());
    let starts: Vec<&Path> = std::iter::once(cwd).chain(session).collect();
    accept(hooks, found, &starts, |start, dir, path| {
        why_untrusted(start, home.as_deref(), dir, path)
    })
}

/// `found`, the file and the directory that [`locate`] gives for the path
/// `hooks`, or the reason why the file isn't used. `distrust` gives that reason
/// for a start, a directory, and a path relative to the directory. The file is
/// used when `distrust` gives no reason for at least one of the `starts`. Only a
/// relative path is checked, because the user chose the file at any other path.
fn accept(
    hooks: &str,
    found: (PathBuf, PathBuf),
    starts: &[&Path],
    distrust: impl Fn(&Path, &Path, &Path) -> Option<String>,
) -> Result<(PathBuf, PathBuf), String> {
    let (file, dir) = &found;
    if !is_relative(hooks) {
        return Ok(found);
    }
    // The reasons for all the starts, or `None` when one of them has none.
    let reasons: Option<Vec<String>> = starts
        .iter()
        .map(|start| distrust(start, dir, Path::new(hooks)))
        .collect();
    match reasons.and_then(|why| why.into_iter().next()) {
        None => Ok(found),
        Some(why) => Err(format!("{} is not used, because {why}", file.display())),
    }
}

/// Whether `hooks` is a path relative to a project, and not one under `~/` or
/// an absolute one.
fn is_relative(hooks: &str) -> bool {
    !hooks.starts_with("~/") && !Path::new(hooks).is_absolute()
}

/// The hook input's `root`, as the plugin sent it, when it is the absolute
/// path of `cwd`, a directory above it, or the home directory, so that a wrong
/// value never selects an unrelated project. OpenCode and Kilo Code run the
/// plugins of every project from the session's folder upwards, and each plugin
/// sends the folder of its own project. A `root` in another checkout of the
/// session's repository gives `None`, because the hooks there would change
/// that checkout, not the session's. The dispatcher then searches from `cwd`
/// rather than run nothing, because git can ignore the worktree's plugin, and
/// no other plugin then runs the worktree's hooks.
///
/// The result isn't a resolved path, because on Windows such a path starts with
/// `\\?\`, which `cmd` and many other programs don't accept in
/// `CLAUDE_PROJECT_DIR`.
fn project_root(root: Option<&str>, cwd: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let root = Path::new(root?);
    let known = || {
        cwd.ancestors()
            .chain(home)
            .any(|dir| fs::same_dir(dir, root))
    };
    (root.is_absolute() && known() && !checkout::differ(cwd, root)).then(|| root.to_path_buf())
}

/// The hooks file at the path `hooks` and its project directory, or `None` if
/// the file doesn't exist. A path under `~/` is in the home directory, and an
/// absolute path is used as it is, both with `cwd` as the project directory. A
/// relative path is looked for from `cwd` up to the repository's root, or,
/// outside git, up to the first directory that has the path's first part other
/// than `.`, such as `.agents`. The project directory is then the one in which
/// the path is found. The search stops below the home directory, so that it
/// never uses the user's own hooks as a project's.
fn locate(hooks: &str, cwd: &Path, home: Option<&Path>) -> Option<(PathBuf, PathBuf)> {
    if !is_relative(hooks) {
        let file = match hooks.strip_prefix("~/") {
            Some(rest) => home?.join(rest),
            None => PathBuf::from(hooks),
        };
        return file.is_file().then(|| (file, cwd.to_path_buf()));
    }
    let path = Path::new(hooks);
    // Every directory contains `.`, so a leading `./` doesn't show where the
    // project is.
    let first = path.components().find(|c| *c != Component::CurDir)?;
    project_dirs(cwd, home, &first.as_os_str().to_string_lossy())
        .into_iter()
        .map(|dir| (dir.join(path), dir))
        .find(|(file, _)| file.is_file())
}

/// Run one entry through the shell in `cwd`, with `input` on its stdin,
/// `CLAUDE_PROJECT_DIR` set to `project`, and [`DISPATCHING`] set. It needs a
/// shell, because an entry is a command line written for Claude Code, which also
/// runs it through one. `run` starts the shell, and gets the entry's timeout.
fn run_entry(
    e: &Entry,
    input: &str,
    cwd: &Path,
    project: &Path,
    run: fn(&mut Command, &str, Option<Duration>) -> Result<Ran, String>,
) -> Result<Ran, String> {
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
    run(&mut cmd, input, Some(timeout))
}

fn command(e: &Entry) -> &str {
    e.command.as_deref().unwrap_or_default()
}

#[cfg(test)]
mod tests;
