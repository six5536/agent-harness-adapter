//! Migration from Claude Code: at the first install from the config, or
//! at any install with `--migrate`, Claude Code's setup moves into the config's
//! sources, so that every agent gets it. The install that follows points the
//! harnesses at the sources or copies the setup back. Every check comes before
//! the first write, so that a refused migration leaves every file as it was.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsString,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use agent_harness_adapter_core::{
    DeclinedStore, Error as CoreError, Integration, Item, Scope,
    claude::Claude,
    fs::{self as kit_fs, FileAccess},
    harness::{same_text, user_folder},
    integration::{Agent, Skill},
    jsonc::without_mark,
};

use crate::error::{Error, Result};

mod apply;
mod git;
mod hooks;
mod instructions;
mod permissions;
mod sources;
mod subfolders;

pub use apply::apply;
pub use git::check_git;
use hooks::hooks;
use instructions::instructions;
use permissions::{has_more_readers, permissions};
use sources::Sources;
use subfolders::has_agents;

/// One move: what, from where, to where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub what: String,
    pub from: PathBuf,
    pub to: PathBuf,
}

/// The migration, planned: the moves, and what is left with a reason.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub moves: Vec<Move>,
    pub left: Vec<String>,
    /// Each file that changes, with its new text, or `None` for a file that the
    /// migration deletes because nothing is left in it.
    pub writes: Vec<(PathBuf, Option<String>)>,
    /// Each new file that isn't text, with its bytes: a hidden file of a skill,
    /// which the install after the migration leaves out. They aren't in `writes`,
    /// because the check of that install reads only the texts there.
    pub bytes: Vec<(PathBuf, Vec<u8>)>,
    /// Each file or link that the migration deletes after it copies the content
    /// there to another place.
    pub moved: Vec<PathBuf>,
    /// Each file of a skill or an agent that the migration copies to another
    /// place, unless the file is empty, by its path before the move, which can
    /// lead through a link.
    pub copied: Vec<PathBuf>,
    /// The permissions, the group, and on Linux the access control list of each
    /// file that the migration or the install after it creates from one of Claude
    /// Code's files, by the path of the new file. A link without a target, or to
    /// the null device, has none.
    pub permissions: HashMap<PathBuf, FileAccess>,
    /// What the user should know before the move, for the list of moves.
    pub notes: Vec<String>,
    /// Each source of the config into which something moves.
    sources: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl Plan {
    /// Whether there is anything to move.
    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
    }

    /// The moves and what is left, as lines for the user, with each path
    /// shown as `kit_fs::shown` gives it, like the rest of the output. Each
    /// line is escaped, so that no file name hides a move.
    pub fn describe(&self, base: &Path) -> String {
        let rel = |p: &Path| kit_fs::shown(base, p);
        let title = if self.is_empty() {
            "nothing of Claude Code's setup to move into the config's sources:"
        } else {
            "Claude Code's setup to move into the config's sources:"
        };
        let mut lines = vec![title.to_string()];
        let moves = self.moves.iter();
        lines.extend(moves.map(|m| format!("  {}: {} -> {}", m.what, rel(&m.from), rel(&m.to))));
        lines.extend(self.left.iter().map(|l| format!("  not migrated: {l}")));
        lines.extend(self.notes.iter().map(|note| format!("  note: {note}")));
        let lines = lines.iter().map(|line| kit_fs::one_line(line));
        lines.flat_map(|line| [line, "\n".into()]).collect()
    }

    /// The sources that the user edits after the migration, as a list in a
    /// sentence.
    pub fn sources(&self, base: &Path) -> String {
        let shown: Vec<String> = self
            .sources
            .iter()
            .map(|s| kit_fs::shown(base, s))
            .collect();
        match shown.as_slice() {
            [] => String::new(),
            [one] => one.clone(),
            [one, two] => format!("{one} and {two}"),
            [first @ .., last] => format!("{}, and {last}", first.join(", ")),
        }
    }

    /// Plans `step`, a move into `source`.
    fn add_move(&mut self, step: Move, source: &Path) {
        self.moves.push(step);
        if !self.sources.iter().any(|s| s == source) {
            self.sources.push(source.to_path_buf());
        }
    }

    /// Plans that the new file `to` gets the permissions of `from`. On Windows,
    /// `to` gets the default ones, because a later install couldn't replace a
    /// read-only file.
    fn keep_permissions(&mut self, from: &Path, to: PathBuf) {
        if cfg!(unix)
            && let Some(kept) = permissions(from)
        {
            self.permissions.insert(to, kept);
        }
    }

    /// Plans the permissions of the source `to`, which gets a text from `from`.
    /// A source that exists keeps its own, with a note when the migration adds
    /// the text to it (`is_added`) and more users can read `to` than `from`.
    fn keep_source(&mut self, root: &Path, from: &Path, to: &Path, is_added: bool) {
        if !to.exists() {
            self.keep_permissions(from, to.to_path_buf());
        } else if is_added && has_more_readers(to, from) {
            self.notes.push(format!(
                "more users can read {} than {}",
                kit_fs::shown(root, to),
                kit_fs::shown(root, from)
            ));
        }
    }

    /// Every file the migration changes or removes.
    fn touched(&self) -> Vec<&Path> {
        let writes = self.writes.iter().map(|(p, _)| p);
        let writes = writes.chain(self.bytes.iter().map(|(p, _)| p));
        let mut out: Vec<&Path> = writes.chain(&self.moved).map(PathBuf::as_path).collect();
        out.sort();
        out.dedup();
        out
    }

    /// Each write and each deletion as its path, its bytes if it is a write, and
    /// its place, or no place for a path that leads through too many links. A
    /// write goes to the file behind every link, but a deletion deletes only the
    /// link.
    fn places(&self) -> impl Iterator<Item = (&Path, Option<&[u8]>, Option<PathBuf>)> {
        let writes = self.writes.iter().map(|(path, text)| match text {
            Some(text) => (path.as_path(), Some(text.as_bytes()), kit_fs::place(path)),
            None => (path.as_path(), None, kit_fs::own_place(path)),
        });
        let bytes = self.bytes.iter();
        let bytes = bytes.map(|(p, b)| (p.as_path(), Some(b.as_slice()), kit_fs::place(p)));
        let moved = self.moved.iter();
        let moved = moved.map(|p| (p.as_path(), None, kit_fs::own_place(p)));
        writes.chain(bytes).chain(moved)
    }

    /// Refuses two changes of one file, because the later one would undo the
    /// earlier one. Also refuses a path that leads through too many links,
    /// because such a path has no place to compare. `options` are those of
    /// [`plan`].
    fn check_places(&self, options: &str) -> Result<()> {
        let mut seen: HashMap<PathBuf, &Path> = HashMap::new();
        for (path, _, place) in self.places() {
            let Some(place) = place else {
                return Err(Error::Usage(format!(
                    "cannot migrate: {} leads through too many links; fix the links, then run `agent-harness-adapter install{options} --migrate`",
                    path.display()
                )));
            };
            if let Some(other) = seen.insert(place, path) {
                return Err(Error::Usage(format!(
                    "cannot migrate: {} and {} lead to one file, and the migration changes both; replace the link with a copy of the file, then run `agent-harness-adapter install{options} --migrate`",
                    other.display(),
                    path.display()
                )));
            }
        }
        Ok(())
    }
}

