//! `follow`: a tool gives its name, a scope, and its instructions, and gets
//! back a report and an exit code. The library chooses every harness and
//! file (`KIT-28`).

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    Error, Result, cli, fs,
    harness::{
        self, Context, DeclinedStore, Harness, InstallOptions, InstallResult, Markers, Scope,
        TomlDeclined, Tool, UninstallOptions,
    },
    integration::{BlockOrder, Integration, Item},
    manifest,
};

/// What a tool gives [`follow`]: its name, a scope, its instructions or
/// none, a text to keep, and the place of its block. Build a request with
/// [`Request::new`] and the methods below. A request gives no harness,
/// file, or record.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Request {
    tool: String,
    scope: Scope,
    instructions: Option<String>,
    keep: Option<String>,
    order: BlockOrder,
    root: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl Request {
    /// A request of the tool `tool` at `scope`, with no instructions, for
    /// which [`follow`] removes the tool's block from every harness.
    pub fn new(tool: impl Into<String>, scope: Scope) -> Self {
        Request {
            tool: tool.into(),
            scope,
            instructions: None,
            keep: None,
            order: BlockOrder::Installed,
            root: None,
            home: None,
        }
    }

    /// The request with the tool's instructions, which [`follow`] writes as
    /// the tool's block in every harness used by the project.
    #[must_use]
    pub fn instructions(mut self, text: impl Into<String>) -> Self {
        self.instructions = Some(text.into());
        self
    }

    /// The request with a text kept by the project as its own beside the
    /// tool's block (`KIT-27`). [`follow`] keeps the text before it changes
    /// the block.
    #[must_use]
    pub fn keep(mut self, text: impl Into<String>) -> Self {
        self.keep = Some(text.into());
        self
    }

    /// The request with `order`, the place of the tool's block among the
    /// blocks of other tools (`KIT-26`).
    #[must_use]
    pub fn block_order(mut self, order: BlockOrder) -> Self {
        self.order = order;
        self
    }

    /// The request with the project's directory. By default, the directory
    /// is the project of the nearest config at or above the working
    /// directory, else the root of the git repository, else the working
    /// directory.
    #[must_use]
    pub fn root(mut self, dir: impl Into<PathBuf>) -> Self {
        self.root = Some(dir.into());
        self
    }

    /// The request with the home directory. By default, the home directory
    /// is `HOME`, else `USERPROFILE`.
    #[must_use]
    pub fn home(mut self, dir: impl Into<PathBuf>) -> Self {
        self.home = Some(dir.into());
        self
    }
}

/// What [`follow`] returns: a report, printed unchanged by the tool, and the
/// command's exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Outcome {
    /// The report. After an error, such as a refusal or a failed write, its
    /// last line is `error: <message>`.
    pub report: String,
    /// The exit code: 0 when the work is done, 1 when the library left a
    /// block edited by hand as it found it, and 2 after an error.
    pub exit: u8,
}

/// The tool described by a [`Request`]: the built-in harnesses, an
/// integration of the instructions alone, and the default paths of a
/// manifest under the scope's root.
struct Follower {
    name: String,
    harnesses: Vec<Arc<dyn Harness>>,
    integration: Integration,
    root: PathBuf,
    home: Option<PathBuf>,
}

impl Tool for Follower {
    fn name(&self) -> &str {
        &self.name
    }

    /// A header that mentions no command of the tool, because a tool that
    /// calls [`follow`] might have no command, and the library, not the
    /// tool, writes this record.
    // sokf-implements: KIT-28_AC-9
    fn record_header(&self) -> String {
        format!(
            "# Written by agent-harness-adapter for {}. Do not edit.",
            self.name
        )
    }

    fn harnesses(&self) -> Vec<Arc<dyn Harness>> {
        self.harnesses.clone()
    }

    fn integration(&self, _scope: Scope) -> Integration {
        self.integration.clone()
    }

    fn root(&self, scope: Scope) -> Result<PathBuf> {
        match scope {
            Scope::User => self
                .home
                .clone()
                .ok_or_else(|| Error::Refused("no home directory: set HOME".into())),
            _ => Ok(self.root.clone()),
        }
    }

    // sokf-implements: KIT-28_AC-3
    fn record_path(&self, scope: Scope) -> Result<PathBuf> {
        let file = match scope {
            Scope::Local => "harness.local.toml",
            _ => "harness.toml",
        };
        Ok(self.root(scope)?.join(format!(".{}", self.name)).join(file))
    }

    fn declined_store(&self, scope: Scope) -> Result<Box<dyn DeclinedStore + '_>> {
        let rel = format!(".{}/config.toml", self.name);
        let shown = match scope {
            Scope::User => format!("~/{rel}"),
            _ => rel.clone(),
        };
        Ok(Box::new(TomlDeclined::new(
            self.root(scope)?.join(rel),
            shown,
        )))
    }
}

