//! An integration as it will be after a migration writes its sources, for a
//! check that comes before the migration.

use std::path::{Path, PathBuf};

use super::{Integration, Item, dispatched};
use crate::{
    Result,
    fs::place,
    hook::HooksFile,
    integration::{
        Agent,
        one_name::{self, Named},
        source,
    },
};

impl Integration {
    /// The integration as it will be after `writes`, each a path and the text
    /// to write there. The function updates each item read from a source,
    /// except the MCP servers, and reads and writes no file. Of the
    /// written skills or agents with one name, the one that an install will use
    /// comes last. A migration writes none whose name the source already has.
    ///
    /// # Errors
    ///
    /// When a text isn't what its source needs, such as a `SKILL.md` without
    /// frontmatter.
    pub(crate) fn after(&self, writes: &[(&Path, &str)]) -> Result<Self> {
        let mut out = self.clone();
        // A source and a write can lead to one file through different links.
        let resolved = |path: &Path| place(path).unwrap_or_else(|| path.to_path_buf());
        let writes: Vec<(Vec<PathBuf>, &str)> = writes
            .iter()
            .map(|(path, text)| (names(path), *text))
            .collect();
        for src in self.sources.iter().chain(&self.missing) {
            let at = resolved(&src.path);
            let texts: Vec<(&Path, &str)> = writes
                .iter()
                .filter_map(|(names, text)| {
                    let rel = names.iter().find_map(|n| n.strip_prefix(&at).ok())?;
                    Some((rel, *text))
                })
                .collect();
            let Some((_, text)) = texts.first() else {
                continue;
            };
            match src.item {
                Item::Instructions => out.instructions = source::instructions(text),
                Item::Hooks => {
                    let file = HooksFile::parse(text, &src.path.display().to_string())?;
                    out.dispatch = Some((src.path.clone(), dispatched(&file)));
                }
                Item::Skills => out
                    .skills
                    .extend(source::written_skills(&src.path, &texts)?),
                Item::Agents => {
                    let is_agent = |text: &(&Path, &str)| is_agent(text.0, text.1);
                    let mut agents = Vec::new();
                    for (rel, text) in texts.into_iter().filter(is_agent) {
                        let path = src.path.join(rel);
                        let agent = Agent::from_markdown(text, &path)?;
                        agents.push(Named::new(path, rel.file_stem(), Agent::name, agent));
                    }
                    out.agents.extend(one_name::in_order(agents));
                }
                _ => continue,
            }
            out.missing.retain(|s| s != src);
            if !out.sources.contains(src) {
                out.sources.push(src.clone());
            }
        }
        Ok(out)
    }
}

/// Each path by which a source can find the file that a write to `path` writes.
/// For each directory above the file, this is the directory with its links
/// resolved, and then the rest of `path` as it is, because the rest can lead
/// through a link too. The last path has every link resolved.
fn names(path: &Path) -> Vec<PathBuf> {
    let above = path.ancestors().skip(1).filter_map(|dir| {
        let rest = path.strip_prefix(dir).ok()?;
        Some(place(dir)?.join(rest))
    });
    above.chain(place(path)).collect()
}

