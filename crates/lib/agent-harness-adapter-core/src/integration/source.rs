//! Items read from a source, a file or a directory kept by the user, such as
//! `AGENTS.md`, `.agents/skills`, or `.mcp.json`. The item keeps the source's
//! path. The library therefore writes nothing for a harness that loads the
//! source where it is, and writes a reference for a harness that can point at
//! the source.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

use super::{
    Agent, Copies, Given, Item, McpServer, Skill, TextFile, TextOf,
    one_name::{self, Named},
    skill,
};
use crate::{
    Error, Result,
    fs::{real, resolve_parents},
    harness::{Markers, Scope},
    jsonc,
};

/// The file or the directory from which an item is read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Source {
    /// The item.
    pub item: Item,
    /// The source's absolute path.
    pub path: PathBuf,
}

/// A file of an item in a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceFile {
    pub(crate) item: Item,
    /// The file's path, with every symbolic link resolved.
    pub(crate) path: PathBuf,
    /// The file's path in a directory that has the item in the source's
    /// format: `<name>/SKILL.md`, `<name>/<file>` for a skill's other files, or
    /// `<name>.md` for an agent.
    pub(crate) rel: String,
    /// The directory of the file's skill, with every symbolic link resolved.
    pub(crate) skill: Option<PathBuf>,
    /// Whether an install uses the item. `false` for an item whose name
    /// another item of the source has. Its files are still the user's.
    pub(crate) is_used: bool,
}

impl SourceFile {
    /// The source of `item`, itself a file.
    pub(crate) fn whole(item: Item, path: &Path) -> Self {
        SourceFile {
            item,
            path: real(path),
            rel: String::new(),
            skill: None,
            is_used: true,
        }
    }

    /// Whether `at`, whose symbolic links lead to `to`, is a place of this file
    /// in the source. Only the links below the nearest directory of `roots`
    /// that contains `at` count.
    ///
    /// A skill's directory can contain the whole project, such as when the
    /// repository is itself a skill. The library then also reads the files that
    /// it wrote in the project as files of the skill. So `at` is a place of a
    /// skill's file only when it leads there from outside the skill's
    /// directory, leads to the `SKILL.md`, or ends with `rel`. Only the part of
    /// `at` below the directory of `roots` can match `rel`, because the
    /// project's directory can have the skill's name.
    pub(crate) fn is_at(&self, roots: &[PathBuf], at: &Path, to: &Path) -> bool {
        if self.path != to {
            return false;
        }
        let Some(skill) = &self.skill else {
            return true;
        };
        let is_root = |p: &&Path| roots.iter().any(|r| r == p);
        let root = at.ancestors().find(is_root);
        let below = root.and_then(|r| at.strip_prefix(r).ok()).unwrap_or(at);
        let ancestors = at.ancestors().take_while(|p| !is_root(p));
        let first = ancestors.filter(|p| p.is_symlink()).last().unwrap_or(at);
        let is_from_outside = || !first.parent().is_some_and(|p| real(p).starts_with(skill));
        below.ends_with(&self.rel) || *to == skill.join("SKILL.md") || is_from_outside()
    }
}

/// The files from which the library reads an item, by their paths, so that a
/// run looks up a path without comparing it with that of every file.
#[derive(Debug, Clone, Default)]
pub(crate) struct SourceFiles(BTreeMap<PathBuf, Vec<SourceFile>>);

impl FromIterator<SourceFile> for SourceFiles {
    fn from_iter<I: IntoIterator<Item = SourceFile>>(files: I) -> Self {
        let mut out: BTreeMap<PathBuf, Vec<SourceFile>> = BTreeMap::new();
        for file in files {
            out.entry(file.path.clone()).or_default().push(file);
        }
        SourceFiles(out)
    }
}

impl SourceFiles {
    /// Whether one of the files is at `path`, a path with every symbolic link
    /// resolved.
    pub(crate) fn has(&self, path: &Path) -> bool {
        self.0.contains_key(path)
    }

    /// Whether `at`, whose symbolic links lead to `to`, is a place of one of the
    /// files in the source ([`SourceFile::is_at`]).
    pub(crate) fn is_at(&self, roots: &[PathBuf], at: &Path, to: &Path) -> bool {
        let there = self.0.get(to).into_iter().flatten();
        there.into_iter().any(|f| f.is_at(roots, at, to))
    }
}

impl Source {
    /// The source of `item` at `path`, made absolute against the working
    /// directory. The operating system finds nothing at `none/../a` when no
    /// `none` exists, so the source is then `a`, if that exists.
    pub fn new(item: Item, path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let place = Some(resolve_parents(&path)).filter(|p| !path.exists() && p.exists());
        Source {
            item,
            path: place.unwrap_or(path),
        }
    }

