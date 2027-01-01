//! A setup at one scope: the integration of a manifest or of the config,
//! with the config's list of harnesses. The command and the bindings install,
//! remove, and report a setup through this module, so that both follow the
//! list in the same way.

mod forced;
mod limit;
mod parts;

use std::path::{Path, PathBuf};

pub(crate) use limit::bounds;
pub use parts::Toggled;

use super::{Found, Manifest, ManifestTool, config::is_config, config_text, find_config, list};
use crate::{
    Error, Result,
    fs::{self, FileAccess},
    harness::{
        self, Bounds, Edit, FilePermissions, Force, Harness, HarnessList, InstallOptions,
        InstallResult, Scope, Tool, UninstallOptions, check_install, check_uninstall, installed_in,
        is_table_of, read_record, skipped_note, status_within, unknown_note, unknown_tables,
    },
};

/// The harnesses that an install asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Asked<'a> {
    /// None: the config's list says which, or else the record.
    Plain,
    /// The harnesses of `--harness`, or `all` for every harness with files
    /// at the scope. The install adds them to the list.
    Named(&'a [String]),
    /// The harnesses that the user picked, which become the list.
    Picked(&'a [String]),
}

/// What an install or an uninstall does, found before it writes anything:
/// the harnesses that it changes, and the list that it writes into the
/// config.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Change {
    /// The harnesses into which an install installs the setup.
    pub install: Vec<String>,
    /// The harnesses from which the run removes the setup.
    pub remove: Vec<String>,
    /// The list that the run writes, or `None` when the list doesn't change.
    pub list: Option<Vec<String>>,
    /// The harnesses whose parts `--force` applies to, or `None` for every
    /// harness of `install`.
    forced_for: Option<Vec<String>>,
    /// The warnings about the list that the result gives.
    warnings: Vec<String>,
}

/// The config of a setup.
#[derive(Debug, Clone)]
struct Config {
    found: Found,
    text: String,
    /// Whether the config isn't written yet.
    new: bool,
}

impl Config {
    fn manifest(&self) -> Result<Manifest> {
        let Found { path, root, .. } = &self.found;
        Manifest::from_config(&self.text, self.found.is_json(), root, path)
    }
}

/// A setup at one scope, from a config or from another manifest.
#[derive(Debug, Clone)]
pub struct Setup {
    tool: ManifestTool,
    scope: Scope,
    /// The config, or `None` for a setup from another manifest, which has no
    /// list.
    config: Option<Config>,
    /// The limit of the setup, or `None` for a setup that follows every link.
    bounds: Option<Bounds>,
    /// Whether the run has changed files, so that a later refusal leaves it
    /// unfinished.
    changed: bool,
    /// The permissions of the files that an install creates.
    permissions: FilePermissions,
}

/// What the record has at the scope.
struct Recorded {
    tables: Vec<String>,
    /// The id and the table of each harness installed in the folder in use,
    /// in the tool's order.
    installed: Vec<(String, String)>,
    /// The tables of harnesses that the tool doesn't have.
    unknown: Vec<String>,
    /// The record's path, as a report shows it.
    shown: String,
}

impl Recorded {
    /// The installed harnesses.
    fn ids(&self) -> Vec<String> {
        self.installed.iter().map(|(id, _)| id.clone()).collect()
    }

    fn has(&self, id: &str) -> bool {
        self.installed.iter().any(|(i, _)| i == id)
    }

    /// The table of the harness `id` for a folder not in use.
    fn elsewhere(&self, id: &str) -> Option<&str> {
        let in_use = |t: &str| self.installed.iter().any(|(_, table)| table == t);
        self.tables
            .iter()
            .find(|t| is_table_of(t, id) && !in_use(t))
            .map(String::as_str)
    }

    fn has_unknown(&self, id: &str) -> bool {
        self.unknown.iter().any(|t| list::id_of(t) == id)
    }

    /// The warnings about the harnesses that the tool doesn't have and that
    /// `list` leaves out.
    fn unknown(&self, list: &[String]) -> Vec<String> {
        let is_listed = |t: &&String| list.iter().any(|id| id == list::id_of(t));
        let unlisted = self.unknown.iter().filter(|t| !is_listed(t));
        unlisted.map(|t| skipped_note(t, &self.shown)).collect()
    }
}