/// Where Claude Code's setup and the config's sources are.
struct Places {
    claude_md: PathBuf,
    settings: PathBuf,
    claude_dir: PathBuf,
    /// `claude_dir` as messages show it: `.claude`, or the folder to which
    /// `CLAUDE_CONFIG_DIR` moves it.
    claude_name: String,
    sources: Sources,
    /// Whether the setup is a project's, and not the user's.
    in_project: bool,
}

/// Claude Code's folder at `scope`: `.claude` under `root`, or, at user
/// scope, the folder to which `CLAUDE_CONFIG_DIR` moves it.
fn claude_dir(scope: Scope, root: &Path) -> Result<PathBuf> {
    let user = match scope {
        Scope::User => user_folder(&Claude, root)?,
        _ => None,
    };
    Ok(user.unwrap_or_else(|| root.join(".claude")))
}

fn places(
    scope: Scope,
    root: &Path,
    integration: &Integration,
    declined: &dyn DeclinedStore,
) -> Result<Places> {
    let user = scope == Scope::User;
    let claude_dir = claude_dir(scope, root)?;
    Ok(Places {
        claude_md: if user {
            claude_dir.join("CLAUDE.md")
        } else {
            root.join("CLAUDE.md")
        },
        settings: claude_dir.join("settings.json"),
        claude_name: kit_fs::shown(root, &claude_dir),
        claude_dir,
        sources: Sources::new(scope, integration, declined)?,
        in_project: !user,
    })
}