    /// Whether the source exists.
    pub fn exists(&self) -> bool {
        self.path.exists()
    }
}

/// The instructions in `text`, the text of a source, or `None` when it has
/// nothing but whitespace and blocks. The source is the user's file, which can
/// contain other tools' blocks. A harness that can't read the source in place
/// gets a copy of this text.
pub(super) fn instructions(text: &str) -> Option<String> {
    let text = Markers::without_blocks(text);
    (!text.trim().is_empty()).then_some(text)
}

/// The skills in `texts`, as [`skills`] will read them after the texts are
/// written to `dir`, a directory of skills. Each text has its path relative to
/// `dir`.
pub(super) fn written_skills(dir: &Path, texts: &[(&Path, &str)]) -> Result<Vec<Skill>> {
    let is_hidden = |rel: &Path| {
        let mut parts = rel.components();
        parts.any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
    };
    let mut out = Vec::new();
    for (rel, skill_md) in texts {
        let Some(name) = rel.parent().filter(|_| rel.ends_with("SKILL.md")) else {
            continue;
        };
        if name.components().count() != 1 || is_hidden(name) {
            continue;
        }
        let files = texts
            .iter()
            .filter(|(file, _)| file != rel && !is_hidden(file))
            .filter_map(|(file, text)| {
                Some((crate::fs::relative(name, file)?, (*text).to_string()))
            })
            .collect();
        let display = dir.join(rel).display().to_string();
        let skill = Skill::from_texts(&display, skill_md, files)?;
        let path = dir.join(name);
        out.push(Named::new(path, name.file_name(), Skill::name, skill));
    }
    Ok(one_name::in_order(out))
}

/// The items read from a directory, and the files from which they were read.
#[derive(Debug)]
pub(super) struct ReadItems<T> {
    pub(super) items: Vec<T>,
    pub(super) files: Vec<SourceFile>,
    /// The files that contain the items' texts.
    pub(super) texts: Vec<TextFile>,
    /// The documents beside the items, which give no item.
    pub(super) documents: Vec<SourceFile>,
    /// The warnings about the items that an install doesn't use.
    pub(super) warnings: Vec<String>,
}

/// The skills in `dir`: each directory in it that contains a `SKILL.md`,
/// except hidden ones, in name order. Of the skills with one name, the one
/// that [`one_name::used`] chooses comes last.
pub(super) fn skills(dir: &Path) -> Result<ReadItems<Skill>> {
    let mut read = Vec::new();
    for at in entries(dir)? {
        if at.join("SKILL.md").is_file() {
            let skill = Skill::from_dir(&at)?;
            read.push(Named::new(at.clone(), at.file_name(), Skill::name, skill));
        }
    }
    let used = one_name::used(&read);
    let (mut files, mut texts, mut warnings) = (Vec::new(), Vec::new(), Vec::new());
    for (i, named) in read.iter().enumerate() {
        let (at, skill, is_used) = (&named.path, &named.item, used[i] == i);
        let dir = real(at);
        let extra = skill.files().iter().map(|(rel, _)| rel.as_str());
        files.extend(
            std::iter::once("SKILL.md")
                .chain(extra)
                .map(|rel| SourceFile {
                    item: Item::Skills,
                    path: real(&at.join(rel)),
                    rel: format!("{}/{rel}", skill.name()),
                    skill: Some(dir.clone()),
                    is_used,
                }),
        );
        if is_used {
            texts.extend(TextFile::of_skill(at, skill, &Given::Source));
        } else {
            warnings.push(read[used[i]].warning("skills", named));
        }
    }
    Ok(ReadItems {
        items: one_name::used_last(read.into_iter().enumerate(), &used),
        files,
        texts,
        documents: Vec::new(),
        warnings,
    })
}

/// The key of the object in a hooks file from which the library reads the
/// hooks.
pub(crate) const HOOKS: &str = "hooks";

/// The key of the object in an MCP JSON file from which the library reads the
/// servers.
pub(crate) const SERVERS: &str = "mcpServers";