impl Setup {
    /// The setup of `tool`, from a manifest that the caller gives, at
    /// `scope`. When the manifest is the config of `tool`'s project, the setup
    /// has the limit of a config's setup, but no list.
    pub fn new(tool: ManifestTool, scope: Scope) -> Self {
        let file = tool.manifest.file.as_deref();
        let is_config = file.is_some_and(|f| is_config(f, &tool.project));
        Setup {
            bounds: is_config
                .then(|| bounds(scope, &tool.project, &tool.home))
                .flatten(),
            tool,
            scope,
            config: None,
            changed: false,
            permissions: FilePermissions::new(),
        }
    }

    /// The setup of the config that [`find_config`] finds for the same
    /// arguments, or `None` when it finds none.
    pub fn find(
        scope: Scope,
        root: Option<&Path>,
        cwd: &Path,
        home: &Path,
    ) -> Result<Option<Self>> {
        let Some(found) = find_config(scope, root, cwd, home)? else {
            return Ok(None);
        };
        let text = fs::read_text(&found.path)?
            .ok_or_else(|| Error::file(found.path.display().to_string(), "no such file"))?;
        let project = match scope {
            Scope::User => root.unwrap_or(cwd).to_path_buf(),
            _ => found.root.clone(),
        };
        let config = Config {
            found,
            text,
            new: false,
        };
        Self::of(config, scope, project, home).map(Some)
    }

    /// The setup of a new config named `name` under `root`. This function
    /// doesn't write the config: the first install does. `project` is the
    /// project's directory. The new config reads each standard source.
    pub fn create(
        scope: Scope,
        name: &str,
        root: &Path,
        project: &Path,
        home: &Path,
    ) -> Result<Self> {
        let config = Config {
            found: Found::new_in(&fs::resolve_parents(root)),
            text: config_text(scope, name),
            new: true,
        };
        Self::of(config, scope, project.to_path_buf(), home)
    }

    fn of(config: Config, scope: Scope, project: PathBuf, home: &Path) -> Result<Self> {
        let tool = ManifestTool::new(config.manifest()?, project, home);
        Ok(Setup {
            bounds: bounds(scope, &tool.project, &tool.home),
            tool,
            scope,
            config: Some(config),
            changed: false,
            permissions: FilePermissions::new(),
        })
    }

    /// The setup's tool.
    pub fn tool(&self) -> &ManifestTool {
        &self.tool
    }

    /// The scope.
    pub fn scope(&self) -> Scope {
        self.scope
    }

    /// The config, or `None` for a setup from another manifest.
    pub fn config(&self) -> Option<&Found> {
        self.config.as_ref().map(|c| &c.found)
    }

    /// Whether the config isn't written yet.
    pub fn is_new(&self) -> bool {
        self.config.as_ref().is_some_and(|c| c.new)
    }

    /// The config's list, at a scope where it counts: `None` for a setup from
    /// another manifest, for a config without a list, and at the local scope,
    /// whose files belong to one machine.
    pub fn list(&self) -> Option<&[String]> {
        self.config.as_ref()?;
        match self.scope {
            Scope::Local => None,
            _ => self.tool.manifest().list.as_deref(),
        }
    }

    /// Whether a run can write the config's first list: at the project
    /// scope, unless the project is the home directory, whose config belongs
    /// to the user scope.
    fn writes_first(&self) -> bool {
        self.scope == Scope::Project
            && self
                .config
                .as_ref()
                .is_some_and(|c| !fs::same_dir(&c.found.root, &self.tool.home))
    }

    /// Whether the config has a list, or gets one.
    fn has_list(&self) -> bool {
        self.list().is_some() || self.writes_first()
    }

    /// The harnesses that the files show in use, which a question about the
    /// harnesses offers as already picked. Empty for a setup that has no list
    /// and doesn't get one.
    pub fn in_use(&self) -> Vec<String> {
        match self.config() {
            Some(found) if self.has_list() => {
                list::in_use(self.scope, &found.root, Some(&self.tool.home))
            }
            _ => Vec::new(),
        }
    }

    /// Whether the record of the scope has a harness, in any folder.
    pub fn is_installed(&self) -> Result<bool> {
        Ok(!self.recorded()?.tables.is_empty())
    }

