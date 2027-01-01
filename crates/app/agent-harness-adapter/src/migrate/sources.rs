//! The config's source of each item, into which a migration moves the item. An
//! item without a source stays where Claude Code loads it, because the install
//! after the migration would bring it to no agent, not even back to Claude Code.
//! An item declined for Claude Code stays too, because that install would leave
//! it out of Claude Code's files.

use std::path::{Path, PathBuf};

use agent_harness_adapter_core::{
    DeclinedStore, Harness, Integration, Item, Scope, claude::Claude, fs as kit_fs,
    manifest::standard_sources,
};

use crate::error::Result;

/// The sources of the config's integration, whether they exist or not.
pub(super) struct Sources {
    scope: Scope,
    paths: Vec<(Item, PathBuf)>,
    /// The names of the parts that the user declined for Claude Code.
    declined: Vec<String>,
    /// Where the user declined them, such as `.agents/config.toml`.
    declined_in: String,
}

impl Sources {
    pub(super) fn new(
        scope: Scope,
        integration: &Integration,
        store: &dyn DeclinedStore,
    ) -> Result<Self> {
        let items = standard_sources(scope).map(|(item, _)| item);
        let paths = items.into_iter().filter_map(|item| {
            let mut missing = integration.missing().iter();
            let source = integration
                .source(item)
                .or_else(|| missing.find(|s| s.item == item))?;
            Some((item, source.path.clone()))
        });
        Ok(Sources {
            scope,
            paths: paths.collect(),
            declined: store.declined(Claude.id())?,
            declined_in: store.location(),
        })
    }

    pub(super) fn get(&self, item: Item) -> Option<&Path> {
        let mut paths = self.paths.iter();
        paths.find(|(i, _)| *i == item).map(|(_, p)| p.as_path())
    }

    /// The source into which `item` moves, or why the item stays.
    pub(super) fn target(&self, item: Item) -> std::result::Result<&Path, String> {
        if self.declined.iter().any(|d| d == item.as_str()) {
            return Err(format!(
                "{} declines `{item}` for Claude Code, which would no longer load what moves",
                self.declined_in
            ));
        }
        self.get(item).ok_or_else(|| self.no_source(item))
    }

    /// The source that a deletion of everything at `path` would delete, or that
    /// the config finds only through the link at `path`. What is behind the link
    /// stays.
    pub(super) fn inside(&self, path: &Path) -> Option<&Path> {
        let at = kit_fs::own_place(path)?;
        let mut paths = self.paths.iter().map(|(_, p)| p.as_path());
        paths.find(|source| {
            kit_fs::place(source).is_some_and(|s| s.starts_with(&at))
                || kit_fs::leads_through(source, path)
        })
    }

    /// Why `item`, which has no source, stays, with the entry of the config that
    /// would give it one.
    fn no_source(&self, item: Item) -> String {
        let key = match item {
            Item::Mcp => "mcp_servers",
            item => item.as_str(),
        };
        let standard = standard_sources(self.scope);
        let path = standard.iter().find(|(i, _)| *i == item);
        let path = path.map_or("", |(_, path)| path);
        format!("the config gives no source, such as `{key} = {{ from = \"{path}\" }}`")
    }
}