/// The MCP servers in the `mcpServers` object of the MCP JSON file `file`,
/// which can contain comments and trailing commas.
pub(super) fn mcp_servers(file: &Path) -> Result<Vec<McpServer>> {
    let display = file.display().to_string();
    let text = skill::read(file)?;
    let value = jsonc::parse(&text).map_err(|e| Error::file(&display, e.to_string()))?;
    let Some(servers) = value.get(SERVERS) else {
        return Ok(Vec::new());
    };
    let servers = servers
        .as_object()
        .ok_or_else(|| Error::file(&display, "`mcpServers` is not an object"))?;
    let mut out = Vec::new();
    for (name, spec) in servers {
        let bad = |what: &str| Error::file(&display, format!("mcpServers.{name}: {what}"));
        let pairs = |key: &str| -> Result<Vec<(String, String)>> {
            match spec.get(key) {
                None => Ok(Vec::new()),
                Some(Value::Object(m)) => m
                    .iter()
                    .map(|(k, v)| {
                        v.as_str()
                            .map(|v| (k.clone(), v.to_string()))
                            .ok_or_else(|| bad(&format!("`{key}.{k}` is not a string")))
                    })
                    .collect(),
                Some(_) => Err(bad(&format!("`{key}` is not an object"))),
            }
        };
        let server = match (spec.get("command"), spec.get("url")) {
            (Some(Value::String(command)), None) => {
                let args: Vec<String> = match spec.get("args") {
                    None => Vec::new(),
                    Some(Value::Array(a)) => a
                        .iter()
                        .map(|v| {
                            v.as_str()
                                .map(str::to_string)
                                .ok_or_else(|| bad("an argument is not a string"))
                        })
                        .collect::<Result<_>>()?,
                    Some(_) => return Err(bad("`args` is not an array")),
                };
                pairs("env")?
                    .into_iter()
                    .fold(McpServer::stdio(name, command, args), |s, (k, v)| {
                        s.env(k, v)
                    })
            }
            (None, Some(Value::String(url))) => pairs("headers")?
                .into_iter()
                .fold(McpServer::http(name, url), |s, (k, v)| s.header(k, v)),
            _ => return Err(bad("needs a `command` or a `url` string, not both")),
        };
        out.push(server);
    }
    Ok(out)
}

/// The agents in `dir`: each Markdown agent, in the order of the files' names.
/// Leaves out a document, such as a `README.md`. Also leaves out a file
/// `<name>.<suffix>.md` for the agent `<name>` when a file without such a suffix
/// gives the same agent, because an earlier version wrote the file with the
/// suffix there through a link. Of the other agents with one name, the one that
/// [`one_name::used`] chooses comes last.
pub(super) fn agents(dir: &Path) -> Result<ReadItems<Agent>> {
    let (mut read, mut documents) = (Vec::new(), Vec::new());
    for path in entries(dir)? {
        if path.is_file() && path.extension().is_some_and(|e| e == "md") {
            let text = skill::read(&path)?;
            if Agent::is_document(&text) {
                documents.push(SourceFile::whole(Item::Agents, &path));
                continue;
            }
            let agent = Agent::from_markdown(&text, &path)?;
            read.push(Named::new(
                path.clone(),
                path.file_stem(),
                Agent::name,
                agent,
            ));
        }
    }
    let used = one_name::used(&read);
    let mut copies = Vec::new();
    let (mut files, mut texts, mut warnings) = (Vec::new(), Vec::new(), Vec::new());
    for (i, named) in read.iter().enumerate() {
        let (path, agent) = (&named.path, &named.item);
        let (is_used, winner) = (used[i] == i, &read[used[i]]);
        let can_be_copy = named.has_suffix() && !winner.has_suffix();
        if can_be_copy {
            copies.push(i);
        } else {
            files.push(SourceFile {
                item: Item::Agents,
                path: real(path),
                rel: format!("{}.md", agent.name()),
                skill: None,
                is_used,
            });
        }
        let text = agent.source_markdown().unwrap_or_default();
        if is_used {
            let copies = Copies::Named(agent.name().to_string());
            let of = TextOf::Item(Item::Agents);
            let file = TextFile::new(path.clone(), of, copies, Given::Source);
            texts.push(file.with_text(text));
        } else if !can_be_copy || winner.item.source_markdown() != Some(text) {
            warnings.push(winner.warning("agents", named));
        }
    }
    let read = read.into_iter().enumerate();
    let read = read.filter(|(i, _)| !copies.contains(i));
    Ok(ReadItems {
        items: one_name::used_last(read, &used),
        files,
        texts,
        documents,
        warnings,
    })
}

/// The entries of `dir`, except hidden ones, in name order.
fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| Error::io(dir, e))?
        .map(|e| e.map(|e| e.path()).map_err(|e| Error::io(dir, e)))
        .collect::<Result<_>>()?;
    out.retain(|p| {
        !p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
    });
    out.sort();
    Ok(out)
}