/// Installs, updates, or removes a tool's instructions in every harness used
/// by the project, as far as the library can tell (`KIT-28`). First, it
/// keeps the text given by [`Request::keep`] as the project's own.
///
/// The function never fails. A refusal comes before any write, and gives
/// the report `error: <message>` and the exit code 2. A write that fails
/// later gives a report of the work done before it, then the error.
// sokf-implements: KIT-28_AC-6
pub fn follow(request: &Request) -> Outcome {
    let mut report = String::new();
    match run(request, &mut report) {
        Ok(exit) => Outcome { report, exit },
        Err(e) => {
            let _ = writeln!(report, "error: {e}");
            Outcome {
                report,
                exit: cli::EXIT_FAILURE,
            }
        }
    }
}

/// The project's directory when the request gives none: the project of the
/// nearest config at or above the working directory, found as
/// `agent-harness-adapter` finds it (`AHA-7`), else the nearest directory
/// that contains `.git`, searched upwards from the working directory and
/// stopping before the home directory, else the working directory.
fn project_root(home: Option<&Path>) -> Result<PathBuf> {
    let cwd = std::env::current_dir().map_err(|e| Error::io(".", e))?;
    // With no home, the search runs up to the file system's root.
    let top = home.unwrap_or(Path::new("/"));
    if let Ok(Some(found)) = manifest::find_config(Scope::Project, None, &cwd, top) {
        return Ok(found.root);
    }
    let git = cwd
        .ancestors()
        .take_while(|d| home.is_none_or(|h| !fs::same_dir(d, h)))
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf);
    Ok(git.unwrap_or(cwd))
}

/// The config of the scope: its name, the harnesses in its record, and the
/// record's path. The library reads the config as plain data, for its name
/// and its record's path only. A config that can't be read gives none of
/// them, and a record that can't be read gives no harnesses, because the
/// tool can neither read nor fix the project's own setup.
#[derive(Default)]
struct Configured {
    name: Option<String>,
    harnesses: Vec<String>,
    record: Option<PathBuf>,
}

/// The config of `scope` for the project at `project`. The scope's files
/// are under `base`, the scope's root.
fn configured(project: &Path, base: &Path, home: Option<&Path>, scope: Scope) -> Configured {
    let found = manifest::find_config(scope, Some(project), project, home.unwrap_or(base));
    let Ok(Some(found)) = found else {
        return Configured::default();
    };
    let Ok(Some(text)) = fs::read_text(&found.path) else {
        return Configured::default();
    };
    let value: Option<serde_json::Value> = if found.path.extension().is_some_and(|e| e == "json") {
        serde_json::from_str(&text).ok()
    } else {
        toml_edit::de::from_str(&text).ok()
    };
    let Some(value) = value else {
        return Configured::default();
    };
    let name = value["name"].as_str().unwrap_or("agents");
    let rel = manifest::record_path(
        name,
        value["record"].as_str(),
        value["scopes"][scope.as_str()]["record"].as_str(),
        scope,
    );
    let path = base.join(&rel);
    let harnesses = harness::read_record(&path, &rel)
        .map(|r| r.harnesses.into_keys().collect())
        .unwrap_or_default();
    Configured {
        name: Some(name.to_string()),
        harnesses,
        record: Some(path),
    }
}

