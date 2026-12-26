//! Migration from Claude Code (AHA-9): at the first install from the config, or
//! at any install with `--migrate`, Claude Code's setup moves into the standard
//! sources, so that every agent gets it. The install that follows points the
//! harnesses at the sources or copies the setup back.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, Permissions},
    io::ErrorKind,
    path::{Path, PathBuf},
};

use agent_harness_adapter_core::{
    Error as CoreError, Scope,
    claude::Claude,
    fs as kit_fs,
    harness::user_folder,
    hook::wire,
    integration::{Agent, Skill},
    jsonc,
};
use regex::Regex;
use serde_json::{Map, Value};

use crate::error::{Error, Result};

mod apply;
mod git;
mod permissions;

pub use apply::apply;
pub use git::check_git;
use permissions::{has_more_readers, permissions};

// sokf:begin plan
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
    /// which the install after the migration leaves out.
    pub bytes: Vec<(PathBuf, Vec<u8>)>,
    /// Each file or link that the migration deletes after it copies the content
    /// there to another place.
    pub moved: Vec<PathBuf>,
    /// Each file of a skill or an agent that the migration copies to another
    /// place, unless the file is empty, by its path before the move, which can
    /// lead through a link.
    pub copied: Vec<PathBuf>,
    /// The permissions of each file that the migration or the install after it
    /// creates from one of Claude Code's files, by the path of the new file. A
    /// link without a target, or to the null device, has none.
    pub permissions: HashMap<PathBuf, Permissions>,
    /// What the user should know before the move, for the list of moves.
    pub notes: Vec<String>,
    dirs: Vec<PathBuf>,
}
// sokf:end plan

impl Plan {
    /// Whether there is anything to move.
    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
    }

    /// The moves and what is left, as lines for the user, with each path
    /// shown as `kit_fs::shown` gives it, like the rest of the output. Each
    /// line is escaped, so that no file name hides a move.
    // sokf-implements: AHA-3_AC-12
    pub fn describe(&self, base: &Path) -> String {
        let rel = |p: &Path| kit_fs::shown(base, p);
        let title = if self.is_empty() {
            "nothing of Claude Code's setup to move into the standard sources:"
        } else {
            "Claude Code's setup to move into the standard sources:"
        };
        let mut lines = vec![title.to_string()];
        let moves = self.moves.iter();
        lines.extend(moves.map(|m| format!("  {}: {} -> {}", m.what, rel(&m.from), rel(&m.to))));
        lines.extend(self.left.iter().map(|l| format!("  not migrated: {l}")));
        lines.extend(self.notes.iter().map(|note| format!("  note: {note}")));
        let lines = lines.iter().map(|line| kit_fs::one_line(line));
        lines.flat_map(|line| [line, "\n".into()]).collect()
    }

    /// Plans that the new file `to` gets the permissions of `from`. On Windows,
    /// `to` gets the default ones, because a later install couldn't replace a
    /// read-only file.
    // sokf-implements: AHA-9_AC-24
    // sokf-implements: AHA-9_AC-27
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
    // sokf-implements: AHA-9_AC-25
    // sokf-implements: AHA-9_AC-26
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
    // sokf-implements: AHA-9_AC-14
    // sokf-implements: AHA-9_AC-32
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

/// Where Claude Code's setup and the standard sources are at `scope`.
struct Places {
    claude_md: PathBuf,
    settings: PathBuf,
    claude_dir: PathBuf,
    /// `claude_dir` as messages show it: `.claude`, or the folder to which
    /// `CLAUDE_CONFIG_DIR` moves it.
    claude_name: String,
    instructions: PathBuf,
    agents_dir: PathBuf,
    /// Whether the setup is a project's, and not the user's.
    in_project: bool,
}

/// Claude Code's folder at `scope`: `.claude` under `root`, or, at user
/// scope, the folder to which `CLAUDE_CONFIG_DIR` moves it.
// sokf-implements: AHA-9_AC-8
fn claude_dir(scope: Scope, root: &Path) -> Result<PathBuf> {
    let user = match scope {
        Scope::User => user_folder(&Claude, root)?,
        _ => None,
    };
    Ok(user.unwrap_or_else(|| root.join(".claude")))
}