fn read(path: &Path) -> Result<Option<String>> {
    Ok(kit_fs::read_text(path)?)
}

/// The content of a file.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Content {
    Text(String),
    /// The bytes of a file that isn't UTF-8 text.
    Bytes(Vec<u8>),
}

/// The content of the file at `path`, or `None` when the file is absent. The
/// content is bytes only when [`read`] refuses the file because it isn't text.
/// Any other error, such as for a named pipe or a file that is too large, stays
/// an error.
fn read_content(path: &Path) -> Result<Option<Content>> {
    match kit_fs::read_text(path) {
        Err(CoreError::Io { source, .. }) if source.kind() == ErrorKind::InvalidData => {
            let bytes = fs::read(path).map_err(|e| kit_fs_error(path, e))?;
            Ok(Some(Content::Bytes(bytes)))
        }
        text => Ok(text?.map(Content::Text)),
    }
}

/// The migration of Claude Code's setup at `scope` under `root` (the project
/// root, or the home directory), into the sources of the config's
/// `integration`, checked for conflicts. An item that `declined` lists for Claude
/// Code stays. `options` contains the options, each after a space, that make the
/// command in a refusal act on the same setup.
pub fn plan(
    scope: Scope,
    root: &Path,
    integration: &Integration,
    declined: &dyn DeclinedStore,
    options: &str,
) -> Result<Plan> {
    let p = places(scope, root, integration, declined)?;
    let mut plan = Plan::default();
    instructions(&p, root, &mut plan)?;
    for item in [Item::Skills, Item::Agents] {
        let source = p.sources.get(item);
        let there = source.map(|source| SourceItems::new(source, item, integration));
        folders(&p, root, item, there, options, &mut plan)?;
    }
    hooks(&p, root, &mut plan)?;
    for (file, what) in [
        ("commands", "slash commands"),
        ("settings.local.json", "personal"),
    ] {
        if p.claude_dir.join(file).exists() {
            plan.left.push(format!("{}/{file} ({what})", p.claude_name));
        }
    }
    servers(&p, root, &mut plan);
    plan.check_places(options)?;
    Ok(plan)
}

/// Says why the project's `.mcp.json` stays. Claude Code loads it there, and
/// loads no such file in the home directory.
fn servers(p: &Places, root: &Path, plan: &mut Plan) {
    let file = root.join(".mcp.json");
    if !p.in_project || !file.exists() {
        return;
    }
    let is_file = |source: &Path| kit_fs::place(source) == kit_fs::place(&file);
    let why = match p.sources.target(Item::Mcp) {
        _ if p.sources.get(Item::Mcp).is_some_and(is_file) => {
            "already the config's source".to_string()
        }
        Ok(source) => format!(
            "to give its servers to every agent, move them to {} yourself",
            kit_fs::shown(root, source)
        ),
        Err(why) => why,
    };
    plan.left.push(format!(".mcp.json ({why})"));
}