    fn recorded(&self) -> Result<Recorded> {
        let root = harness::root_of(&self.tool, self.scope)?;
        let path = harness::record_of(&self.tool, self.scope)?;
        let shown = fs::shown(&root, &path);
        let record = read_record(&path, &shown)?;
        let home = Some(self.tool.home.as_path());
        let mut installed = Vec::new();
        let harnesses = self.tool.harnesses();
        for h in &harnesses {
            let tables = record.harnesses.keys();
            if let Some((_, table)) = installed_in(h.as_ref(), self.scope, &root, home, tables)? {
                installed.push((h.id().to_string(), table));
            }
        }
        Ok(Recorded {
            unknown: unknown_tables(&harnesses, record.harnesses.keys()),
            shown,
            tables: record.harnesses.into_keys().collect(),
            installed,
        })
    }

    /// The config's list, or else its first one.
    fn base(&self, recorded: &Recorded) -> Vec<String> {
        match (self.list(), &self.config) {
            (Some(list), _) => list.to_vec(),
            (None, Some(c)) => list::first(&recorded.tables, &c.found.root, Some(&self.tool.home)),
            (None, None) => Vec::new(),
        }
    }

    /// `ids` as harnesses of the tool, with `all` as every one with files at
    /// the scope. Refuses an unknown id and a harness without the scope.
    fn known(&self, ids: &[String]) -> Result<Vec<String>> {
        let harnesses = self.tool.harnesses();
        let ids = list::with(Vec::new(), harness::expand(&self.tool, ids, self.scope));
        for id in &ids {
            let h =
                harnesses
                    .iter()
                    .find(|h| h.id() == id)
                    .ok_or_else(|| Error::UnknownHarness {
                        harness: id.clone(),
                    })?;
            if !h.scopes().contains(&self.scope) {
                return Err(Error::UnsupportedScope {
                    harness: id.clone(),
                    scope: self.scope,
                });
            }
        }
        Ok(ids)
    }

    /// The harnesses of `list` that a run acts on: those that the library
    /// knows, with files at the scope, except each one that `named` doesn't
    /// contain and whose setup is only in a folder not in use. Adds a warning
    /// for each id that the library doesn't know, and for each harness left
    /// out because of its folder.
    fn targets(
        &self,
        list: &[String],
        named: &[String],
        recorded: &Recorded,
        warnings: &mut Vec<String>,
    ) -> Vec<String> {
        let harnesses = self.tool.harnesses();
        let mut out = Vec::new();
        for id in list {
            let Some(h) = harnesses.iter().find(|h| h.id() == id) else {
                warnings.push(self.unknown(id));
                continue;
            };
            if !h.scopes().contains(&self.scope) || out.contains(id) {
                continue;
            }
            match recorded.elsewhere(id) {
                Some(table) if !recorded.has(id) && !named.contains(id) => warnings.push(format!(
                    "{id}: skipped, because its setup is only in another folder, {}; `install --scope user --harness {id}` installs it into the folder in use",
                    folder(h.as_ref(), table)
                )),
                _ => out.push(id.clone()),
            }
        }
        out
    }

    /// The config's path, as a report shows it.
    fn shown(&self) -> String {
        self.config
            .as_ref()
            .map(|c| shown_config(&c.found, self.scope))
            .unwrap_or_default()
    }

    /// The warning about an id of the list that the library doesn't know.
    fn unknown(&self, id: &str) -> String {
        unknown_note(id, &self.shown())
    }

    /// The list to write: `list`, or `None` when the config already has it.
    fn changed(&self, list: Vec<String>) -> Option<Vec<String>> {
        (self.list() != Some(&list)).then_some(list)
    }

