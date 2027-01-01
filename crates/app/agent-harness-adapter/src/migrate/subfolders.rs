//! The search for the agents that a migration leaves in the subfolders of Claude
//! Code's folder of agents. The search finds only what Claude Code loads, so that
//! no message calls a document an agent.

use std::{collections::HashSet, fs, path::Path};

use agent_harness_adapter_core::{fs as kit_fs, integration::Agent};

/// Whether `dir`, an entry of `agents`, is a directory with an agent in it or
/// below it. An agent behind a link doesn't count if it is directly in `agents`
/// or in `source`, the config's source, because the migration or the install
/// reads it there. The search passes over what it can't read, because the
/// migration changes nothing in `dir`.
pub(super) fn has_agents(dir: &Path, agents: &Path, source: Option<&Path>) -> bool {
    let Ok(agents) = fs::canonicalize(agents) else {
        return false;
    };
    let source = source.and_then(|s| fs::canonicalize(s).ok());
    let is_read = |dir: &Path| dir == agents || Some(dir) == source.as_deref();
    let mut seen = HashSet::new();
    let mut next = vec![dir.to_path_buf()];
    while let Some(path) = next.pop() {
        let Ok(place) = fs::canonicalize(&path) else {
            continue;
        };
        if place.is_dir() {
            // A link to a parent folder would lead the search through the whole
            // project or home directory.
            if !agents.starts_with(&place) && !is_read(&place) && seen.insert(place) {
                let entries = fs::read_dir(&path).into_iter().flatten().flatten();
                next.extend(entries.map(|e| e.path()));
            }
        } else if path != dir && !place.parent().is_some_and(is_read) && is_agent(&path) {
            return true;
        }
    }
    false
}

/// Whether Claude Code loads the file at `path` as an agent: a Markdown file,
/// also a hidden one, whose frontmatter has a `name` and a `description`.
fn is_agent(path: &Path) -> bool {
    if path.extension().is_none_or(|e| e != "md") {
        return false;
    }
    let Ok(Some(text)) = kit_fs::read_text(path) else {
        return false;
    };
    // Without a path, an agent whose frontmatter has no `name` gets an empty one,
    // and not the file's.
    Agent::from_markdown(&text, Path::new(""))
        .is_ok_and(|agent| !agent.name().is_empty() && !agent.description().is_empty())
}
