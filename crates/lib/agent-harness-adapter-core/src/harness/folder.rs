//! The folders that a user moved with a variable of the environment, such as
//! `CLAUDE_CONFIG_DIR` (`KIT-29`). A harness gives only default locations.
//! This module finds the folders in use, and replaces the default folder in
//! each location with the folder in use.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use crate::{
    Error, Result, fs,
    harness::{Context, Harness, Reads, Scope, record::Record},
    integration::Item,
};

// sokf:begin folder-variable
/// A variable of the environment with which a user moves one of a harness's
/// folders at the user scope, built with [`FolderVariable::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct FolderVariable {
    /// The variable's name, such as `CLAUDE_CONFIG_DIR`.
    pub name: &'static str,
    /// The default folder moved by the variable, relative to the home
    /// directory and `/`-separated, such as `.claude`.
    pub folder: &'static str,
    /// The `/`-separated path of the moved folder inside the folder given
    /// by the variable, or an empty text when the variable gives the moved
    /// folder itself.
    pub inside: &'static str,
    /// Whether the harness expands a leading `~` in the variable's value.
    pub expands_tilde: bool,
    /// Whether the harness might load its global folder too while the
    /// variable is set: the folder that the harness's next variable for the
    /// same default folder gives, or else the default folder.
    pub keeps_default: bool,
}

impl FolderVariable {
    /// The variable `name`, whose value replaces the default `folder`.
    pub const fn new(name: &'static str, folder: &'static str) -> Self {
        FolderVariable {
            name,
            folder,
            inside: "",
            expands_tilde: false,
            keeps_default: false,
        }
    }

    /// The variable, with the moved folder at `path` inside the folder given
    /// by the variable.
    #[must_use]
    pub const fn inside(mut self, path: &'static str) -> Self {
        self.inside = path;
        self
    }

    /// The variable of a harness that expands a leading `~` in the value.
    #[must_use]
    pub const fn expands_tilde(mut self) -> Self {
        self.expands_tilde = true;
        self
    }

    /// The variable of a harness that might load its global folder too
    /// ([`keeps_default`](FolderVariable#structfield.keeps_default)).
    #[must_use]
    pub const fn keeps_default(mut self) -> Self {
        self.keeps_default = true;
        self
    }
}
// sokf:end folder-variable

// sokf:begin folders
/// One default folder of a harness, moved by a variable.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Moved {
    /// The default folder, relative to the home directory.
    folder: &'static str,
    /// The folder in use, or `None` when the variable's value isn't an
    /// absolute path, which the library accepts only at the project and the
    /// local scope.
    to: Option<PathBuf>,
    /// The folder given by the variable: `to`, or a folder that contains
    /// `to`.
    given: PathBuf,
    /// When the harness might load its global folder too, the variable's
    /// name and the global folder: the folder that the next variable gives,
    /// or else the default folder.
    global: Option<(&'static str, PathBuf)>,
}

/// The moved folders of one harness. Empty when no variable moves one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Folders {
    /// The harness's main default folder, which its first variable moves.
    main: &'static str,
    moved: Vec<Moved>,
}
// sokf:end folders

/// `rel`, a `/`-separated path, under `base`, with the system's separator.
fn join(base: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .filter(|c| !c.is_empty())
        .fold(base.to_path_buf(), |p, c| p.join(c))
}

/// `path`, which is the moved folder `folder` or a path in it, as the library
/// shows and records it: relative to `root` when `folder` or a directory above
/// it is the root, or else the whole path. The function follows no link at
/// `folder` or below it, so that the text stays the same whatever the folder
/// contains.
// sokf-implements: KIT-29_AC-7
fn shown(root: &Path, folder: &Path, path: &Path) -> String {
    // Without a separator at the end, which would make `is_symlink` follow the
    // link, and which the text must not have.
    let [folder, path] = [folder, path].map(|p| p.components().collect::<PathBuf>());
    let is_root = |dir: &&Path| {
        *dir == root || (fs::same_dir(dir, root) && (*dir != folder || !folder.is_symlink()))
    };
    match folder.ancestors().find(is_root) {
        Some(root) => fs::shown(root, &path),
        None => path.display().to_string(),
    }
}