/// The standard sources at `scope`: each item's path, relative to the scope's
/// root.
pub(crate) fn standard_sources(scope: Scope) -> [(Item, &'static str); 5] {
    let (instructions, mcp) = match scope {
        Scope::User => (".agents/AGENTS.md", ".agents/mcp.json"),
        _ => ("AGENTS.md", ".mcp.json"),
    };
    [
        (Item::Instructions, instructions),
        (Item::Skills, ".agents/skills"),
        (Item::Hooks, ".agents/hooks.json"),
        (Item::Mcp, mcp),
        (Item::Agents, ".agents/agents"),
    ]
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::*;
    use crate::integration::Transport;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aha-source-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn skills_are_the_directories_with_skill_md() {
        let d = tmp("skills");
        for (n, with) in [
            ("b-skill", true),
            ("a-skill", true),
            ("notes", false),
            (".hidden", true),
        ] {
            fs::create_dir_all(d.join(n)).unwrap();
            if with {
                fs::write(
                    d.join(n).join("SKILL.md"),
                    format!("---\nname: {n}\ndescription: d\n---\nbody\n"),
                )
                .unwrap();
            }
        }
        fs::write(d.join("README.md"), "x").unwrap();
        let read = skills(&d).unwrap();
        let names: Vec<String> = read.items.iter().map(|s| s.name().to_string()).collect();
        assert_eq!(names, ["a-skill", "b-skill"]);
        let rels: Vec<&str> = read.files.iter().map(|f| f.rel.as_str()).collect();
        assert_eq!(rels, ["a-skill/SKILL.md", "b-skill/SKILL.md"]);
    }

    #[test]
    fn mcp_json_reads_both_transports() {
        let d = tmp("mcp");
        let f = d.join(".mcp.json");
        fs::write(
            &f,
            json!({"mcpServers": {
                "local": {"command": "srv", "args": ["--x"], "env": {"K": "v"}},
                "remote": {"type": "http", "url": "https://x", "headers": {"A": "b"}}
            }})
            .to_string(),
        )
        .unwrap();
        let s = mcp_servers(&f).unwrap();
        assert_eq!(
            s[0].to_json(),
            json!({"command": "srv", "args": ["--x"], "env": {"K": "v"}})
        );
        assert!(matches!(s[1].transport(), Transport::Http { .. }));
        for (bad, says) in [
            ("nope", "expected"),
            (r#"{"mcpServers": []}"#, "not an object"),
            (r#"{"mcpServers": {"x": {}}}"#, "mcpServers.x: needs"),
            (
                r#"{"mcpServers": {"x": {"command": "c", "args": "a"}}}"#,
                "`args` is not an array",
            ),
            (
                r#"{"mcpServers": {"x": {"command": "c", "env": {"K": 1}}}}"#,
                "`env.K` is not a string",
            ),
        ] {
            fs::write(&f, bad).unwrap();
            let e = mcp_servers(&f).unwrap_err().to_string();
            assert!(e.contains(says), "{bad}: {e}");
        }
        fs::write(&f, "{}").unwrap();
        let servers = mcp_servers(&f).unwrap();
        assert!(servers.is_empty(), "{servers:?}");
    }

    #[test]
    fn mcp_json_can_have_comments() {
        let d = tmp("mcp-comments");
        let f = d.join(".mcp.json");
        fs::write(
            &f,
            "{\n  // Mine.\n  \"mcpServers\": {\n    \"local\": {\"command\": \"srv\"}, /* on */\n  },\n}\n",
        )
        .unwrap();
        let servers = mcp_servers(&f).unwrap();
        assert_eq!(
            servers,
            [McpServer::stdio("local", "srv", Vec::<String>::new())]
        );
    }

    #[test]
    fn agents_keep_their_file() {
        let d = tmp("agents");
        let text =
            "---\nname: reviewer\ndescription: Reviews.\ntools: Read, Grep\n---\n\nReview it.\n";
        fs::write(d.join("reviewer.md"), text).unwrap();
        fs::write(d.join("notes.txt"), "x").unwrap();
        let a = agents(&d).unwrap().items;
        assert_eq!(a.len(), 1);
        assert_eq!((a[0].name(), a[0].description()), ("reviewer", "Reviews."));
        assert_eq!(a[0].prompt(), "Review it.\n");
        assert_eq!(a[0].to_markdown(&[]), text);
        assert_eq!(
            a[0].to_markdown(&[("model", "inherit"), ("tools", "x")]),
            "---\nname: reviewer\ndescription: Reviews.\ntools: Read, Grep\nmodel: inherit\n---\n\nReview it.\n"
        );
    }
}
