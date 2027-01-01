//! The JSON glue shared by the language bindings. It takes a manifest and
//! returns each result as JSON, parses a hook's input and writes its answer
//! by the hook contract, and gives the schemas. Each error is the library's
//! message, which the binding raises.
//!
//! Every conversion to and from JSON is here, and the two native layers only pass
//! strings, so that both bindings give the same result for the same call.
//! `pythonize` and napi's conversion of objects would each add a dependency and a
//! second converter.
//!
//! Export a new function from both `_native` and the addon, wrap it in both the
//! Python package and the Node.js module, and declare it in `index.d.ts`, because
//! no test compares the functions of the two bindings.

use std::path::PathBuf;

use agent_harness_adapter_core::{
    BlockOrder, Force, InstallResult, Request, Scope, cli, follow as kit_follow, fs,
    harness::{self, keep_instructions as kit_keep},
    hook::{Answer, Event, HookInput, Output, wire},
    manifest::{self, Asked, Change, Manifest, ManifestTool, Setup},
};
use serde::Deserialize;
pub use serde_json::Value;
use serde_json::json;

/// The version of the manifest format read by the bindings.
pub const MANIFEST_VERSION: u64 = manifest::VERSION;

/// Where a manifest comes from.
#[derive(Debug, Clone)]
pub enum Source {
    /// A file: TOML, or JSON when it ends in `.json`.
    Path(PathBuf),
    /// A manifest as JSON. The paths of its TEXT files and SOURCES are
    /// relative to the working directory.
    Json(Value),
    /// The CONFIG, found as `agent-harness-adapter` finds it.
    Config,
}

/// The options of [`install`], [`uninstall`], [`status`], [`edits`], and
/// [`keep_instructions`], as the bindings pass them.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// Harness ids, or `all`.
    pub harnesses: Vec<String>,
    /// `project` (default), `user`, or `local`.
    pub scope: Option<String>,
    /// The project directory (default: the CONFIG's project for
    /// [`Source::Config`] outside user scope, else the working directory).
    pub root: Option<PathBuf>,
    /// The home directory (default: `HOME`, else `USERPROFILE`).
    pub home: Option<PathBuf>,
    /// Overwrite parts edited by hand: `true` for every part not declined,
    /// or the parts named.
    pub force: ForceOption,
}

/// `force` as the bindings pass it: a switch, or a list of part names.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum ForceOption {
    /// `true` for every part not declined, `false` for none.
    Switch(bool),
    /// The parts named.
    Parts(Vec<String>),
}

impl Default for ForceOption {
    fn default() -> Self {
        ForceOption::Switch(false)
    }
}

impl Options {
    /// `text` (a JSON object) as options.
    pub fn parse(text: &str) -> Result<Options> {
        serde_json::from_str(text).map_err(|e| format!("options: {e}"))
    }
}

type Result<T> = std::result::Result<T, String>;

/// `text` as JSON.
pub fn value(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|e| format!("manifest: {e}"))
}

