//! The choice of one item of each name. An install names the copy of a skill,
//! an agent, a command, or an MCP server after the item, so two items with one
//! name have one place. Without a choice, an install would mix their files, and
//! a status would never find both current.

use std::{collections::HashMap, ffi::OsStr, path::PathBuf};

use super::{Agent, Command, Integration, Item, McpServer, Skill};
use crate::harness::Context;

/// An item read from a source.
pub(super) struct Named<T> {
    pub(super) path: PathBuf,
    /// The name of the item's folder, or of its file without the extension
    /// `.md`.
    own: String,
    /// The item's name, after which an install names the copy.
    name: String,
    pub(super) item: T,
}

impl<T> Named<T> {
    /// The item `item`, whose name `name` gives, in the folder or file at
    /// `path`, whose name without any extension `.md` is `own`.
    pub(super) fn new(path: PathBuf, own: Option<&OsStr>, name: fn(&T) -> &str, item: T) -> Self {
        Named {
            own: own.unwrap_or_default().to_string_lossy().into_owned(),
            name: name(&item).to_string(),
            path,
            item,
        }
    }

    /// Whether the file has the form `<name>.<suffix>.md`.
    pub(super) fn has_suffix(&self) -> bool {
        let rest = self.own.strip_prefix(&self.name);
        rest.is_some_and(|r| r.starts_with('.'))
    }

    /// The warning that an install uses this item and not `other`, which has
    /// the same name. `kind` is their kind, in the plural.
    pub(super) fn warning(&self, kind: &str, other: &Self) -> String {
        format!(
            "{} and {} are two {kind} with the name `{}`, and an install copies only the first: give one of them another `name`, or delete it",
            self.path.display(),
            other.path.display(),
            self.name
        )
    }
}

/// For each of `items`, which are in the order of their paths, the index of the
/// item that an install uses for its name: the item whose folder or file has
/// that name, or else the first. An agent's file `<name>.<suffix>.md` comes
/// after every other, because an earlier version could write a copy there.
pub(super) fn used<T>(items: &[Named<T>]) -> Vec<usize> {
    let rank = |i: usize| (items[i].own != items[i].name, items[i].has_suffix(), i);
    let mut best: HashMap<&str, usize> = HashMap::new();
    for (i, item) in items.iter().enumerate() {
        let at = best.entry(&item.name).or_insert(i);
        if rank(i) < rank(*at) {
            *at = i;
        }
    }
    let used = items.iter().map(|item| best[item.name.as_str()]);
    used.collect()
}

/// The items of `read`, each with its index in `used`, which [`used`] gives. The
/// one that an install uses for each name comes after every other of that name,
/// because [`Integration::keep_one_of_each_name`] leaves the last.
pub(super) fn used_last<T>(
    read: impl IntoIterator<Item = (usize, Named<T>)>,
    used: &[usize],
) -> Vec<T> {
    let items = read.into_iter();
    let (last, first): (Vec<_>, Vec<_>) = items.partition(|(i, _)| used[*i] == *i);
    let items = first.into_iter().chain(last);
    items.map(|(_, named)| named.item).collect()
}

/// The items of `written`, which a migration writes into a source, in the order
/// that [`used_last`] gives them.
pub(super) fn in_order<T>(mut written: Vec<Named<T>>) -> Vec<T> {
    written.sort_by(|a, b| a.path.cmp(&b.path));
    let used = used(&written);
    used_last(written.into_iter().enumerate(), &used)
}

/// Leaves only the last of the items of each name, as when a later write
/// replaces an earlier one. Returns each name whose items differ, with the
/// number of its items.
fn take_repeated<T>(
    items: &mut Vec<T>,
    name: fn(&T) -> &str,
    is_same: fn(&T, &T) -> bool,
) -> Vec<(String, usize)> {
    let mut kept: Vec<T> = Vec::with_capacity(items.len());
    let mut names: Vec<(String, usize, bool)> = Vec::new();
    for item in items.drain(..).rev() {
        let Some(last) = kept.iter().find(|k| name(k) == name(&item)) else {
            names.push((name(&item).to_string(), 1, false));
            kept.push(item);
            continue;
        };
        for (_, count, differs) in names.iter_mut().filter(|(n, ..)| n == name(&item)) {
            *count += 1;
            *differs |= !is_same(last, &item);
        }
    }
    kept.reverse();
    *items = kept;
    let names = names.into_iter().rev().filter(|(.., differs)| *differs);
    names.map(|(name, count, _)| (name, count)).collect()
}

impl Integration {
    /// Leaves the last item of each name, and adds a warning for each name of
    /// several items that differ. Adds none when every item of the name is in
    /// the source, because the reading of the source gave one.
    pub(super) fn keep_one_of_each_name(&mut self, cx: &Context) {
        let skills = take_repeated(&mut self.skills, Skill::name, |a, b| {
            a.dir_files() == b.dir_files()
        });
        let servers = take_repeated(&mut self.mcp_servers, McpServer::name, PartialEq::eq);
        let agents = take_repeated(&mut self.agents, Agent::name, |a, b| {
            a.to_markdown(&[]) == b.to_markdown(&[])
        });
        let commands = take_repeated(&mut self.commands, Command::name, PartialEq::eq);
        for (item, kind, names) in [
            (Item::Skills, "skill", skills),
            (Item::Mcp, "MCP server", servers),
            (Item::Agents, "agent", agents),
            (Item::Commands, "command", commands),
        ] {
            for (name, count) in names {
                if self.count_in_source(item, &name) < count {
                    self.warnings.push(format!(
                        "{} has more than one {kind} with the name `{name}`, and an install uses only the last: give each {kind} a different name",
                        cx.tool
                    ));
                }
            }
        }
    }
}