    /// What an install of `asked` does, or `None` when nothing says which
    /// harnesses to install. Writes nothing.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownHarness`] or [`Error::UnsupportedScope`] for a harness
    /// asked for, and each error of reading the record.
    pub fn plan_install(&self, asked: Asked<'_>) -> Result<Option<Change>> {
        let named = match asked {
            Asked::Plain => Vec::new(),
            Asked::Named(ids) | Asked::Picked(ids) => self.known(ids)?,
        };
        let recorded = self.recorded()?;
        let mut warnings = Vec::new();
        if !self.has_list() {
            let install = match asked {
                Asked::Plain => recorded.ids(),
                _ => named,
            };
            return Ok((!install.is_empty()).then_some(Change {
                install,
                remove: Vec::new(),
                list: None,
                forced_for: None,
                warnings,
            }));
        }
        let list = match asked {
            Asked::Plain if self.list().is_none() && recorded.tables.is_empty() => return Ok(None),
            Asked::Plain => self.base(&recorded),
            Asked::Named(_) => list::with(self.base(&recorded), named.iter().cloned()),
            // The list that the question replaces has no harness known to the
            // library, and an unknown id stays.
            Asked::Picked(_) => {
                let old = self.list().unwrap_or_default().iter();
                let unknown = old.filter(|id| !list::is_known(id)).cloned().collect();
                list::with(unknown, named.iter().cloned())
            }
        };
        let install = self.targets(&list, &named, &recorded, &mut warnings);
        // A harness on the list already has a warning.
        warnings.extend(recorded.unknown(&list));
        let remove: Vec<String> = recorded
            .ids()
            .into_iter()
            .filter(|id| !list.contains(id))
            .collect();
        let nothing = install.is_empty() && remove.is_empty() && recorded.tables.is_empty();
        if asked == Asked::Plain && nothing {
            return Ok(None);
        }
        Ok(Some(Change {
            install,
            remove,
            list: self.changed(list),
            forced_for: matches!(asked, Asked::Named(_)).then_some(named),
            warnings,
        }))
    }

    /// What an uninstall from `harnesses` does. When `harnesses` is empty or
    /// contains `all`, the uninstall removes the setup from every installed
    /// harness. Writes nothing.
    ///
    /// # Errors
    ///
    /// As for [`plan_install`](Setup::plan_install).
    pub fn plan_uninstall(&self, harnesses: &[String]) -> Result<Change> {
        let recorded = self.recorded()?;
        let mut warnings = Vec::new();
        let all = is_all(harnesses);
        let remove = if all {
            recorded.ids()
        } else {
            self.known(harnesses)?
        };
        let mut list = None;
        if self.has_list() && !(all && self.list().is_none() && recorded.tables.is_empty()) {
            let mut new = self.base(&recorded);
            if !all {
                new.retain(|id| {
                    if !remove.contains(id) {
                        return true;
                    }
                    let Some(table) = recorded.elsewhere(id) else {
                        return false;
                    };
                    let at = harness::find(id).map(|h| folder(h.as_ref(), table));
                    warnings.push(format!(
                        "{id} stays on the list, because its setup is still in {}",
                        at.unwrap_or_default()
                    ));
                    true
                });
            }
            let has_other = |id: &str| all && recorded.has_unknown(id);
            warnings.extend(
                new.iter()
                    .filter(|id| !list::is_known(id) && !has_other(id))
                    .map(|id| self.unknown(id)),
            );
            list = self.changed(new);
        }
        // Where both the list and the record have a harness, the run gives only
        // the warning about the record, which says that the setup is still in it.
        if all {
            warnings.extend(recorded.unknown(&[]));
        }
        Ok(Change {
            install: Vec::new(),
            remove,
            list,
            forced_for: None,
            warnings,
        })
    }

    /// The tool with the list of `change`, whose order says which harness
    /// writes a shared part.
    fn tool_for(&self, change: &Change) -> ManifestTool {
        let mut tool = self.tool.clone();
        if let Some(list) = &change.list {
            tool.manifest.set_list(list.clone());
        }
        tool
    }

    fn options(&self, change: &Change, force: &Force) -> InstallOptions {
        let mut opts = InstallOptions::new(change.install.iter().cloned(), self.scope);
        opts.force = force.clone();
        opts.forced_for.clone_from(&change.forced_for);
        opts.bounds.clone_from(&self.bounds);
        opts.permissions.clone_from(&self.permissions);
        opts
    }

    /// The removal of the harnesses that an install finds off the list. It
    /// forces no part, and the install that follows writes again each part
    /// that a staying harness shares.
    fn removal(&self, change: &Change) -> UninstallOptions {
        let mut opts = UninstallOptions::new(change.remove.iter().cloned(), self.scope);
        opts.own_only = true;
        opts.leaving.clone_from(&change.remove);
        opts.bounds.clone_from(&self.bounds);
        opts
    }