fn places(scope: Scope, root: &Path) -> Result<Places> {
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
        instructions: root.join(if user {
            ".agents/AGENTS.md"
        } else {
            "AGENTS.md"
        }),
        agents_dir: root.join(".agents"),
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
// sokf-implements: AHA-9_AC-20
fn read_content(path: &Path) -> Result<Option<Content>> {
    match kit_fs::read_text(path) {
        Err(CoreError::Io { source, .. }) if source.kind() == ErrorKind::InvalidData => {
            let bytes = fs::read(path).map_err(|e| kit_fs_error(path, e))?;
            Ok(Some(Content::Bytes(bytes)))
        }
        text => Ok(text?.map(Content::Text)),
    }
}

/// The migration of Claude Code's setup at `scope` under `root` (the
/// project root, or the home directory), checked for conflicts. `options`
/// contains the options, each after a space, that make the command in a refusal
/// act on the same setup.
// sokf-implements: AHA-9_AC-2
// sokf-implements: AHA-9_AC-3
// sokf-implements: AHA-9_AC-4
pub fn plan(scope: Scope, root: &Path, options: &str) -> Result<Plan> {
    let p = places(scope, root)?;
    let mut plan = Plan::default();
    instructions(&p, root, &mut plan)?;
    folders(&p, root, "skill", "skills", true, options, &mut plan)?;
    folders(&p, root, "agent", "agents", false, options, &mut plan)?;
    hooks(&p, root, &mut plan)?;
    for (path, what) in [
        (
            p.claude_dir.join("commands"),
            format!("{}/commands (slash commands)", p.claude_name),
        ),
        (
            p.claude_dir.join("settings.local.json"),
            format!("{}/settings.local.json (personal)", p.claude_name),
        ),
        (
            root.join(".mcp.json"),
            ".mcp.json (already a standard source)".to_string(),
        ),
    ] {
        if path.exists() {
            plan.left.push(what);
        }
    }
    plan.check_places(options)?;
    Ok(plan)
}

/// `CLAUDE.md`'s own text (outside every tool's markers) into the
/// instructions source, under a heading when that has text already. The text
/// stays when both paths lead to one file.
// sokf-implements: AHA-9_AC-13
fn instructions(p: &Places, root: &Path, plan: &mut Plan) -> Result<()> {
    let Some(text) = read(&p.claude_md)? else {
        return Ok(());
    };
    if kit_fs::place(&p.claude_md) == kit_fs::place(&p.instructions) {
        plan.left.push(format!(
            "{} (the same file as {})",
            kit_fs::shown(root, &p.claude_md),
            kit_fs::shown(root, &p.instructions)
        ));
        return Ok(());
    }
    let (own, kept) = split_regions(&text);
    let own: String = own
        .lines()
        .filter(|l| {
            !l.trim().starts_with("@AGENTS.md") && !l.trim().starts_with("@~/.agents/AGENTS.md")
        })
        .flat_map(|l| [l, "\n"])
        .collect();
    let own = own.trim();
    if own.is_empty() {
        return Ok(());
    }
    let target = read(&p.instructions)?.unwrap_or_default();
    let is_added = !target.contains(own);
    plan.keep_source(root, &p.claude_md, &p.instructions, is_added);
    let merged = if target.trim().is_empty() {
        format!("{own}\n")
    } else if !is_added {
        target
    } else {
        format!("{}\n\n## From CLAUDE.md\n\n{own}\n", target.trim_end())
    };
    plan.moves.push(Move {
        what: "instructions".into(),
        from: p.claude_md.clone(),
        to: p.instructions.clone(),
    });
    plan.writes.push((p.instructions.clone(), Some(merged)));
    plan.writes.push((p.claude_md.clone(), Some(kept)));
    Ok(())
}

/// `text` split into its own lines and the tool regions (`<!-- x:harness
/// -->`, or `<!-- x:harness last -->`, … `<!-- /x:harness -->`), which stay
/// where they are.
fn split_regions(text: &str) -> (String, String) {
    let open = Regex::new(r"^<!-- ([^/ ][^ ]*):harness( last)? -->$").expect("a regex");
    let (mut own, mut kept) = (String::new(), String::new());
    let mut inside: Option<String> = None;
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        match &inside {
            Some(name) => {
                kept.push_str(line);
                if t == format!("<!-- /{name}:harness -->") {
                    inside = None;
                }
            }
            None => match open.captures(t) {
                Some(c) => {
                    inside = Some(c[1].to_string());
                    kept.push_str(line);
                }
                None => own.push_str(line),
            },
        }
    }
    (own, kept)
}