impl Folders {
    /// The moved folders of `harness`, from the variables of the
    /// environment. The variables count only when `home`, the user's home
    /// directory for the run, is the home directory of the environment, so
    /// that a run with another home directory, such as a test's, never reads
    /// or writes the user's real settings.
    // sokf-implements: KIT-29_AC-2
    pub(crate) fn of(harness: &dyn Harness, scope: Scope, home: Option<&Path>) -> Result<Self> {
        let variables = harness.folder_variables();
        let Some(home) = home.filter(|_| !variables.is_empty()) else {
            return Ok(Folders::default());
        };
        if !fs::home_dir().is_some_and(|h| fs::same_dir(&h, home)) {
            return Ok(Folders::default());
        }
        Self::resolve(variables, scope, home, |name| std::env::var_os(name))
    }

    /// The folders moved by `variables`, with the value of each variable
    /// from `var`. For each default folder, the first variable whose value
    /// isn't empty counts. If that variable gives the default folder itself
    /// as an absolute path, the folder doesn't move. At the user scope,
    /// refuses a value that isn't an absolute path or isn't valid UTF-8.
    // sokf-implements: KIT-29_AC-1
    // sokf-implements: KIT-29_AC-3
    // sokf-implements: KIT-29_AC-5
    // sokf-implements: KIT-29_AC-13
    fn resolve(
        variables: &[FolderVariable],
        scope: Scope,
        home: &Path,
        var: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self> {
        let mut out = Folders {
            main: variables.first().map_or("", |v| v.folder),
            moved: Vec::new(),
        };
        let mut settled = Vec::new();
        for (i, v) in variables.iter().enumerate() {
            if settled.contains(&v.folder) {
                continue;
            }
            let Some(value) = var(v.name).filter(|v| !v.is_empty()) else {
                continue;
            };
            settled.push(v.folder);
            let value = Path::new(&value);
            // sokf-implements: HAR-18_AC-2
            let given = match value.strip_prefix("~") {
                Ok(rest) if v.expands_tilde => home.join(rest),
                _ => value.to_path_buf(),
            };
            // A relative value never counts as the default folder, because
            // the folder that it gives depends on the directory where the
            // harness starts.
            let absolute = given.is_absolute();
            // sokf-implements: KIT-15_AC-9
            let given = if absolute {
                fs::resolve_parents(&given)
            } else {
                given
            };
            let to = join(&given, v.inside);
            if absolute && fs::same_dir(&to, &home.join(v.folder)) {
                continue;
            }
            if scope == Scope::User {
                if !absolute {
                    return Err(Error::RelativeFolder {
                        variable: v.name.to_string(),
                        value: value.display().to_string(),
                    });
                }
                // A location is text. The text of a path that isn't valid
                // UTF-8 would be the path of another folder.
                if to.to_str().is_none() {
                    return Err(Error::Refused(format!(
                        "{} is not valid UTF-8: `{}`",
                        v.name,
                        value.display()
                    )));
                }
            }
            out.moved.push(Moved {
                folder: v.folder,
                to: absolute.then_some(to),
                given,
                global: v.keeps_default.then(|| {
                    (
                        v.name,
                        Self::global(&variables[i + 1..], v.folder, home, &var),
                    )
                }),
            });
        }
        Ok(out)
    }

    /// The global folder of a harness whose default folder is `folder`: the
    /// one that the first of `variables` with an absolute path gives, or else
    /// the default folder under `home`.
    fn global(
        variables: &[FolderVariable],
        folder: &str,
        home: &Path,
        var: impl Fn(&str) -> Option<OsString>,
    ) -> PathBuf {
        variables
            .iter()
            .filter(|v| v.folder == folder)
            .find_map(|v| {
                let given = PathBuf::from(var(v.name)?);
                given
                    .is_absolute()
                    .then(|| join(&fs::resolve_parents(&given), v.inside))
            })
            .unwrap_or_else(|| home.join(folder))
    }

    /// The entry for the moved default folder that is or contains the
    /// location `rel`, and the rest of `rel` after that folder. `None` when
    /// no variable moves `rel`.
    fn find<'a>(&self, rel: &'a str) -> Option<(&Moved, &'a str)> {
        self.moved.iter().find_map(|m| {
            let rest = rel.strip_prefix(m.folder)?;
            (rest.is_empty() || rest.starts_with('/')).then_some((m, rest))
        })
    }