// sokf-implements: KIT-28_AC-1
// sokf-implements: KIT-28_AC-3
// sokf-implements: KIT-28_AC-4
// sokf-implements: KIT-28_AC-5
// sokf-implements: KIT-28_AC-7
// sokf-implements: KIT-28_AC-8
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the request, whose steps share the report and the exit code"
)]
fn run(request: &Request, report: &mut String) -> Result<u8> {
    let name = &request.tool;
    if !harness::is_tool_name(name) {
        return Err(Error::Refused(format!(
            "`{name}` is no tool name: use letters, digits, `-`, `_` and `.`, not dots alone"
        )));
    }
    // `run` checks both texts before any step writes (`KIT-17_AC-12`).
    if let Some(text) = request.keep.as_deref() {
        Markers::check_text(text, harness::TextKind::Kept)?;
    }
    if let Some(text) = request.instructions.as_deref() {
        Markers::check_text(text, harness::TextKind::Instructions)?;
    }
    let scope = request.scope;
    let home = request.home.clone().or_else(fs::home_dir);
    let root = match (&request.root, scope, &home) {
        (Some(r), _, _) => r.clone(),
        // At the user scope, the root is the home directory, not the project.
        (None, Scope::User, Some(h)) => h.clone(),
        (None, _, _) => project_root(home.as_deref())?,
    };
    // Instructions of whitespace alone count as none, so the block is
    // removed.
    let instructions = request
        .instructions
        .clone()
        .filter(|t| !t.trim().is_empty());
    let integration = Integration::new()
        .instructions(instructions.clone().unwrap_or_default())
        .block_order(request.order);
    let tool = Follower {
        name: name.clone(),
        harnesses: harness::builtin(),
        integration,
        root,
        home,
    };
    // The scope's root, where every file of the scope is.
    let base = tool.root(scope)?;
    let config = configured(&tool.root, &base, tool.home.as_deref(), scope);
    let record = tool.record_path(scope)?;
    let shown = fs::shown(&base, &record);
    // The config's name, which its markers use, and the config's record
    // belong to a tool with other items, and so does a record that contains
    // other parts. A tool that followed under that name or record would
    // rewrite the other tool's blocks as its own, or orphan its parts.
    let setups = config.name.as_deref() == Some(name.as_str())
        || config
            .record
            .as_deref()
            .is_some_and(|c| fs::same_dir(c, &record));
    if setups {
        return Err(Error::Refused(format!(
            "`{name}` is the name of the project's own setup: the tool needs a name of its own"
        )));
    }
    let held = harness::read_record(&record, &shown)?;
    if let Some(part) = held
        .harnesses
        .values()
        .flat_map(|t| t.keys())
        .find(|p| *p != Item::Instructions.as_str())
    {
        return Err(Error::Refused(format!(
            "{shown} holds the part `{part}` of another integration: `{name}` follows the project with its instructions alone"
        )));
    }
    let recorded: Vec<String> = tool
        .harnesses
        .iter()
        .map(|h| h.id().to_string())
        .filter(|id| held.harnesses.contains_key(id))
        .collect();
    // With instructions, the library writes the block for each harness in
    // use, and removes it for each recorded harness that the project no
    // longer uses. Without instructions, it removes the block for every
    // recorded harness.
    let wanted = match instructions {
        Some(_) => used(&tool, scope, &base, &config.harnesses),
        None => Vec::new(),
    };
    let gone: Vec<String> = recorded
        .iter()
        .filter(|id| !wanted.contains(id))
        .cloned()
        .collect();
    // A status of the same set of harnesses reads and checks what the steps
    // below read, so that each of their refusals comes before any write.
    let all: Vec<&String> = wanted.iter().chain(&gone).collect();
    if !all.is_empty() {
        harness::status(&tool, all, scope)?;
    }
    // The kept text goes beside the tool's current block. It never goes
    // into a file without the block, nor, with instructions, into the file
    // of a leaving harness, because the text would then make the harness
    // look in use.
    if let Some(text) = &request.keep {
        let into = if instructions.is_some() {
            &wanted
        } else {
            &recorded
        };
        let kept = if recorded.is_empty() {
            None
        } else {
            harness::keep_beside(&tool, text, scope, into)?
        };
        match kept {
            Some(kept) => report.push_str(&kept.to_text()),
            None => {
                let _ = writeln!(
                    report,
                    "no block of `{name}` at {scope} scope: nothing kept"
                );
            }
        }
    }
    let mut exit = cli::EXIT_OK;
    // First, the library removes the block for each leaving harness, also
    // from a file read, but not written, by a staying harness (`own_only`).
    // The install then writes the block where the staying harness reads it.
    // A file written by a staying harness itself stays, and so does every
    // other block.
    if !gone.is_empty() {
        let mut opts = UninstallOptions::new(gone.clone(), scope);
        opts.own_only = true;
        let result = harness::uninstall(&tool, &opts)?;
        report.push_str(&result.to_text());
        exit = exit.max(code(&result));
    } else if instructions.is_none() {
        let _ = writeln!(
            report,
            "no block of `{name}` at {scope} scope: nothing removed"
        );
    }
    if instructions.is_some() {
        if wanted.is_empty() {
            let rest = if gone.is_empty() {
                ": nothing written"
            } else {
                ""
            };
            let _ = writeln!(report, "no harness in use at {scope} scope{rest}");
        } else {
            let result = harness::install(&tool, &InstallOptions::new(wanted, scope))?;
            report.push_str(&result.to_text());
            exit = exit.max(code(&result));
        }
    }
    Ok(exit)
}

/// 1 when the library left a part edited by hand as it found it, else 0.
fn code(result: &InstallResult) -> u8 {
    if result.edited_left() {
        cli::EXIT_ERRORS
    } else {
        cli::EXIT_OK
    }
}

/// The harnesses used by the project at `scope` (`KIT-28_AC-2`), under
/// `base`, the scope's root, in the library's order: those installed by the
/// project's own setup (`config`, the harnesses in the config's record),
/// and those whose own files show that they're in use. Only the harnesses
/// that take instructions at the scope count.
// sokf-implements: KIT-28_AC-2
fn used(tool: &Follower, scope: Scope, base: &Path, config: &[String]) -> Vec<String> {
    let cx = Context::new(&tool.name, scope, base.to_path_buf(), tool.home.clone());
    let probe = Integration::new().instructions("x");
    let takes = |h: &Arc<dyn Harness>| {
        h.render(&probe, &cx).is_ok_and(|parts| {
            parts
                .iter()
                .any(|p| p.name() == Item::Instructions.as_str())
        })
    };
    tool.harnesses
        .iter()
        .filter(|h| h.scopes().contains(&scope) && takes(h))
        .filter(|h| h.used(&cx) || config.iter().any(|id| id == h.id()))
        .map(|h| h.id().to_string())
        .collect()
}