    /// Makes every check of [`install`](Setup::install), and writes nothing.
    pub fn check_install(&self, change: &Change, force: &Force) -> Result<()> {
        self.config_place(change)?;
        let tool = self.tool_for(change);
        // The check of the install also reads the files of the other installed
        // harnesses, but it doesn't run when the change installs nothing, so
        // the removal has a separate check.
        if !change.remove.is_empty() {
            check_uninstall(&tool, &self.removal(change))?;
        }
        if !change.install.is_empty() {
            // The install runs after the removal, which can leave a harness
            // without a part that it shared, so the check leaves out the
            // harnesses of the removal.
            let mut opts = self.options(change, force);
            opts.without.clone_from(&change.remove);
            check_install(&tool, &opts)?;
        }
        Ok(())
    }

    /// Writes the config, when it is new or its list changes. This function
    /// checks only the config's place, so the caller makes the other checks of
    /// the run first.
    pub fn write(&mut self, change: &Change) -> Result<()> {
        let place = self.config_place(change)?;
        let (Some(place), Some(config)) = (place, &mut self.config) else {
            return Ok(());
        };
        if let Some(new) = &change.list {
            let display = config.found.path.display().to_string();
            config.text = list::write(&config.text, config.found.is_json(), &display, new)?;
        }
        fs::write_atomic(&place, &config.text)?;
        config.new = false;
        self.changed = true;
        if let Some(list) = &change.list {
            self.tool.manifest.set_list(list.clone());
        }
        Ok(())
    }

    /// Reads the setup's sources again, after something else changed them.
    /// A later refusal of the same run is then [`Error::Unfinished`].
    ///
    /// # Errors
    ///
    /// When a source can't be read or used. A refusal is an
    /// [`Error::Unfinished`].
    pub fn reload(&mut self) -> Result<()> {
        self.changed = true;
        if let Some(config) = &self.config {
            self.tool.manifest = config.manifest().map_err(Error::unfinished)?;
        }
        Ok(())
    }

    /// Sets who can use the files that an [`install`](Setup::install) creates,
    /// as pairs of a path and its access, such as for a file that a migration
    /// deleted. The library gives a new file its access before it writes the
    /// text. A file that already exists keeps its own. See
    /// [`fs::write_atomic_with`] for the access to pass.
    pub fn set_file_permissions(
        &mut self,
        files: impl IntoIterator<Item = (PathBuf, impl Into<FileAccess>)>,
    ) {
        let files = files.into_iter();
        let files = files.map(|(path, given)| (fs::place(&path).unwrap_or(path), given.into()));
        self.permissions = files.collect();
    }

    /// `error`, or its [`unfinished`](Error::unfinished) form when the run has
    /// already changed files.
    fn after_changes(&self, error: Error) -> Error {
        if self.changed {
            error.unfinished()
        } else {
            error
        }
    }

    /// Does what `change`, from [`plan_install`](Setup::plan_install), says:
    /// makes every check, writes the config, removes the setup from each
    /// harness of `change.remove`, and installs it into each harness of
    /// `change.install`, where it writes the parts of `force` whatever their
    /// state. If a run fails after the checks, the same run again completes
    /// it.
    ///
    /// # Errors
    ///
    /// Each refusal comes before any write, except one in
    /// [`Error::Unfinished`].
    pub fn install(&mut self, change: &Change, force: &Force) -> Result<InstallResult> {
        let result = self
            .run_install(change, force)
            .map_err(|e| self.after_changes(e))?;
        self.changed = false;
        Ok(self.reported(result, change))
    }

    fn run_install(&mut self, change: &Change, force: &Force) -> Result<InstallResult> {
        self.check_install(change, force)?;
        self.write(change)?;
        let removed = if change.remove.is_empty() {
            None
        } else {
            let removed = harness::uninstall(&self.tool, &self.removal(change))?;
            self.changed = true;
            Some(removed)
        };
        Ok(match removed {
            Some(removed) if change.install.is_empty() => removed,
            None if change.install.is_empty() => self.status_of(&change.install)?,
            removed => {
                let mut result = harness::install(&self.tool, &self.options(change, force))?;
                if let Some(removed) = removed {
                    result = result.with_earlier(removed.harnesses);
                    result.warnings = list::with(removed.warnings, result.warnings);
                }
                result
            }
        })
    }

    fn status_of(&self, ids: &[String]) -> Result<InstallResult> {
        status_within(&self.tool, ids, self.scope, self.bounds.clone())
    }