/// Plans the move of each skill directory (`dirs`), or of each agent
/// `<name>.md`, from `.claude/<kind>` to `.agents/<kind>`. One that is already
/// there with the same content is most likely a tool's, and stays where it is.
/// The function refuses one that is there with other content, and one that
/// doesn't parse. A skill that contains a git repository, and a document beside
/// the agents, stay too.
// sokf-implements: AHA-9_AC-17
fn folders(
    p: &Places,
    root: &Path,
    what: &str,
    kind: &str,
    dirs: bool,
    options: &str,
    plan: &mut Plan,
) -> Result<()> {
    let from_dir = p.claude_dir.join(kind);
    let Ok(entries) = fs::read_dir(&from_dir) else {
        return Ok(());
    };
    let mut entries: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    let (mut staying, mut sources) = (Vec::new(), Vec::new());
    for from in entries {
        let file_name = from.file_name().unwrap_or_default();
        let name = file_name.to_string_lossy().into_owned();
        if !is_item(&from, dirs) {
            continue;
        }
        if !dirs && read(&from)?.is_none_or(|text| Agent::is_document(&text)) {
            plan.left.push(format!(
                "{}/{kind}/{name} (no frontmatter, so not an agent)",
                p.claude_name
            ));
            staying.push(from);
            continue;
        }
        let to = p.agents_dir.join(kind).join(file_name);
        if to.exists() {
            // An install leaves the hidden files out of its copy.
            if tree(&to, false)? == tree(&from, false)? {
                plan.left.push(format!(
                    "{}/{kind}/{name} (already in .agents/{kind})",
                    p.claude_name
                ));
                continue;
            }
            return Err(Error::Usage(format!(
                "cannot migrate: {} and {} differ; merge them by hand, then run `agent-harness-adapter install{options} --migrate`",
                from.display(),
                to.display()
            )));
        }
        let repositories = if dirs { repositories(&from)? } else { vec![] };
        if !repositories.is_empty() {
            // An install can refuse to copy a project's skill through a link.
            let stays = p.in_project && repositories.iter().any(|r| is_linked(root, r));
            let how = if stays {
                String::new()
            } else {
                format!(
                    "; to give the skill to every agent, move it to .agents/{kind}/{name} yourself, with `git mv` if it is a submodule"
                )
            };
            plan.left.push(format!(
                "{}/{kind}/{name} (contains a git repository{how})",
                p.claude_name
            ));
            staying.push(from);
            continue;
        }
        let copy = copy_place(&from, dirs)?;
        for (rel, content) in tree(&from, true)? {
            plan.keep_permissions(&join(&from, &rel), join(&copy, &rel));
            if let Some(kept) = permissions(&join(&from, &rel)) {
                plan.permissions.insert(join(&to, &rel), kept);
            }
            // The copy of an empty text shows nothing of the file.
            if content != Content::Text(String::new()) {
                plan.copied.push(join(&from, &rel));
            }
            match content {
                Content::Text(text) => plan.writes.push((join(&to, &rel), Some(text))),
                Content::Bytes(bytes) => plan.bytes.push((join(&to, &rel), bytes)),
            }
        }
        originals(&from, &mut plan.moved)?;
        if dirs {
            plan.dirs.push(from.clone());
        }
        sources.push(from.clone());
        plan.moves.push(Move {
            what: format!("{what} {}", name.trim_end_matches(".md")),
            from,
            to,
        });
    }
    let source = p.agents_dir.join(kind);
    // A harness whose folder leads to the source gets no copies.
    if !staying.is_empty() && !kit_fs::same_dir(&from_dir, &source) {
        let there = fs::read_dir(source).into_iter().flatten();
        let there = there.filter_map(|e| e.ok().map(|e| e.path()));
        sources.extend(there.filter(|path| is_item(path, dirs)));
        check_names(&staying, &sources, dirs, options)?;
    }
    Ok(())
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
/// ([`copy_place`]).
// sokf-implements: AHA-9_AC-18
// sokf-implements: AHA-9_AC-31
fn check_names(staying: &[PathBuf], sources: &[PathBuf], dirs: bool, options: &str) -> Result<()> {
    let (what, reason) = if dirs {
        ("skill", "contains a git repository")
    } else {
        ("agent", "has no frontmatter")
    };
    for source in sources {
        // The install itself refuses a skill or an agent that can't be read, and
        // ignores a document.
        let Ok(copy) = copy_place(source, dirs) else {
            continue;
        };
        if let Some(stays) = staying.iter().find(|s| s.file_name() == copy.file_name()) {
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
/// `from` after the move: the path beside `from` that its name gives. Refuses a
/// `SKILL.md` or an agent that doesn't parse, because the install refuses it too.
// sokf-implements: AHA-9_AC-28
// sokf-implements: AHA-9_AC-30
fn copy_place(from: &Path, is_skill: bool) -> Result<PathBuf> {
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
    Ok(from.with_file_name(name))
}

fn join(base: &Path, rel: &Path) -> PathBuf {
    if rel.as_os_str().is_empty() {
        base.to_path_buf()
    } else {
        base.join(rel)
    }
}

/// The files under the directory `path`, in order, as pairs of a relative path
/// and the content, including the files behind each link and, if `hidden` is
/// true, the hidden ones. For a file `path`, the only pair is that file, at
/// `""`. Refuses a file that isn't text, and a file or a directory whose name
/// isn't valid UTF-8, unless it is hidden or in a hidden directory below `path`,
/// because an install refuses it too. A file `path` is an agent's file, whose
/// name [`copy_place`] checks.
// sokf-implements: AHA-9_AC-21
// sokf-implements: AHA-9_AC-28
// sokf-implements: AHA-9_AC-29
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
// sokf-implements: AHA-9_AC-11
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

/// The groups of `hooks` in `.claude/settings.json` under the hook events,
/// made only of command entries, into the hooks file. The other groups stay.
/// In a file with a comment, every group stays, because the migration writes
/// the file whole, which would lose the comment.
// sokf-implements: AHA-9_AC-9
fn hooks(p: &Places, root: &Path, plan: &mut Plan) -> Result<()> {
    let Some(text) = read(&p.settings)? else {
        return Ok(());
    };
    let display = p.settings.display().to_string();
    let mut settings = jsonc::parse(&text).map_err(|e| CoreError::file(&display, e.to_string()))?;
    if settings.get("permissions").is_some() {
        plan.left
            .push(format!("{}/settings.json permissions", p.claude_name));
    }
    let Some(Value::Object(events)) = settings.get_mut("hooks") else {
        return Ok(());
    };
    let comments = jsonc::has_comments(&text);
    let file = p.agents_dir.join("hooks.json");
    let existing = if comments { None } else { read(&file)? };
    let mut target: Value = match existing {
        Some(t) => serde_json::from_str(&t)
            .map_err(|e| CoreError::file(file.display().to_string(), e.to_string()))?,
        None => serde_json::json!({ "hooks": {} }),
    };
    let (mut moved, mut is_added) = (0, false);
    for (event, groups) in events.iter_mut() {
        let Value::Array(list) = groups else { continue };
        if wire::event_from_name(event).is_none() {
            plan.left.push(format!(
                "{}/settings.json {event} hooks (not run outside Claude Code)",
                p.claude_name
            ));
            continue;
        }
        let (go, stay): (Vec<Value>, Vec<Value>) = list.drain(..).partition(movable);
        for g in &stay {
            let why = if runs_adapter(g) {
                "installed by agent-harness-adapter or a tool"
            } else {
                "of a type other than `command`"
            };
            let line = format!("{}/settings.json {event} hooks {why}", p.claude_name);
            if !plan.left.contains(&line) {
                plan.left.push(line);
            }
        }
        if comments {
            if !go.is_empty() {
                plan.left.push(format!(
                    "{}/settings.json {event} hooks (the move would lose the file's comments)",
                    p.claude_name
                ));
            }
            continue;
        }
        *list = stay;
        let dest = target["hooks"]
            .as_object_mut()
            .ok_or_else(|| CoreError::file(file.display().to_string(), "`hooks` is not an object"))?
            .entry(event.clone())
            .or_insert_with(|| Value::Array(Vec::new()));
        let Value::Array(dest) = dest else {
            return Err(CoreError::file(
                file.display().to_string(),
                format!("`hooks.{event}` is not an array"),
            )
            .into());
        };
        for g in go {
            moved += 1;
            if !dest.contains(&g) {
                dest.push(g);
                is_added = true;
            }
        }
    }
    events.retain(|_, v| !matches!(v, Value::Array(a) if a.is_empty()));
    if moved == 0 {
        return Ok(());
    }
    if events.is_empty() {
        settings.as_object_mut().map(|o| o.remove("hooks"));
    }
    plan.moves.push(Move {
        what: format!("{moved} hook group{}", if moved == 1 { "" } else { "s" }),
        from: p.settings.clone(),
        to: file.clone(),
    });
    plan.keep_source(root, &p.settings, &file, is_added);
    plan.keep_permissions(&p.settings, p.settings.clone());
    plan.writes.push((file, Some(pretty(&target))));
    let empty = settings.as_object().is_none_or(Map::is_empty);
    plan.writes
        .push((p.settings.clone(), (!empty).then(|| pretty(&settings))));
    Ok(())
}

/// A group that is only command entries, none run by agent-harness-adapter.
fn movable(group: &Value) -> bool {
    !runs_adapter(group)
        && group["hooks"].as_array().is_some_and(|h| {
            h.iter()
                .all(|e| e.get("type").and_then(Value::as_str).unwrap_or("command") == "command")
        })
}

/// Whether an entry of `group` runs `agent-harness-adapter hook`: its own
/// dispatch entries (in the hooks file they would run themselves) and tools'
/// bridged hooks stay where they are.
fn runs_adapter(group: &Value) -> bool {
    group["hooks"].as_array().is_some_and(|h| {
        h.iter().any(|e| {
            e.get("command").and_then(Value::as_str).is_some_and(|c| {
                c.contains("agent-harness-adapter hook")
                    || c.contains(" hook --hooks ")
                    || c.contains(" hook --tool ")
            })
        })
    })
}

fn pretty(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).expect("JSON serialises");
    s.push('\n');
    s
}

#[cfg(test)]
mod tests;
