//! What the project's config says about the project's own setup. The install of
//! any tool can read this, and uses it only for its notes.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{NEW_NAME, VERSION, find_config, list, shown_config};
use crate::{fs::read_text, harness::Scope, parse};

/// The project's own setup, as its config describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnSetup {
    /// The setup's name, which is in the markers of its blocks.
    pub name: String,
    /// The path of the source of the project's instructions, when the config
    /// gives one.
    pub source: Option<PathBuf>,
    /// The harnesses that the project uses, or `None` when the config has no
    /// list, or has `all`.
    pub list: Option<Vec<String>>,
}

/// The setup that the library assumes when it can read no config: one with the
/// name in a new config, and with no source and no list.
impl Default for OwnSetup {
    fn default() -> Self {
        OwnSetup {
            name: NEW_NAME.to_string(),
            source: None,
            list: None,
        }
    }
}

impl OwnSetup {
    /// The setup of the project at `root`. The result is `None` when the
    /// project has no config, or one that the library can't read, such as one
    /// of another version. This isn't an error, because the install of another
    /// tool doesn't need the config. The function reads the config as plain
    /// data, and reads none of the files that the config refers to.
    // sokf-implements: HAR-14_AC-16
    pub fn read(root: &Path) -> Option<Self> {
        let scope = Scope::Project;
        let found = find_config(scope, Some(root), root, root).ok()??;
        let text = read_text(&found.path).ok()??;
        let config: Value = if found.is_json() {
            parse::json(&text).ok()?
        } else {
            parse::toml(&text).ok()?
        };
        if config["version"].as_u64() != Some(VERSION) {
            return None;
        }
        let of_scope = &config["scopes"][scope.as_str()]["instructions"];
        let instructions = if of_scope.is_null() {
            &config["instructions"]
        } else {
            of_scope
        };
        let source = instructions["from"].as_str();
        Some(OwnSetup {
            name: config["name"].as_str().unwrap_or(NEW_NAME).to_string(),
            source: source.map(|from| found.root.join(from)),
            list: list::listed(&config, &shown_config(&found, scope)).ok()?,
        })
    }

    /// Whether the list contains the harness `id`, or there is no list, so that
    /// the project can use any harness.
    pub fn uses(&self, id: &str) -> bool {
        let list = self.list.as_ref();
        list.is_none_or(|ids| ids.iter().any(|i| i == id))
    }
}