fn msg(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The setup of `source` at the options' scope.
fn setup(source: Source, o: &Options) -> Result<Setup> {
    let cwd = std::env::current_dir().map_err(msg)?;
    let scope: Scope = o
        .scope
        .as_deref()
        .unwrap_or("project")
        .parse()
        .map_err(msg)?;
    let home = o
        .home
        .clone()
        .or_else(fs::home_dir)
        .ok_or("no home directory: set HOME or pass home")?;
    let manifest = match source {
        Source::Path(p) => Manifest::load(&p),
        Source::Json(v) => Manifest::from_json(v, &cwd, "manifest"),
        Source::Config => {
            return Setup::find(scope, o.root.as_deref(), &cwd, &home)
                .map_err(msg)?
                .ok_or_else(|| "no config: run agent-harness-adapter install".into());
        }
    };
    let root = o.root.clone().unwrap_or(cwd);
    let tool = ManifestTool::new(manifest.map_err(msg)?, root, home);
    Ok(Setup::new(tool, scope))
}

fn to_json(result: &InstallResult) -> Result<Value> {
    serde_json::to_value(result).map_err(msg)
}

/// Install `source`'s integration for `options.harnesses`. From the config,
/// add the harnesses to its list, and make the setup match the list. When the
/// options name none, follow the list as it is.
pub fn install(source: Source, options: &Options) -> Result<Value> {
    let mut setup = setup(source, options)?;
    let force = match &options.force {
        ForceOption::Switch(true) => Force::All,
        ForceOption::Switch(false) => Force::None,
        ForceOption::Parts(parts) => Force::parts(parts.iter().cloned()),
    };
    let asked = if options.harnesses.is_empty() && setup.config().is_some() {
        Asked::Plain
    } else {
        Asked::Named(&options.harnesses)
    };
    let change = match setup.plan_install(asked).map_err(msg)? {
        Some(change) => change,
        None if asked == Asked::Plain => {
            return Err("say which harnesses: give `harnesses`, ids or `all`".into());
        }
        None => Change::default(),
    };
    to_json(&setup.install(&change, &force).map_err(msg)?)
}

/// Take `source`'s integration out of `options.harnesses` (`all`: the
/// installed ones). From the config, also take the harnesses off its list,
/// except with `all`. When the options name none, do nothing, because a program
/// that passes an empty list by accident must not remove a whole setup.
pub fn uninstall(source: Source, options: &Options) -> Result<Value> {
    let mut setup = setup(source, options)?;
    let ForceOption::Switch(force) = options.force else {
        return Err("options: uninstall takes `force` as true or false".into());
    };
    let change = if options.harnesses.is_empty() {
        Change::default()
    } else {
        setup.plan_uninstall(&options.harnesses).map_err(msg)?
    };
    to_json(&setup.uninstall(&change, force).map_err(msg)?)
}

/// The state of `options.harnesses`, or, when the options name none, of the
/// installed harnesses and, from the config, those on its list.
pub fn status(source: Source, options: &Options) -> Result<Value> {
    let setup = setup(source, options)?;
    to_json(&setup.status(&options.harnesses).map_err(msg)?)
}

/// The edits of `options.harnesses`, or of the installed harnesses when the
/// options name none: for each file edited by hand, the text that `install`
/// would write and the text found.
pub fn edits(source: Source, options: &Options) -> Result<Value> {
    let setup = setup(source, options)?;
    serde_json::to_value(setup.edits(&options.harnesses).map_err(msg)?).map_err(msg)
}

/// Write `text` as the project's own beside the tool's block in each file of
/// an installed harness's instructions, and return `{report}`, a
/// report for the tool to print unchanged. It acts on the installed
/// harnesses, so it refuses options that give `harnesses` or `force`.
pub fn keep_instructions(source: Source, text: &str, options: &Options) -> Result<Value> {
    if !options.harnesses.is_empty() {
        return Err(
            "options: keep_instructions takes the installed harnesses: give no `harnesses`".into(),
        );
    }
    if !matches!(&options.force, ForceOption::Switch(false))
        && options.force != ForceOption::Parts(vec![])
    {
        return Err("options: keep_instructions takes no `force`".into());
    }
    let setup = setup(source, options)?;
    let kept = kit_keep(setup.tool(), text, setup.scope()).map_err(msg)?;
    Ok(json!({ "report": kept.to_text() }))
}

/// The options of [`follow`], as the bindings pass them.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FollowOptions {
    /// The tool's instructions. With none, `follow` takes the tool's block
    /// out.
    pub instructions: Option<String>,
    /// The prefixes of the commands that an agent can run without asking.
    /// `follow` removes each command that an earlier call had and this one
    /// leaves out.
    pub allow_commands: Option<Vec<String>>,
    /// A text the project keeps as its own beside the block.
    pub keep: Option<String>,
    /// `installed` (default) or `last`.
    pub block_order: Option<BlockOrder>,
    /// `project` (default), `user`, or `local`.
    pub scope: Option<String>,
    /// The project directory (default: the nearest CONFIG's project above
    /// the working directory, else the git repository's root, else the
    /// working directory).
    pub root: Option<PathBuf>,
    /// The home directory (default: `HOME`, else `USERPROFILE`).
    pub home: Option<PathBuf>,
}

/// Run the library's `follow`, and return `{report, exit, kept}`.
/// A refusal, or options that don't parse, gives a report with the exit code
/// 2, never an error. `kept` is then false when the options have a text to
/// keep or `serde_json` can't read them, and null otherwise.
pub fn follow(tool: &str, options: &str) -> Value {
    let refused = |e: String| {
        json!({
            "report": format!("error: {}\n", fs::one_line(&e)),
            "exit": cli::EXIT_FAILURE,
            "kept": has_text(options).then_some(false),
        })
    };
    let o: FollowOptions = match serde_json::from_str(options) {
        Ok(o) => o,
        Err(e) => return refused(format!("options: {e}")),
    };
    let scope: Scope = match o.scope.as_deref().unwrap_or("project").parse() {
        Ok(s) => s,
        Err(e) => return refused(msg(e)),
    };
    let mut r = Request::new(tool, scope).block_order(o.block_order.unwrap_or_default());
    if let Some(t) = o.instructions {
        r = r.instructions(t);
    }
    for c in o.allow_commands.unwrap_or_default() {
        r = r.allow_command(c);
    }
    if let Some(k) = o.keep {
        r = r.keep(k);
    }
    if let Some(d) = o.root {
        r = r.root(d);
    }
    if let Some(d) = o.home {
        r = r.home(d);
    }
    let out = kit_follow(&r);
    json!({ "report": out.report, "exit": out.exit, "kept": out.kept })
}

