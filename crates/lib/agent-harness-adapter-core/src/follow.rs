//! `follow`: a tool gives its name, a scope, its instructions, and the
//! commands that an agent can run without asking, and gets back a report, an
//! exit code, and, when it also gives a text to keep, whether a file has the
//! text. The library chooses every file, and takes the harnesses from the
//! list in the project's config.
//!
//! The list decides, not the harnesses' files, because the files can differ
//! between two clones of a project, and the run in one clone would then undo
//! the run in the other.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde_json::Value;

use crate::{
    Error, Result, cli, fs,
    harness::{
        self, Context, DeclinedStore, Folders, Harness, HarnessList, InstallOptions, InstallResult,
        Markers, Scope, TomlDeclined, Tool, UninstallOptions,
    },
    integration::{BlockOrder, Integration, Item},
    jsonc::without_mark,
    manifest::{self, Found, list},
    parse,
};

/// What a tool gives [`follow`]: its name, a scope, its instructions or none,
/// its allowed commands, a text to keep, and the place of its block. Build a
/// request with [`Request::new`] and the methods below. A request gives no
/// harness, file, or record.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Request {
    tool: String,
    scope: Scope,
    instructions: Option<String>,
    allowed: Vec<String>,
    keep: Option<String>,
    order: BlockOrder,
    root: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl Request {
    /// A request of the tool `tool` at `scope`, with neither instructions nor
    /// allowed commands, for which [`follow`] removes the tool from every
    /// harness.
    pub fn new(tool: impl Into<String>, scope: Scope) -> Self {
        Request {
            tool: tool.into(),
            scope,
            instructions: None,
            allowed: Vec::new(),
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

    /// The request that lets an agent run, without asking, each command that
    /// starts with `prefix`, such as the tool's program. The library ignores
    /// the whitespace around `prefix`. Call the method once for each prefix.
    /// [`follow`] allows the commands in every harness used by the project
    /// that takes allowed commands, and removes each command that an earlier
    /// request had and this one leaves out. Cursor allows only whole programs,
    /// so there the prefix `git status` allows every `git` command.
    #[must_use]
    pub fn allow_command(mut self, prefix: impl Into<String>) -> Self {
        self.allowed.push(prefix.into());
        self
    }

    /// The request with a text kept by the project as its own beside the
    /// tool's block. [`follow`] keeps the text before it changes the block.
    #[must_use]
    pub fn keep(mut self, text: impl Into<String>) -> Self {
        self.keep = Some(text.into());
        self
    }

    /// The request with `order`, the place of the tool's block among the
    /// blocks of other tools.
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

/// What [`follow`] returns: a report, printed unchanged by the tool, the
/// command's exit code, and whether a file has the text to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Outcome {
    /// The report. After an error, such as a refusal or a failed write, its
    /// last line is `error: <message>`.
    pub report: String,
    /// The exit code: 0 when the work is done, 2 after an error, and 1 when
    /// the library left something edited by hand as it found it: the block or
    /// the allowed commands of a harness, or a command in a harness that the
    /// library took the tool out of.
    pub exit: u8,
    /// Whether a file has the text given by [`Request::keep`], so that the
    /// tool can delete its own copy. The value is `Some(true)` only when the
    /// library found the text after its last step, outside fenced code and
    /// every tool's block, in a file from which a harness always loads
    /// instructions at the scope, even if the text was there before the call.
    /// The value is `Some(false)` when the library didn't find the text, or
    /// when the call was refused or failed before it kept the text in every
    /// file chosen for it. The value is `None` when the request has no text
    /// to keep, or one of only whitespace.
    pub kept: Option<bool>,
}

/// The tool described by a [`Request`]: the built-in harnesses, an integration
/// of the instructions and the allowed commands alone, and the default paths
/// of a manifest under the scope's root.
#[derive(Clone)]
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

/// Installs, updates, or removes a tool's instructions and its allowed
/// commands in every harness used by the project. First, it keeps the text
/// given by [`Request::keep`] as the project's own.
///
/// The list `harnesses` in the project's config says which harnesses the
/// project uses. For a project without a list, a request with instructions or
/// allowed commands writes the first one into the config, and creates the
/// config if there is none. The function writes no list at the user or the
/// local scope, nor for a project in the home directory, and the local scope
/// ignores a list. Where no list decides, the function takes the harnesses of
/// the config's record and those whose files show that they're in use.
///
/// The record can list a harness that only a later version of the library has,
/// and the function can't take the tool out of such a harness. The report then
/// gives the harness's id, and the record keeps its table.
///
/// The function never fails. A refusal comes before any write, and gives
/// the report `error: <message>` and the exit code 2. A write that fails
/// later gives a report of the work done before it, then the error.
pub fn follow(request: &Request) -> Outcome {
    let mut report = String::new();
    // `None` until `run` has kept the text or found no block for it, and then
    // the tool.
    let mut keeper = None;
    let exit = run(request, &mut report, &mut keeper).unwrap_or_else(|e| {
        fs::push_line(&mut report, &format!("error: {e}"));
        cli::EXIT_FAILURE
    });
    // The steps after the one that keeps the text change the same files, so
    // the answer comes from the files as the call leaves them.
    let text = request.keep.as_deref();
    let text = text.filter(|t| !without_mark(t).trim().is_empty());
    let kept = text.map(|t| keeper.is_some_and(|tool| harness::is_kept(&tool, t, request.scope)));
    Outcome { report, exit, kept }
}

/// The project's directory when the request gives none: the project of the
/// nearest config at or above the working directory, found as
/// `agent-harness-adapter` finds it, else the root of the git repository that
/// contains the working directory, else the working directory.
/// The search for the repository stops before the home directory when the home
/// directory is the working directory or above it, and otherwise continues up
/// to the file system's root.
///
/// For a project with two configs, or for a config that the library doesn't
/// trust, the function gives an error when `strict` is true, and otherwise
/// writes the reason into `report` and goes on without the config.
fn project_root(home: Option<&Path>, strict: bool, report: &mut String) -> Result<PathBuf> {
    let cwd = std::env::current_dir().map_err(|e| Error::io(".", e))?;
    // With no home, the search runs up to the file system's root.
    let top = home.unwrap_or(Path::new("/"));
    match manifest::find_config(Scope::Project, None, &cwd, top) {
        Ok(Some(found)) => return Ok(found.root),
        Err(e) if strict => return Err(e),
        Err(e) => {
            fs::push_line(report, &format!("note: {e}"));
        }
        Ok(None) => {}
    }
    Ok(manifest::project_repository(&cwd, home).unwrap_or(cwd))
}

/// The config of the scope, which the library reads as plain data: its name,
/// its record, and its list of harnesses.
struct Config {
    found: Found,
    text: String,
    name: String,
    /// The path of its record.
    record: PathBuf,
    /// The tables of its record.
    tables: Vec<String>,
    /// Its list, or `None` when it has none.
    list: Option<Vec<String>>,
}

impl Config {
    /// The config of `scope` for the project at `project`, or `None` when
    /// there is none. The scope's files are under `base`, the scope's root.
    ///
    /// # Errors
    ///
    /// Each error of reading the config, a config of another version, a value
    /// of `harnesses` that is neither `"all"` nor a list of ids, and, when the
    /// config has no list for `scope`, each error of reading the record.
    fn read(
        project: &Path,
        base: &Path,
        home: Option<&Path>,
        scope: Scope,
    ) -> Result<Option<Self>> {
        let Some(found) =
            manifest::find_config(scope, Some(project), project, home.unwrap_or(base))?
        else {
            return Ok(None);
        };
        let Some(text) = fs::read_text(&found.path)? else {
            return Ok(None);
        };
        let shown = manifest::shown_config(&found, scope);
        let refused = |e: String| Error::file(&shown, e);
        let value: Value = if found.is_json() {
            parse::json(&text).map_err(refused)?
        } else {
            parse::toml(&text).map_err(refused)?
        };
        let version = &value["version"];
        if version.as_u64() != Some(manifest::VERSION) {
            return Err(refused(match version {
                Value::Null => "no `version`".to_string(),
                Value::Number(version) => {
                    let known = manifest::VERSION;
                    format!("the library can't read version {version}, only version {known}")
                }
                _ => "`version` isn't a number".to_string(),
            }));
        }
        let name = value["name"].as_str().unwrap_or(manifest::NEW_NAME);
        let rel = manifest::record_path(
            name,
            value["record"].as_str(),
            value["scopes"][scope.as_str()]["record"].as_str(),
            scope,
        );
        let record = fs::resolve_parents(&base.join(&rel));
        // The list says which harnesses the project uses, and the local scope
        // concerns one machine, so the list doesn't apply there.
        let list = list::listed(&value, &shown)?.filter(|_| scope != Scope::Local);
        let tables = match harness::read_record(&record, &rel) {
            Ok(r) => r.harnesses.into_keys().collect(),
            Err(_) if list.is_some() => Vec::new(),
            Err(e) => return Err(e),
        };
        Ok(Some(Config {
            name: name.to_string(),
            record,
            tables,
            list,
            text,
            found,
        }))
    }
}

/// The first list of a project without one, and the config that gets it.
struct FirstList {
    found: Found,
    /// The config's new text.
    text: String,
    list: Vec<String>,
}

impl FirstList {
    /// The first list for the project at `root` with the config `config`, or
    /// `None` when the project uses no harness. A project without a config
    /// gets a new one, as an install writes it.
    fn of(config: Option<&Config>, root: &Path, home: Option<&Path>) -> Result<Option<Self>> {
        let list = list::first(config.map_or(&[], |c| &c.tables), root, home);
        if list.is_empty() {
            return Ok(None);
        }
        let (found, text) = match config {
            Some(c) => (c.found.clone(), c.text.clone()),
            None => (
                Found::new_in(root),
                manifest::config_text(Scope::Project, manifest::NEW_NAME),
            ),
        };
        let shown = manifest::shown_config(&found, Scope::Project);
        Ok(Some(FirstList {
            text: list::write(&text, found.is_json(), &shown, &list)?,
            found,
            list,
        }))
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one pass over the request, whose steps share the report and the exit code"
)]
fn run(request: &Request, report: &mut String, keeper: &mut Option<Follower>) -> Result<u8> {
    let name = &request.tool;
    if !harness::is_tool_name(name) {
        return Err(Error::Refused(format!(
            "`{name}` isn't a tool name: use only letters, digits, `-`, `_`, and `.`, with at least one that isn't a dot"
        )));
    }
    // A new config, which `follow` or a later install can write, gets this
    // name.
    if name.eq_ignore_ascii_case(manifest::NEW_NAME) {
        return Err(own_setup(name));
    }
    check_commands(&request.allowed)?;
    // `run` checks both texts before any step writes.
    if let Some(text) = request.keep.as_deref() {
        Markers::check_text(text, harness::TextKind::Kept)?;
    }
    if let Some(text) = request.instructions.as_deref() {
        Markers::check_text(text, harness::TextKind::Instructions)?;
    }
    // Instructions of whitespace alone count as none, so the block is
    // removed.
    let instructions = request
        .instructions
        .clone()
        .filter(|t| !without_mark(t).trim().is_empty());
    // A request with either item follows the project, and one with neither
    // removes the tool.
    let follows = instructions.is_some() || !request.allowed.is_empty();
    let scope = request.scope;
    let home = request.home.as_deref().map(fs::resolve_parents);
    let home = home.or_else(fs::home_dir);
    let root = match (&request.root, scope, &home) {
        (Some(r), _, _) => fs::resolve_parents(r),
        // At the user scope, the root is the home directory, not the project.
        (None, Scope::User, Some(h)) => h.clone(),
        (None, _, _) => project_root(home.as_deref(), follows, report)?,
    };
    let mut integration = Integration::new().block_order(request.order);
    if let Some(text) = instructions {
        integration = integration.instructions(text);
    }
    // The integration for a removal declares only the block. The recorded
    // commands are then leftovers, and the uninstall removes each one that the
    // user didn't change, even when the user changed another one.
    let mut removal = integration.clone();
    for command in &request.allowed {
        integration = integration.allow_command(command.trim());
    }
    let tool = Follower {
        name: name.clone(),
        harnesses: harness::builtin(),
        integration,
        root,
        home,
    };
    // The scope's root, where every file of the scope is.
    let base = tool.root(scope)?;
    let config = Config::read(&tool.root, &base, tool.home.as_deref(), scope);
    let config = match config {
        Ok(config) => config,
        // A removal doesn't need the list, so the library removes the tool
        // whatever the config contains.
        Err(_) if !follows => None,
        Err(e) => return Err(e),
    };
    let record = tool.record_path(scope)?;
    let shown = fs::shown(&base, &record);
    // The config's name, which its markers use, and the config's record
    // belong to a tool with other items, and so does a record that contains
    // other parts. A tool that followed under that name or record would
    // rewrite the other tool's blocks as its own, or orphan its parts.
    let setups = |c: &Config| c.name == *name || fs::same_dir(&c.record, &record);
    if config.as_ref().is_some_and(setups) {
        return Err(own_setup(name));
    }
    let held = harness::read_record(&record, &shown)?;
    if let Some(part) = held
        .harnesses
        .values()
        .flat_map(|t| t.keys())
        .find(|p| !ITEMS.iter().any(|i| i.as_str() == *p))
    {
        return Err(Error::Refused(format!(
            "{shown} contains the part `{part}` of another integration: `{name}` can follow the project only with its instructions and allowed commands"
        )));
    }
    // With an empty block declared, the uninstall reports an edited block of
    // the tool as a part, not only in a warning.
    let has_block = |t: &BTreeMap<String, _>| t.contains_key(Item::Instructions.as_str());
    if removal.items().is_empty() && held.harnesses.values().any(has_block) {
        removal = removal.instructions("");
    }
    // A record of a version up to 0.7.1 doesn't list the commands one by one,
    // so the removal finds only those that the tool still passes.
    let commands = Item::Permissions.as_str();
    let is_old = |table: &String| {
        held.value(table, commands).is_some() && held.written(table, commands).is_none()
    };
    if held.harnesses.keys().any(is_old) {
        for command in &request.allowed {
            removal = removal.allow_command(command.trim());
        }
    }
    let removal = Follower {
        integration: removal,
        ..tool.clone()
    };
    let recorded = harness::installed(&tool, scope)?;
    // For a request that follows the project, the library installs the items
    // into each harness in use that takes one, and removes the tool from each
    // other recorded harness. For any other request, it removes the tool from
    // every recorded harness.
    let tables = config.as_ref().map_or(&[][..], |c| &c.tables);
    let home = tool.home.as_deref();
    let has_list = config.as_ref().is_some_and(|c| c.list.is_some());
    let writes = follows && !has_list && scope == Scope::Project;
    let first = if writes && !home.is_some_and(|h| fs::same_dir(h, &base)) {
        FirstList::of(config.as_ref(), &base, home)?
    } else {
        None
    };
    // The list that decides, and the config that has it or gets it.
    let decides = match (&first, &config) {
        (Some(f), _) => Some((&f.list, &f.found)),
        (None, Some(c)) => c.list.as_ref().map(|l| (l, &c.found)),
        (None, None) => None,
    };
    let Used {
        all: in_use,
        wanted,
    } = if follows {
        used(&tool, scope, &base, decides.map(|(l, _)| &l[..]), tables)?
    } else {
        Used::default()
    };
    let gone: Vec<String> = recorded
        .iter()
        .filter(|id| !wanted.contains(id))
        .cloned()
        .collect();
    // The library can't take the tool out of a recorded harness that it
    // doesn't have, so the report lists each one that the tool should leave.
    let is_left = |t: &String| match decides {
        Some((list, _)) if follows => !list.iter().any(|id| id == list::id_of(t)),
        _ => !follows,
    };
    let mut unknown = harness::unknown_tables(&tool.harnesses, held.harnesses.keys());
    unknown.retain(is_left);
    let mut leave = UninstallOptions::new(gone.clone(), scope);
    leave.own_only = true;
    let mut options = InstallOptions::new(wanted.clone(), scope);
    // A tool runs `follow` often, and the user soon overlooks a warning
    // repeated by each run.
    options.quiet = true;
    // Both checks read what the steps below read, so that each refusal comes
    // before any write.
    if !gone.is_empty() {
        harness::check_uninstall(&removal, &leave)?;
    }
    if !wanted.is_empty() {
        // The install runs after the removal, which can leave a harness
        // without a part that it shared, so the check leaves out the
        // harnesses of the removal.
        let mut check = options.clone();
        check.without.clone_from(&gone);
        harness::check_install(&tool, &check)?;
    }
    // The list comes before any other write, so that the next run takes the
    // same harnesses, also after a failed write.
    if let Some(first) = &first {
        fs::write_atomic(&first.found.path, &first.text)?;
        let list = HarnessList {
            config: manifest::shown_config(&first.found, scope),
            harnesses: first.list.clone(),
        };
        fs::push_line(report, &list.to_line());
    }
    // The kept text goes beside the tool's current block. It never goes
    // into a file without the block, nor, for a request that follows the
    // project, into the file of a harness that the project no longer uses,
    // because the text would then make the harness look in use. A harness in
    // use that takes no item of the request gets the text, because the
    // project's agents still read its file.
    if let Some(text) = &request.keep {
        let into = if follows { &in_use } else { &recorded };
        let kept = if recorded.is_empty() {
            None
        } else {
            harness::keep_beside(&tool, text, scope, into)?
        };
        match kept {
            Some(kept) => report.push_str(&kept.to_text()),
            None => {
                fs::push_line(
                    report,
                    &format!("no block of `{name}` at {scope} scope: nothing kept"),
                );
            }
        }
        *keeper = Some(tool.clone());
    }
    let mut exit = cli::EXIT_OK;
    // First, the library removes the tool from each harness in `gone`. It
    // removes the block also from a file that a harness in `wanted` reads but
    // doesn't write (`own_only`), and the install then writes the block where
    // that harness reads it. The block stays in a file that a harness in
    // `wanted` writes itself, and every other block stays too.
    if !gone.is_empty() {
        let result = harness::uninstall(&removal, &leave)?;
        report.push_str(&result.to_text());
        exit = exit.max(code(&result));
    } else if !follows && unknown.is_empty() {
        fs::push_line(
            report,
            &format!("no block of `{name}` at {scope} scope: nothing removed"),
        );
    }
    for table in &unknown {
        let note = harness::skipped_note(table, &shown);
        fs::push_line(report, &format!("note: {note}"));
    }
    // The report starts with the notes, but the library collects them only
    // after the removal, because the tool's own commands could otherwise make
    // a harness in `gone` look in use.
    if let Some((list, found)) = decides.filter(|_| follows) {
        let config = manifest::shown_config(found, scope);
        report.insert_str(0, &notes(&tool, scope, &base, list, &config));
    }
    if follows {
        if wanted.is_empty() {
            let rest = if gone.is_empty() {
                ": nothing written"
            } else {
                ""
            };
            let takes = if in_use.is_empty() {
                String::new()
            } else {
                format!(" takes {}", items_text(&tool.integration))
            };
            fs::push_line(
                report,
                &format!("no harness in use at {scope} scope{takes}{rest}"),
            );
        } else {
            let result = harness::install(&tool, &options)?;
            report.push_str(&result.to_text());
            exit = exit.max(code(&result));
        }
    }
    Ok(exit)
}

/// 1 when the library left a part edited by hand as it found it, or took the
/// tool out of a harness and left content changed by hand there, else 0.
fn code(result: &InstallResult) -> u8 {
    if result.edited_left() {
        cli::EXIT_ERRORS
    } else {
        cli::EXIT_OK
    }
}

/// The refusal of a tool with the name of the project's own setup.
fn own_setup(name: &str) -> Error {
    Error::Refused(format!(
        "`{name}` is the name of the project's own setup: give the tool another name"
    ))
}

/// The notes about `list`, the list of the config `config`: one for each id
/// that the library doesn't know, and one for each harness that the files
/// show in use and the list leaves out. No note says that the list leaves out
/// `agents`, because `AGENTS.md` is a file for every harness.
fn notes(tool: &Follower, scope: Scope, base: &Path, list: &[String], config: &str) -> String {
    let mut out = String::new();
    for id in list.iter().filter(|id| !list::is_known(id)) {
        fs::push_line(
            &mut out,
            &format!("note: {}", harness::unknown_note(id, config)),
        );
    }
    for id in list::in_use(scope, base, tool.home.as_deref()) {
        if id != "agents" && !list.contains(&id) {
            fs::push_line(
                &mut out,
                &format!(
                    "note: {id} has files here, but `harnesses` in {config} leaves it out: add it there if you use it"
                ),
            );
        }
    }
    out
}

/// The items that a request can have.
const ITEMS: [Item; 2] = [Item::Instructions, Item::Permissions];

/// The words with which the report describes the items of `integration`, which
/// are one of [`ITEMS`] or both.
fn items_text(integration: &Integration) -> &'static str {
    match integration.items()[..] {
        [Item::Instructions] => "instructions",
        [Item::Permissions] => "allowed commands",
        _ => "instructions or allowed commands",
    }
}

/// Refuses `commands` when one of them isn't the start of a single command,
/// because its rule could allow far more than the tool's author means.
fn check_commands(commands: &[String]) -> Result<()> {
    match commands
        .iter()
        .find(|c| c.trim().is_empty() || c.contains(['\n', '\r', '*']))
    {
        Some(c) => Err(Error::Refused(format!(
            "the library can't allow {c:?}: give the start of one command, with no line break and no `*`"
        ))),
        None => Ok(()),
    }
}

/// The harnesses that a project uses, each list in the library's order.
#[derive(Debug, Default)]
struct Used {
    /// All of them.
    all: Vec<String>,
    /// Those that take an item of the request.
    wanted: Vec<String>,
}

/// The harnesses used by the project at `scope`, under `base`, the scope's
/// root, and which of them take an item of `tool`'s request at the scope:
/// those of `list`, or, without a list, those in `tables`, the tables of the
/// config's record, and those whose own files show that they're in use. At
/// the user scope, refuses a variable whose value can't give the folder of a
/// harness that the function considers, such as a relative path.
fn used(
    tool: &Follower,
    scope: Scope,
    base: &Path,
    list: Option<&[String]>,
    tables: &[String],
) -> Result<Used> {
    let cx = Context::new(&tool.name, scope, base.to_path_buf(), tool.home.clone());
    let items = tool.integration.items();
    let mut out = Used::default();
    for h in &tool.harnesses {
        let is_listed = list.map(|l| l.iter().any(|id| id == h.id()));
        if !h.scopes().contains(&scope) || is_listed == Some(false) {
            continue;
        }
        let folders = Folders::of(h.as_ref(), scope, tool.home.as_deref())?;
        let recorded = folders.table(scope, base, h.id(), tables).recorded;
        let cx = cx.with_folders(folders);
        if is_listed != Some(true) && !recorded && !h.used(&cx) {
            continue;
        }
        let takes = |item: &Item| {
            h.render(&Integration::example(*item), &cx)
                .is_ok_and(|parts| parts.iter().any(|p| p.name() == item.as_str()))
        };
        if items.iter().any(takes) {
            out.wanted.push(h.id().to_string());
        }
        out.all.push(h.id().to_string());
    }
    Ok(out)
}
