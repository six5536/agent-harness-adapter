//! The warnings about a declined part that its harness still loads, from the
//! item's source or from a file that the tool writes for another harness. An
//! install into the harness changes neither, so without a warning the user would
//! believe that the part is off.

use std::{collections::BTreeMap, path::Path};

use super::{
    Companion, Context, Force, InstallOptions, Part, Tool,
    install::{Member, Run, run},
    part::Kind,
    state::{Observed, observe},
};
use crate::{
    fs::{one_line, real, shown_from_home},
    integration::Item,
};

/// An install of a harness, with the harness's own part at a place.
struct Writer<'a> {
    /// The harness's id.
    id: &'a str,
    /// Whether the user declined the part for the harness.
    declined: bool,
    /// The harness's main folder, when it isn't the folder in use.
    folder: Option<&'a Path>,
}

impl Writer<'_> {
    /// The install that removes the part of a declined writer. `home` is the home
    /// directory.
    fn install(&self, home: &Path) -> String {
        let folder = self.folder.map(|f| shown_from_home(home, f));
        folder.map_or_else(
            || self.id.to_string(),
            |f| format!("{} with the folder {}", self.id, one_line(&f)),
        )
    }
}

/// The items of `all`, each once, as a list.
fn listed(all: impl Iterator<Item = String>) -> String {
    let mut out: Vec<String> = Vec::new();
    for one in all {
        if !out.contains(&one) {
            out.push(one);
        }
    }
    out.join(", ")
}

/// The warnings of [`Run::still_loaded`] after an install with `opts`, whose
/// first run was `first`. A new run finds them, because what a harness loads can
/// depend on the text that the install left in a file, such as on an import in
/// `CLAUDE.md`. The install is complete, so an error of the new run only leaves
/// the warnings out.
pub(super) fn after_install<T: Tool + ?Sized>(
    tool: &T,
    opts: &InstallOptions,
    first: &Run,
) -> Vec<String> {
    let mut named = first.members.iter().filter(|m| m.named);
    if named.all(|m| m.declined.is_empty()) {
        return Vec::new();
    }
    // The install might have removed a forced part that only the record had, and
    // a run refuses such a part.
    let options = InstallOptions {
        force: Force::None,
        ..opts.clone()
    };
    run(tool, &options).map_or_else(|_| Vec::new(), |run| run.still_loaded())
}

/// The companion file that the harness of `m` needs at `cx` to load `item` from
/// `at`.
fn companion(m: &Member, item: Item, at: &str, cx: &Context) -> Option<Companion> {
    let part = Part::region(item.as_str(), at, "");
    m.harness.companions(cx, &[part]).into_iter().next()
}

impl Run {
    /// The warnings about each declined part that an installed harness, named by
    /// the user, loads or might load from the files as they are. Leaves out what
    /// the tool left in the harness's own files, about which the leftovers have
    /// warnings.
    pub(super) fn still_loaded(&self) -> Vec<String> {
        let mut out = Vec::new();
        for m in self.members.iter().filter(|m| m.named) {
            if !self.record.harnesses.contains_key(&m.table) {
                continue;
            }
            for item in Item::ALL {
                let name = item.as_str();
                let Some(part) = m.profile.part(name).filter(|_| m.declines(name)) else {
                    continue;
                };
                let id = m.harness.id();
                let warning = |at: &str, always: bool, rest: &str| {
                    let loads = if always {
                        "still loads"
                    } else {
                        "might still load"
                    };
                    let at = one_line(at);
                    format!(
                        "{id} {loads} the {item} from {at}, although the part is declined; {rest}"
                    )
                };
                let import = |at: &str| {
                    let import = self.import(m, item, at)?;
                    let line = one_line(import.text.trim());
                    let file = one_line(&import.path);
                    Some(format!("delete the line `{line}` from {file}"))
                };
                if let Some((at, always)) = self.source_loaded(m, item, part) {
                    let rest = import(&at).map_or_else(
                        || format!("no install stops {id} from reading this source, so stop it yourself, or take the part off the declined parts"),
                        |delete| format!("to turn it off for {id}, {delete}"),
                    );
                    out.push(warning(&at, always, &rest));
                }
                for (at, (always, writers)) in self.copies_loaded(m, item, part) {
                    let users = writers.iter().filter(|w| !w.declined);
                    let users = listed(users.map(|w| w.id.to_string()));
                    let rest = if let Some(delete) = import(&at) {
                        format!("to turn it off for {id}, {delete}")
                    } else if users.is_empty() {
                        let installs = writers.iter().map(|w| w.install(&self.cx.root));
                        format!("install into {} to remove it there", listed(installs))
                    } else {
                        format!("to turn it off for {id}, decline it for {users} too")
                    };
                    out.push(warning(&at, always, &rest));
                }
            }
        }
        out
    }