/// Whether the JSON `options` of a refused [`follow`] might have a text to
/// keep. A `keep` that isn't a string counts as a text, because its caller
/// asked for something to be kept. Options that `serde_json` can't read, such
/// as those with half of a surrogate pair, also count as having a text.
/// Python and Node.js write half of a surrogate pair for a text or a path that
/// isn't valid Unicode.
fn has_text(options: &str) -> bool {
    let Ok(options) = serde_json::from_str::<Value>(options) else {
        return true;
    };
    match &options["keep"] {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        _ => true,
    }
}

fn harness_event(
    harness: &str,
    event: &str,
) -> Result<(std::sync::Arc<dyn harness::Harness>, Event)> {
    let h = harness::find(harness).ok_or_else(|| format!("no harness named `{harness}`"))?;
    let e: Event = event.parse().map_err(msg)?;
    Ok((h, e))
}

/// The hook contract's input for `harness`'s input `text` at `event`. A
/// `text` that doesn't parse gives an input with only the event, the harness,
/// and the cause, as `parse_error`.
pub fn parse_hook(harness: &str, event: &str, text: &str) -> Result<Value> {
    Ok(read_hook(harness, event, text)?["input"].take())
}

/// What a hook command does with `harness`'s input `text` at `event`:
/// `{input, denial}`. `input` is the result of [`parse_hook`]. `denial` is null,
/// or, for a `text` that doesn't parse at an event that a hook can deny, what
/// the command writes instead of asking the tool: `{stdout, stderr, exit}`.
pub fn read_hook(harness: &str, event: &str, text: &str) -> Result<Value> {
    let (h, e) = harness_event(harness, event)?;
    let input = HookInput::read(h.as_ref(), e, text.as_bytes());
    let denial = match input.denial(h.as_ref()) {
        Some(answer) => Some(output(&h.answer(e, &answer).map_err(msg)?)),
        None => None,
    };
    Ok(json!({ "input": wire::input_json(h.as_ref(), &input), "denial": denial }))
}

/// `out` as the bindings return it: `{stdout, stderr, exit}`.
fn output(out: &Output) -> Value {
    json!({ "stdout": format!("{}\n", out.stdout), "stderr": out.stderr, "exit": out.exit })
}

/// What a hook command writes for `answer`, Claude Code's answer JSON as
/// text, read as the output of a hook that exits with 0:
/// `{stdout, stderr, exit}`.
/// Claude Code gets the answer as it is, except that U+FFFD replaces each half of
/// a surrogate pair. Another harness gets the answer in its own form, with a note
/// on `stderr` for each part that the harness can't express. This doesn't call the library's `emit`, which writes to the
/// process's streams, because a binding returns the output to its caller.
pub fn answer_hook(harness: &str, event: &str, answer: &str) -> Result<Value> {
    let (h, e) = harness_event(harness, event)?;
    let value = wire::parse_answer_json(answer).map_err(|e| format!("hook answer: {e}"))?;
    if !value.is_object() {
        return Err("hook answer: not a JSON object".into());
    }
    if h.id() == "claude" {
        return Ok(json!({ "stdout": format!("{value}\n"), "stderr": null, "exit": 0 }));
    }
    let reply = wire::parse_answer(e, 0, &value.to_string(), "");
    let mut notes: Vec<String> = reply
        .dropped
        .iter()
        .map(|d| format!("{d} is not supported by {}\n", h.id()))
        .collect();
    let out = h.answer(e, &reply.answer).or_else(|_| {
        notes.push(format!(
            "{} at {e} is not supported by {}\n",
            reply.answer.as_str(),
            h.id()
        ));
        h.answer(e, &Answer::Allow { stderr: None })
    });
    let out = out.map_err(msg)?;
    let stderr: String = notes.concat() + out.stderr.as_deref().unwrap_or_default();
    Ok(output(&out.stderr((!stderr.is_empty()).then_some(stderr))))
}

/// The JSON Schema of `contract`.
pub fn schema(contract: &str) -> Result<Value> {
    Ok(match contract {
        "manifest" => Manifest::schema(),
        "hooks" => agent_harness_adapter_core::hook::file::schema(),
        "hook-input" => wire::input_schema(),
        "hook-answer" => wire::answer_schema(),
        "result" => InstallResult::schema(),
        other => {
            return Err(format!(
                "no contract `{other}`: manifest, hooks, hook-input, hook-answer or result"
            ));
        }
    })
}

#[cfg(test)]
mod tests;