    /// The path of `rel`, a default location, in the folder to which a
    /// variable moves it, or else under `home`. `None` when the variable's
    /// value isn't an absolute path.
    pub(crate) fn path(&self, home: &Path, rel: &str) -> Option<PathBuf> {
        match self.find(rel) {
            Some((m, rest)) => m.to.as_deref().map(|to| join(to, rest)),
            None => Some(home.join(rel)),
        }
    }

    /// Whether no variable moves a folder.
    pub(super) fn is_empty(&self) -> bool {
        self.moved.is_empty()
    }

    /// The location of `rel`, a default location, in the folder in use, as
    /// [`shown`] gives it.
    pub(crate) fn location(&self, root: &Path, rel: &str) -> String {
        let found = self.find(rel);
        found
            .and_then(|(m, rest)| Some((m.to.as_deref()?, rest)))
            .map_or_else(
                || rel.to_string(),
                |(to, rest)| shown(root, to, &join(to, rest)),
            )
    }

    /// The main folder in use, when a variable moves it.
    pub(crate) fn main(&self) -> Option<&Path> {
        self.moved
            .iter()
            .find(|m| m.folder == self.main)
            .and_then(|m| m.to.as_deref())
    }

    /// The folders given by the variables, which an uninstall never removes.
    pub(crate) fn given(&self) -> impl Iterator<Item = &Path> {
        self.moved.iter().map(|m| m.given.as_path())
    }

    /// The table of the harness `id` in a record whose tables are `tables`.
    /// When a variable moves one of the harness's folders at the user scope,
    /// the table is the one for the main folder in use, even when its name
    /// gives another path to that folder, such as a symbolic link. The main
    /// folder in use is the default one when only another folder moves, as
    /// Copilot's skills do when `COPILOT_HOME` gives `~/.copilot`. When no
    /// folder moves, the table's name is `id`.
    // sokf-implements: KIT-29_AC-8
    pub(crate) fn table<'a>(
        &self,
        scope: Scope,
        root: &Path,
        id: &str,
        tables: impl IntoIterator<Item = &'a String>,
    ) -> Table {
        let mut tables = tables.into_iter();
        if scope != Scope::User || self.moved.is_empty() {
            return Table {
                recorded: tables.any(|t| t == id),
                name: id.to_string(),
            };
        }
        let default = join(root, self.main);
        let to = self.main().unwrap_or(&default);
        let found = table_for(root, id, to, tables);
        Table {
            recorded: found.is_some(),
            name: found.unwrap_or_else(|| format!("{id}@{}", shown(root, to, to))),
        }
    }

    /// The moved folders of `harness` at the install that wrote `table`, a
    /// table of a record, found from the table's name. The variable that
    /// moved the main folder also moved the harness's other folders that it
    /// can move.
    pub(super) fn recorded(harness: &dyn Harness, root: &Path, table: &str) -> Self {
        let variables = harness.folder_variables();
        let mut out = Folders {
            main: variables.first().map_or("", |v| v.folder),
            moved: Vec::new(),
        };
        let Some(main) = recorded_folder(root, table, harness.id()) else {
            return out;
        };
        for by in variables.iter().filter(|v| v.folder == out.main) {
            if !main.ends_with(by.inside) {
                continue;
            }
            let depth = Path::new(by.inside).components().count();
            let Some(given) = main.ancestors().nth(depth) else {
                continue;
            };
            for v in variables.iter().filter(|v| v.name == by.name) {
                if !out.moved.iter().any(|m| m.folder == v.folder) {
                    out.moved.push(Moved {
                        folder: v.folder,
                        to: Some(join(given, v.inside)),
                        given: given.to_path_buf(),
                        global: None,
                    });
                }
            }
        }
        out
    }

    /// The warning for an install of the harness `id` in a moved folder
    /// while `record` lists it in its global folder too, when the harness
    /// might load both.
    // sokf-implements: KIT-29_AC-11
    pub(super) fn both(&self, root: &Path, id: &str, record: &Record) -> Option<String> {
        let main = self.moved.iter().find(|m| m.folder == self.main)?;
        let (variable, global) = main.global.as_ref()?;
        if main.to.as_ref().is_some_and(|to| fs::same_dir(to, global)) {
            return None;
        }
        let recorded = if fs::same_dir(global, &join(root, self.main)) {
            record.harnesses.contains_key(id)
        } else {
            table_for(root, id, global, record.harnesses.keys()).is_some()
        };
        let shown = fs::shown_from_home(root, global);
        recorded.then(|| {
            format!(
                "{id} might also load the parts of the earlier install in {shown}. Run `uninstall` without {variable} to remove them"
            )
        })
    }
}