/// Plans the move of each skill directory, or of each agent `<name>.md`, as
/// `item` says, from Claude Code's folder to the config's source. One that is
/// already there, as [`SourceItems::find`] finds it, with the same content is most
/// likely a tool's, and stays where it is. The function refuses one that is there
/// with other content, and one that doesn't parse. A skill that contains a git
/// repository or a source of the config, and a document beside the agents, stay
/// too, and so does a subfolder with agents, because an install reads only the
/// agents directly in the source. Everything stays when [`Sources::target`] gives
/// no source, and when the source is Claude Code's folder. `there` is what the
/// config's source has, or `None` when the config gives no source.
fn folders(
    p: &Places,
    root: &Path,
    item: Item,
    there: Option<SourceItems>,
    options: &str,
    plan: &mut Plan,
) -> Result<()> {
    let (dirs, kind) = (item == Item::Skills, item.as_str());
    let from_dir = p.claude_dir.join(kind);
    let Ok(entries) = fs::read_dir(&from_dir) else {
        return Ok(());
    };
    let mut entries: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    let shown_dir = format!("{}/{kind}", p.claude_name);
    let source = there.as_ref().map(|there| there.source);
    let is_source =
        source.is_some_and(|s| kit_fs::shown(root, s) == kit_fs::shown(root, &from_dir));
    if let (false, Err(why)) = (is_source, p.sources.target(item)) {
        if has_own(&entries, &from_dir, there.as_ref(), dirs)? {
            plan.left.push(format!("{shown_dir} ({why})"));
        }
        return Ok(());
    }
    let Some(there) = there else {
        return Ok(());
    };
    let source = there.source;
    let to_dir = kit_fs::shown(root, source);
    if is_source && entries.iter().any(|from| is_item(from, dirs)) {
        plan.left
            .push(format!("{shown_dir} (already the config's source)"));
    }
    let (mut staying, mut sources) = (Vec::new(), Vec::new());
    for from in entries {
        let file_name = from.file_name().unwrap_or_default();
        let name = file_name.to_string_lossy().into_owned();
        let shown = format!("{shown_dir}/{name}");
        if !dirs && !is_item(&from, dirs) && has_agents(&from, &from_dir, Some(source)) {
            plan.left.push(format!(
                "{shown} (subagents in a subfolder; to give them to every agent, move their files directly into {to_dir} yourself)"
            ));
        }
        if is_source || !is_item(&from, dirs) {
            continue;
        }
        // This comes before the comparison below, so that two different READMEs
        // don't stop the migration.
        if !dirs && is_document(&from)? {
            plan.left
                .push(format!("{shown} (no frontmatter, so not an agent)"));
            staying.push((from, "has no frontmatter"));
            continue;
        }
        if let Some(inside) = p.sources.inside(&from) {
            plan.left.push(format!(
                "{shown} (contains {}, a source in the config)",
                kit_fs::shown(root, inside)
            ));
            staying.push((from, "contains a source in the config"));
            continue;
        }
        let to = source.join(file_name);
        // A skill with a `.git` stays, because git also records the place of a
        // submodule in other files, and a copy without the `.git` would get no
        // more updates. The search comes before `tree` reads the skill, because
        // a file of the repository that isn't text would stop every move. If the
        // source has a folder of the same name, the comparison below decides.
        let repositories = if dirs && !to.exists() {
            repositories(&from)?
        } else {
            vec![]
        };
        if !repositories.is_empty() {
            // An install can refuse to copy a project's skill through a link.
            let stays = p.in_project && repositories.iter().any(|r| is_linked(root, r));
            let how = if stays {
                String::new()
            } else {
                format!(
                    "; to give the skill to every agent, move it to {} yourself, with `git mv` if it is a submodule",
                    kit_fs::shown(root, &to)
                )
            };
            plan.left
                .push(format!("{shown} (contains a git repository{how})"));
            staying.push((from, "contains a git repository"));
            continue;
        }
        match there.find(&from)? {
            Some(Found::Same) => {
                plan.left.push(format!("{shown} (already in {to_dir})"));
                continue;
            }
            Some(Found::Different(other)) => {
                return Err(Error::Usage(format!(
                    "cannot migrate: {} and {} differ; merge them by hand, then run `agent-harness-adapter install{options} --migrate`",
                    from.display(),
                    other.display()
                )));
            }
            None => {}
        }
        sources.push(from.clone());
        let what = if dirs { "skill" } else { "agent" };
        let what = format!("{what} {}", name.trim_end_matches(".md"));
        copy(&from, &to, dirs, plan)?;
        plan.add_move(Move { what, from, to }, source);
    }
    // A harness whose folder leads to the source gets no copies.
    if !staying.is_empty() && !kit_fs::same_dir(&from_dir, source) {
        sources.extend(there.items.into_iter().map(|(_, path)| path));
        check_names(&staying, &sources, dirs, options)?;
    }
    Ok(())
}