/// Whether [`source::agents`] reads an agent from the file at `rel`, a path
/// relative to the source's directory, with the text `text`.
fn is_agent(rel: &Path, text: &str) -> bool {
    let name = rel.to_string_lossy();
    rel.components().count() == 1
        && !name.starts_with('.')
        && rel.extension().is_some_and(|e| e == "md")
        && !Agent::is_document(text)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::test_support::temp_dir;

    const HOOKS: &str =
        r#"{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "x"}]}]}}"#;

    fn read(dir: &Path) -> Integration {
        Integration::new()
            .instructions_from(dir.join("AGENTS.md"))
            .and_then(|i| i.skills_from(dir.join("skills")))
            .and_then(|i| i.hooks_from(dir.join("hooks.json")))
            .and_then(|i| i.agents_from(dir.join("agents")))
            .and_then(|i| i.mcp_servers_from(dir.join("mcp.json")))
            .unwrap()
    }

    // The result equals the integration read from the files after the writes,
    // for sources that exist before them and for sources that don't.
    #[test]
    fn it_equals_the_integration_read_after_the_writes() {
        let skill = |name: &str| format!("---\nname: {name}\ndescription: d\n---\nBody.\n");
        let agent = |name: &str| format!("---\nname: {name}\ndescription: d\n---\nDo.\n");
        for exists in [false, true] {
            let dir = temp_dir("after");
            if exists {
                fs::create_dir_all(dir.join("skills/a")).unwrap();
                fs::create_dir_all(dir.join("agents")).unwrap();
                fs::write(dir.join("AGENTS.md"), "# Rules\n").unwrap();
                fs::write(dir.join("skills/a/SKILL.md"), skill("a")).unwrap();
                fs::write(dir.join("agents/a.md"), agent("a")).unwrap();
                fs::write(dir.join("hooks.json"), r#"{"hooks": {}}"#).unwrap();
            }
            let before = read(&dir);
            let writes = [
                (
                    "AGENTS.md",
                    "# Rules\n\n<!-- t:harness -->\nx\n<!-- /t:harness -->\nMore.\n".to_string(),
                ),
                ("skills/b/SKILL.md", skill("b")),
                ("skills/b/deep/x.md", "x\n".to_string()),
                ("skills/b/.hidden", "x\n".to_string()),
                ("agents/b.md", agent("b")),
                ("agents/README.md", "# Agents\n".to_string()),
                ("hooks.json", HOOKS.to_string()),
                ("other.md", "x\n".to_string()),
            ]
            .map(|(rel, text)| (dir.join(rel), text));
            let texts: Vec<(&Path, &str)> = writes
                .iter()
                .map(|(p, t)| (p.as_path(), t.as_str()))
                .collect();
            let after = before.after(&texts).unwrap();
            assert!(!dir.join("skills/b").exists());
            for (path, text) in &writes {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            let read = read(&dir);
            assert_eq!(after.instructions, read.instructions);
            assert_eq!(after.skills, read.skills);
            assert_eq!(after.agents, read.agents);
            assert_eq!(
                format!("{:?}", after.dispatch),
                format!("{:?}", read.dispatch)
            );
            assert_eq!(after.missing, read.missing);
            for item in Item::ALL {
                assert_eq!(after.source(item), read.source(item), "{item}");
            }
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn the_used_item_of_each_written_name_is_the_one_that_a_read_gives() {
        let text = |text: &str| format!("---\nname: s\ndescription: d\n---\n{text}\n");
        for names in [["x", "s", "a"], ["s", "x", "a"], ["y", "x", "z"]] {
            let dir = temp_dir("after-one-name");
            let before = read(&dir);
            let writes: Vec<(PathBuf, String)> = names
                .iter()
                .flat_map(|n| {
                    let skill = dir.join("skills").join(n).join("SKILL.md");
                    let agent = dir.join("agents").join(format!("{n}.md"));
                    [(skill, text(n)), (agent, text(n))]
                })
                .collect();
            let texts = writes.iter().map(|(p, t)| (p.as_path(), t.as_str()));
            let after = before.after(&texts.collect::<Vec<_>>()).unwrap();
            for (path, text) in &writes {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            let read = read(&dir);
            assert_eq!(after.skills, read.skills);
            assert_eq!(after.agents, read.agents);
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    // A migration can write a new item through a link whose target doesn't
    // exist, and a source can be the directory that will contain that target.
    #[cfg(unix)]
    #[test]
    fn an_item_is_found_through_its_own_link() {
        use std::os::unix::fs::symlink;
        let dir = temp_dir("after-link");
        for d in ["skills", "agents", "docs"] {
            fs::create_dir(dir.join(d)).unwrap();
        }
        symlink("../docs/b", dir.join("skills/b")).unwrap();
        symlink("../docs/c.md", dir.join("agents/c.md")).unwrap();
        let front = |name: &str| format!("---\nname: {name}\ndescription: d\n---\nDo.\n");
        let (skill, agent) = (front("b"), front("c"));
        let writes = [
            (dir.join("skills/b/SKILL.md"), skill.as_str()),
            (dir.join("skills/b/x.md"), "x\n"),
            (dir.join("agents/c.md"), agent.as_str()),
        ];
        let writes: Vec<(&Path, &str)> = writes.iter().map(|(p, t)| (p.as_path(), *t)).collect();
        let behind = |i: Integration| {
            i.skills_from(dir.join("docs"))
                .and_then(|i| i.agents_from(dir.join("docs")))
                .unwrap()
        };
        let through = read(&dir).after(&writes).unwrap();
        let direct = behind(Integration::new()).after(&writes).unwrap();
        fs::create_dir(dir.join("docs/b")).unwrap();
        for (path, text) in &writes {
            fs::write(path, text).unwrap();
        }
        for (after, read) in [(through, read(&dir)), (direct, behind(Integration::new()))] {
            assert_eq!((after.skills.len(), after.agents.len()), (1, 1));
            assert_eq!(after.skills, read.skills);
            assert_eq!(after.agents, read.agents);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_text_that_its_source_cannot_read_is_an_error() {
        let dir = temp_dir("after-error");
        let i = read(&dir);
        for (rel, text) in [
            ("skills/b/SKILL.md", "no frontmatter\n"),
            ("agents/b.md", "---\nname: b\n"),
            ("hooks.json", "{"),
        ] {
            let mut path = dir.clone();
            path.extend(rel.split('/'));
            let e = i.after(&[(&path, text)]).unwrap_err().to_string();
            assert!(e.contains(&path.display().to_string()), "{e}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