    /// The companion file that the harness of `m` needs to load `item` from `at`,
    /// with the line that makes the harness do so, such as the import in
    /// `CLAUDE.md`. `None` when the harness loads `at` by itself, or through a
    /// link.
    fn import(&self, m: &Member, item: Item, at: &str) -> Option<Companion> {
        // Nothing is under the path of a file, so the harness finds none of its
        // files there.
        let mut nowhere = self.context(m);
        nowhere.root.clone_from(&self.record_path);
        let import = companion(m, item, at, &nowhere)?;
        (!self.same_place(&import.path, at)).then_some(import)
    }

    /// Whether the harness of `m` loads `item` from `at` only after it gets a
    /// companion file, which is absent, because the user declined the part. The
    /// locations that the harness gives assume that an install creates the file.
    fn lacks_import(&self, m: &Member, item: Item, at: &str) -> bool {
        let needed = companion(m, item, at, &self.context(m));
        needed.is_some_and(|c| std::fs::symlink_metadata(self.cx.path(&c.path)).is_err())
    }

    /// The place from which the harness of `m` loads the source of `item`, and
    /// whether it always does. `part` is the harness's declined part.
    fn source_loaded(&self, m: &Member, item: Item, part: &Part) -> Option<(String, bool)> {
        let at = self.sources.get(&item)?;
        // The harness loads the source only through the tool's reference, which
        // the next install removes, or which has a warning because someone changed
        // it.
        if part.is_reference() && self.record.value(&m.table, item.as_str()).is_some() {
            return None;
        }
        let reads = &m.reads[&item];
        if reads.loads(at) {
            return (!self.lacks_import(m, item, at)).then(|| (at.clone(), true));
        }
        // The harness might not know the form of the source of the hooks or of the
        // MCP servers.
        if item != Item::Hooks
            && !m.profile.has_other_link(item)
            && let Some(at) = self.linked_source(item, part, reads)
        {
            return Some((at, true));
        }
        if reads.may_load(at) {
            return Some((at.clone(), false));
        }
        let source = real(&self.integration.source(item)?.path);
        let mut all = reads.always.iter().chain(&reads.maybe);
        let link = all.find(|l| real(&self.cx.path(l)) == source)?;
        Some((link.clone(), false))
    }

    /// The places from which the harness of `m` loads `item` as the tool installed
    /// it for other harnesses, each with whether the harness always loads it, and
    /// with these harnesses. `part` is the harness's declined part.
    fn copies_loaded<'a>(
        &'a self,
        m: &Member,
        item: Item,
        part: &Part,
    ) -> BTreeMap<String, (bool, Vec<Writer<'a>>)> {
        let here = self.members.iter().enumerate().map(|(i, o)| {
            let id = o.harness.id();
            let moved = self.is_moved(i);
            (id, None, &o.table, Some(&o.profile), &o.refused, moved)
        });
        let there = self.elsewhere.iter().map(|e| {
            let is_moved = !e.given.is_empty();
            let (id, folder) = (e.harness.as_str(), e.folder.as_deref());
            let profile = e.profile.as_ref();
            (id, folder, &e.table, profile, &e.declined, is_moved)
        });
        let source = self.integration.source(item).map(|s| real(&s.path));
        let reads = &m.reads[&item];
        let mut out = BTreeMap::new();
        for (id, folder, table, profile, declined, is_moved) in here.chain(there) {
            let theirs = profile.and_then(|p| p.part(item.as_str()));
            let Some(theirs) = theirs.filter(|_| *table != m.table) else {
                continue;
            };
            // Whether another harness follows a reference isn't known.
            let is_copy = !theirs.is_reference() && !matches!(theirs.kind, Kind::External(_));
            let at = theirs.location();
            let is_read = || {
                let mut all = reads.always.iter().chain(&reads.maybe);
                all.any(|l| self.same_place(l, &at))
            };
            let declined = declined.iter().any(|d| d == item.as_str());
            // The record of a harness that shares a part doesn't always list the
            // part. What only looks like a declined part can be the user's own.
            let is_installed = if declined {
                self.record.value(table, item.as_str()).is_some()
            } else {
                self.record.harnesses.contains_key(table)
            };
            let is_source = || source.as_ref() == Some(&real(&self.cx.path(&at)));
            if !is_copy
                || !is_installed
                || (is_moved && !theirs.has_file_type_of(part))
                || !is_read()
                || is_source()
                || self.lacks_import(m, item, &at)
            {
                continue;
            }
            let found = observe(&self.cx, theirs, &at, &self.markers);
            if matches!(found, Ok(Observed::Present(_))) {
                let always = reads.loads(&at);
                let (_, writers) = out.entry(at).or_insert_with(|| (always, Vec::new()));
                writers.push(Writer {
                    id,
                    declined,
                    folder,
                });
            }
        }
        out
    }
}