/// The name of a harness's table in a record, and whether the record has it.
pub(crate) struct Table {
    /// The harness's id, or `<id>@<folder>` for a moved folder.
    pub(crate) name: String,
    /// Whether the record has the table, and so the harness is installed.
    pub(crate) recorded: bool,
}

/// The folder in the name of `table`, when it is a table of the harness
/// `id` for a moved folder.
fn folder_of<'a>(table: &'a str, id: &str) -> Option<&'a str> {
    table.strip_prefix(id)?.strip_prefix('@')
}

/// The path of the folder that [`folder_of`] gives for `table`. The function
/// resolves a `..` in the path, because an earlier version recorded the folder
/// as the variable gave it.
// sokf-implements: KIT-29_AC-8
fn recorded_folder(root: &Path, table: &str, id: &str) -> Option<PathBuf> {
    folder_of(table, id).map(|folder| fs::resolve_parents(&root.join(folder)))
}

/// The table in `tables` for the harness `id` in the folder `to`.
fn table_for<'a>(
    root: &Path,
    id: &str,
    to: &Path,
    tables: impl IntoIterator<Item = &'a String>,
) -> Option<String> {
    tables
        .into_iter()
        .find(|t| recorded_folder(root, t, id).is_some_and(|f| fs::same_dir(&f, to)))
        .cloned()
}

/// Whether `table` is a table of the harness `id`, for any folder.
pub(crate) fn is_table_of(table: &str, id: &str) -> bool {
    table == id || folder_of(table, id).is_some()
}

/// The moved folders of `harness` at `scope`, and the name of its table
/// among `tables`, the tables of a record under `root`. `None` when the
/// record has no table of the harness for the folder in use. The function
/// refuses a variable's value, such as a relative path, only when the record
/// lists the harness.
pub(crate) fn installed_in<'a>(
    harness: &dyn Harness,
    scope: Scope,
    root: &Path,
    home: Option<&Path>,
    tables: impl IntoIterator<Item = &'a String> + Clone,
) -> Result<Option<(Folders, String)>> {
    let id = harness.id();
    if !tables.clone().into_iter().any(|t| is_table_of(t, id)) {
        return Ok(None);
    }
    let folders = Folders::of(harness, scope, home)?;
    let table = folders.table(scope, root, id, tables);
    Ok(table.recorded.then_some((folders, table.name)))
}

/// The locations from which `harness` loads `item` at `cx`, in the folders
/// in use.
// sokf-implements: KIT-29_AC-1
pub(super) fn reads(harness: &dyn Harness, item: Item, cx: &Context) -> Result<Reads> {
    let mut reads = harness.reads(item, cx)?;
    // Two default locations can move to the same location, which the harness
    // loads once.
    let mut seen = Vec::new();
    for list in [&mut reads.always, &mut reads.maybe] {
        for l in std::mem::take(list) {
            let at = cx.location(&l);
            if at == l || !seen.contains(&at) {
                seen.push(at.clone());
                list.push(at);
            }
        }
    }
    Ok(reads)
}

// sokf:begin user-folder
/// The folder of `harness` at the user scope, in the home directory `home`:
/// its default folder ([`Harness::default_user_folder`]), or the folder to
/// which the user moved it with a variable
/// ([`Harness::folder_variables`]). The variables count only when `home` is
/// the home directory of the environment. `None` for a harness without a
/// default folder. With this function, a tool can find a file that the
/// library doesn't write, such as Claude Code's `.claude.json`, which is in
/// this folder when `CLAUDE_CONFIG_DIR` is set.
///
/// # Errors
///
/// [`Error::RelativeFolder`] when the variable's value isn't an absolute
/// path, and [`Error::Refused`] when the value isn't valid UTF-8.
// sokf-implements: KIT-15_AC-9
// sokf-implements: KIT-29_AC-12
pub fn user_folder(harness: &dyn Harness, home: &Path) -> Result<Option<PathBuf>> {
    let Some(folder) = harness.default_user_folder() else {
        return Ok(None);
    };
    let home = fs::resolve_parents(home);
    Ok(Folders::of(harness, Scope::User, Some(&home))?.path(&home, folder))
}
// sokf:end user-folder

#[cfg(test)]
mod tests;