    /// The options of the uninstall that `change` describes.
    fn uninstall_options(&self, change: &Change, force: bool) -> UninstallOptions {
        let mut opts =
            UninstallOptions::new(change.remove.iter().cloned(), self.scope).force(force);
        if let Some(list) = change.list.as_deref().or_else(|| self.list()) {
            opts.leaving.clone_from(&change.remove);
            opts.leaving.retain(|id| !list.contains(id));
        }
        opts.bounds.clone_from(&self.bounds);
        opts
    }

    /// Does what `change`, from [`plan_uninstall`](Setup::plan_uninstall),
    /// says: makes every check, writes the config's list, and removes the
    /// setup, with `force` also each part that the user edited.
    ///
    /// # Errors
    ///
    /// Each refusal comes before any write.
    pub fn uninstall(&mut self, change: &Change, force: bool) -> Result<InstallResult> {
        let opts = self.uninstall_options(change, force);
        self.config_place(change)?;
        check_uninstall(&self.tool_for(change), &opts)?;
        self.write(change)?;
        let result = harness::uninstall(&self.tool, &opts)?;
        self.changed = false;
        Ok(self.reported(result, change))
    }

    /// `result` with what `change` says of the list.
    fn reported(&self, mut result: InstallResult, change: &Change) -> InstallResult {
        result.warnings.extend(change.warnings.iter().cloned());
        result.list = change.list.as_ref().map(|ids| HarnessList {
            config: self.shown(),
            harnesses: ids.clone(),
        });
        result
    }

    /// Whether `harnesses` ask for the whole setup, which the list and the
    /// record then give.
    fn is_whole(&self, harnesses: &[String]) -> bool {
        harnesses.is_empty() || (self.has_list() && is_all(harnesses))
    }

    /// The state of the setup in `harnesses`. Without any, or with `all` where
    /// the config has a list or can get one, the result gives the state in
    /// every harness that is on the list or in the record, and says which
    /// harnesses are in only one of the two. When the record has no harness,
    /// such a result contains no harness either.
    pub fn status(&self, harnesses: &[String]) -> Result<InstallResult> {
        let recorded = self.recorded()?;
        let mut warnings = Vec::new();
        let mut ids = recorded.ids();
        let (mut not_listed, mut not_installed) = (Vec::new(), Vec::new());
        if let Some(list) = self.list() {
            let listed = self.targets(list, harnesses, &recorded, &mut warnings);
            if self.is_whole(harnesses) && !recorded.tables.is_empty() {
                not_listed.clone_from(&ids);
                not_listed.retain(|id| !list.contains(id));
                not_installed.clone_from(&listed);
                not_installed.retain(|id| !recorded.has(id));
                ids = list::with(listed, ids);
            }
        }
        if self.is_whole(harnesses) {
            warnings.extend(recorded.unknown(self.list().unwrap_or_default()));
        } else {
            ids = harness::expand(&self.tool, harnesses, self.scope);
        }
        let mut result = self.status_of(&ids)?;
        result.warnings.extend(warnings);
        result.not_listed = not_listed;
        result.not_installed = not_installed;
        Ok(result)
    }

    /// The edits of the parts of `harnesses`, or, as for
    /// [`status`](Setup::status), of every installed harness.
    pub fn edits(&self, harnesses: &[String]) -> Result<Vec<Edit>> {
        let ids = if self.is_whole(harnesses) {
            self.recorded()?.ids()
        } else {
            harness::expand(&self.tool, harnesses, self.scope)
        };
        harness::edits_within(&self.tool, ids, self.scope, self.bounds.clone())
    }
}

fn is_all(harnesses: &[String]) -> bool {
    harnesses.is_empty() || harnesses.iter().any(|h| h == "all")
}

/// The folder of `table`, a table of `harness` in a record of the user
/// scope, as a message shows it: the folder in the table's name, else the
/// harness's default folder.
fn folder(harness: &dyn Harness, table: &str) -> String {
    let at = table.split_once('@').map_or_else(
        || harness.default_user_folder().unwrap_or_default(),
        |(_, folder)| folder,
    );
    if Path::new(at).is_absolute() {
        at.to_string()
    } else {
        format!("~/{at}")
    }
}

/// The path of the config `found` at `scope`, as a report shows it.
pub(crate) fn shown_config(found: &Found, scope: Scope) -> String {
    let path = fs::shown(&found.root, &found.path);
    match scope {
        Scope::User => format!("~/{path}"),
        _ => path,
    }
}