/// Plans the new files, the permissions, and the deletions for the move of the
/// skill (`is_skill`) or the agent at `from` to `to`.
fn copy(from: &Path, to: &Path, is_skill: bool, plan: &mut Plan) -> Result<()> {
    let copy = copy_place(from, is_skill)?;
    for (rel, content) in tree(from, true)? {
        plan.keep_permissions(&join(from, &rel), join(&copy, &rel));
        if let Some(kept) = permissions(&join(from, &rel)) {
            plan.permissions.insert(join(to, &rel), kept);
        }
        // The copy of an empty text shows nothing of the file.
        if content != Content::Text(String::new()) {
            plan.copied.push(join(from, &rel));
        }
        match content {
            Content::Text(text) => plan.writes.push((join(to, &rel), Some(text))),
            Content::Bytes(bytes) => plan.bytes.push((join(to, &rel), bytes)),
        }
    }
    originals(from, &mut plan.moved)?;
    if is_skill {
        plan.dirs.push(from.to_path_buf());
    }
    Ok(())
}

/// Whether one of `entries`, which are in `from_dir`, is a skill (`dirs`), or is
/// or contains an agent. One that is `there` too, in the config's source, with the
/// same content, doesn't count, because an install removes its earlier copies of a
/// declined item.
fn has_own(
    entries: &[PathBuf],
    from_dir: &Path,
    there: Option<&SourceItems>,
    dirs: bool,
) -> Result<bool> {
    // One that can't be read doesn't count as a copy.
    let is_copy = |from: &Path| {
        let found = there.map(|there| there.find(from));
        matches!(found, Some(Ok(Some(Found::Same))))
    };
    for from in entries {
        let is_own = if is_item(from, dirs) {
            (dirs || !is_document(from)?) && !is_copy(from)
        } else {
            !dirs && has_agents(from, from_dir, None)
        };
        if is_own {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The skills (`dirs`) or the agents in the config's source, each as the file
/// name of its copy and its path. Leaves out one that doesn't parse, because the
/// install itself refuses it, and an agent's file that the install ignores,
/// because a user's edit there would change nothing.
struct SourceItems<'a> {
    source: &'a Path,
    dirs: bool,
    items: Vec<(OsString, PathBuf)>,
}

/// What the config's source has for a skill or an agent of Claude Code.
enum Found {
    /// One with the same content.
    Same,
    /// Only others, of which this is the path of the first.
    Different(PathBuf),
}

impl<'a> SourceItems<'a> {
    /// The items in `source`, from which `integration` read its own.
    fn new(source: &'a Path, item: Item, integration: &Integration) -> Self {
        let dirs = item == Item::Skills;
        let is_read = |path: &Path| {
            if dirs {
                return true;
            }
            let text = read(path).ok().flatten().unwrap_or_default();
            let mut agents = integration.agents().iter();
            agents.any(|a| a.source_markdown() == Some(without_mark(&text)))
        };
        let entries = fs::read_dir(source).into_iter().flatten();
        let paths = entries.filter_map(|e| e.ok().map(|e| e.path()));
        let items = paths.filter(|path| is_item(path, dirs) && is_read(path));
        let mut items: Vec<_> = items
            .filter_map(|path| Some((copy_name(&path, dirs).ok()?, path)))
            .collect();
        items.sort();
        SourceItems {
            source,
            dirs,
            items,
        }
    }

    /// Looks for the skill or the agent at `from` by the name in its frontmatter,
    /// because an install names the copy after that, and not after the source's
    /// file. What has the file name of `from` counts too, because a move would
    /// overwrite it.
    fn find(&self, from: &Path) -> Result<Option<Found>> {
        let name = copy_name(from, self.dirs).ok();
        let items = self.items.iter();
        let named = items.filter(|(n, _)| Some(n) == name.as_ref());
        let mut others: Vec<PathBuf> = named.map(|(_, path)| path.clone()).collect();
        let to = self.source.join(from.file_name().unwrap_or_default());
        if to.exists() && !others.contains(&to) {
            others.push(to);
        }
        for other in &others {
            if is_same(other, from)? {
                return Ok(Some(Found::Same));
            }
        }
        Ok(others.into_iter().next().map(Found::Different))
    }
}

/// Whether the skill or the agent at `from` has the files that an install copies
/// from `source`, each with a text that the library takes as current. `from` can
/// have no other file, because that file would be the user's own.
fn is_same(source: &Path, from: &Path) -> Result<bool> {
    let (wanted, found) = (tree(source, false)?, tree(from, false)?);
    let is_current = |((rel, want), (at, have)): (&(PathBuf, Content), &(PathBuf, Content))| {
        let path = join(from, at);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // A link without a target isn't a copy of an empty file.
        rel == at
            && path.exists()
            && match (want, have) {
                (Content::Text(want), Content::Text(have)) => same_text(&name, want, have),
                _ => want == have,
            }
    };
    Ok(wanted.len() == found.len() && wanted.iter().zip(&found).all(is_current))
}

/// Whether the file at `path`, beside the agents, is a document and not an agent.
fn is_document(path: &Path) -> Result<bool> {
    Ok(read(path)?.is_none_or(|text| Agent::is_document(&text)))
}

/// Whether `path` is a skill directory (`dirs`) or a Markdown file, and isn't
/// hidden.
fn is_item(path: &Path, dirs: bool) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    !name.starts_with('.')
        && if dirs {
            path.join("SKILL.md").is_file()
        } else {
            path.is_file() && path.extension().is_some_and(|e| e == "md")
        }
}

/// Refuses the migration if the install would copy a skill (`dirs`) or an agent
/// in `sources` to the place of a folder or a file in `staying`
/// ([`copy_name`]), whose second value says why it stays.
fn check_names(
    staying: &[(PathBuf, &str)],
    sources: &[PathBuf],
    dirs: bool,
    options: &str,
) -> Result<()> {
    let what = if dirs { "skill" } else { "agent" };
    for source in sources {
        // The install itself refuses a skill or an agent that can't be read, and
        // ignores a document.
        let Ok(copy) = copy_name(source, dirs) else {
            continue;
        };
        let mut staying = staying.iter();
        if let Some((stays, reason)) = staying.find(|(s, _)| s.file_name() == Some(&copy)) {
            return Err(Error::Usage(format!(
                "cannot migrate: the {what} in {} has the name of {}, which {reason} and stays; give one of them another name, then run `agent-harness-adapter install{options} --migrate`",
                source.display(),
                stays.display()
            )));
        }
    }
    Ok(())
}

/// The place to which an install copies the skill (`is_skill`) or the agent at
/// `from` after the move: the path beside `from` with its [`copy_name`].
fn copy_place(from: &Path, is_skill: bool) -> Result<PathBuf> {
    Ok(from.with_file_name(copy_name(from, is_skill)?))
}

/// The file name of the copy that an install makes of the skill (`is_skill`) or
/// the agent at `from`, which the name in the frontmatter gives. Refuses a
/// `SKILL.md` or an agent that doesn't parse, because the install refuses it too.
fn copy_name(from: &Path, is_skill: bool) -> Result<OsString> {
    let text = |path: &Path| Ok::<_, Error>(read(path)?.unwrap_or_default());
    // `Skill::from_dir` would also read the other files, and fail at a link
    // without a target, which the migration replaces with an empty file.
    let name = if is_skill {
        let path = from.join("SKILL.md");
        let skill = Skill::from_markdown(&text(&path)?, &path)?;
        skill.name().to_string()
    } else {
        format!("{}.md", Agent::from_markdown(&text(from)?, from)?.name())
    };
    Ok(name.into())
}

fn join(base: &Path, rel: &Path) -> PathBuf {
    if rel.as_os_str().is_empty() {
        base.to_path_buf()
    } else {
        base.join(rel)
    }
}

/// The files under the directory `path`, in order, as pairs of a relative path
/// and the content, including, if `hidden` is true, the hidden files. A file
/// behind a link gives its content and not the link, because a relative link
/// would lead to another place from the new directory. For a file `path`, the
/// only pair is that file, at `""`. Refuses a file that isn't text, and a file
/// or a directory whose name isn't valid UTF-8, unless it is hidden or in a
/// hidden directory below `path`, because an install refuses it too. A file
/// `path` is an agent's file, whose name [`copy_name`] checks.
fn tree(path: &Path, hidden: bool) -> Result<Vec<(PathBuf, Content)>> {
    let text = |path: &Path| Ok::<_, Error>(read(path)?.map(Content::Text));
    let empty = || Content::Text(String::new());
    if path.is_file() {
        return Ok(vec![(PathBuf::new(), text(path)?.unwrap_or_else(empty))]);
    }
    let mut out = Vec::new();
    let mut stack = vec![(path.to_path_buf(), PathBuf::new())];
    while let Some((dir, rel)) = stack.pop() {
        for e in fs::read_dir(&dir).map_err(|e| kit_fs_error(&dir, e))? {
            let e = e.map_err(|e| kit_fs_error(&dir, e))?;
            if !hidden && e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let at = rel.join(e.file_name());
            let is_hidden = at.iter().any(|n| n.to_string_lossy().starts_with('.'));
            if !is_hidden {
                kit_fs::utf8_name(&e.path())?;
            }
            if e.path().is_dir() {
                stack.push((e.path(), at));
            } else {
                let content = if is_hidden {
                    read_content(&e.path())?
                } else {
                    text(&e.path())?
                };
                out.push((at, content.unwrap_or_else(empty)));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The path of each `.git` in the directory `dir`, also behind a link. The
/// search visits each directory once, because links between directories can
/// give one directory very many paths. It visits what is behind a link last,
/// so the path of a `.git` leads through a link only if every path does.
fn repositories(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut next = VecDeque::from([dir.to_path_buf()]);
    while let Some(dir) = next.pop_front() {
        if !seen.insert(fs::canonicalize(&dir).map_err(|e| kit_fs_error(&dir, e))?) {
            continue;
        }
        for e in fs::read_dir(&dir).map_err(|e| kit_fs_error(&dir, e))? {
            let path = e.map_err(|e| kit_fs_error(&dir, e))?.path();
            if path.ends_with(".git") {
                found.push(path);
            } else if path.is_symlink() && path.is_dir() {
                next.push_back(path);
            } else if path.is_dir() {
                next.push_front(path);
            }
        }
    }
    Ok(found)
}

/// Whether `path`, which is under `root`, is a link or leads through one below
/// `root`.
fn is_linked(root: &Path, path: &Path) -> bool {
    let mut below = path.ancestors().take_while(|p| *p != root);
    below.any(Path::is_symlink)
}

/// Adds to `out` what the move of `path` deletes: `path` itself when it is a
/// file or a link, or else each file and each link in the directory. The
/// function follows no link, because what is behind it stays.
fn originals(path: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let meta = fs::symlink_metadata(path).map_err(|e| kit_fs_error(path, e))?;
    if !meta.is_dir() {
        out.push(path.to_path_buf());
        return Ok(());
    }
    for e in fs::read_dir(path).map_err(|e| kit_fs_error(path, e))? {
        originals(&e.map_err(|e| kit_fs_error(path, e))?.path(), out)?;
    }
    Ok(())
}

fn kit_fs_error(path: &Path, e: std::io::Error) -> Error {
    CoreError::io(path, e).into()
}

#[cfg(test)]
mod tests;
