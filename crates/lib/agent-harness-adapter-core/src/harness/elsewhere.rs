//! The installs of the tool's harnesses in folders other than those in use.
//! Installs in different folders share each location that no variable moves and
//! that their harnesses read, such as `~/.agents/skills`.

use std::{collections::BTreeMap, path::PathBuf};

use crate::{
    Result, fs,
    harness::{
        Context, DeclinedStore, Part, Profile, Reads, Scope, Tool,
        folder::{Folders, is_table_of, reads, user_folder},
        in_source::own_sources,
        install::profile,
        part::Kind,
        record::{Record, Recorded},
    },
    integration::{Integration, Item},
};

/// The install of a harness in a folder other than the one in use, found
/// from a table of the record.
pub(super) struct Elsewhere {
    /// The harness's id.
    pub(super) harness: String,
    /// The table's name.
    pub(super) table: String,
    /// The parts that the user declined for the harness. The choice applies
    /// to every folder.
    pub(super) declined: Vec<String>,
    /// The locations from which the harness loads each item when it uses
    /// this folder. An item whose locations can't be found, such as because
    /// a settings file doesn't parse, is left out.
    reads: BTreeMap<Item, Reads>,
    /// The files in which the harness could have its block of instructions
    /// when it uses this folder ([`Harness::earlier_locations`]).
    ///
    /// [`Harness::earlier_locations`]: crate::harness::Harness::earlier_locations
    pub(super) earlier: Vec<String>,
    /// The parts rendered by the harness when it uses this folder, or `None`
    /// when they can't be found.
    pub(super) profile: Option<Profile>,
    /// The names of the file parts in which every file is its own source. The
    /// harness has such a part, although the record lists none of its files.
    in_source: Vec<String>,
    /// Whether this folder is the same directory as the folder in use, such as
    /// when one of the two paths is a link to the other.
    pub(super) in_use: bool,
    /// The folders that the table's name gives.
    pub(super) given: Vec<PathBuf>,
    /// The harness's main folder, or `None` for a harness without one.
    pub(super) folder: Option<PathBuf>,
}

/// The installs of `tool`'s harnesses that `record` lists in tables other
/// than `in_use`, the names of the tables for the folders in use. `cx` has
/// no moved folders. Such installs exist only at the user scope.
pub(super) fn elsewhere<T: Tool + ?Sized>(
    tool: &T,
    cx: &Context,
    store: &dyn DeclinedStore,
    integration: &Integration,
    record: &Record,
    in_use: &[String],
) -> Result<Vec<Elsewhere>> {
    if cx.scope != Scope::User {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for h in tool.harnesses() {
        if !h.scopes().contains(&cx.scope) {
            continue;
        }
        for table in record.harnesses.keys() {
            if !is_table_of(table, h.id()) || in_use.contains(table) {
                continue;
            }
            let folders = Folders::recorded(h.as_ref(), &cx.root, table);
            let folder = h
                .default_user_folder()
                .and_then(|f| folders.path(&cx.root, f));
            let given = folders.given().map(PathBuf::from).collect();
            let now = user_folder(h.as_ref(), &cx.root)?;
            let there = cx.with_folders(folders);
            let profile = profile(h.as_ref(), integration, &there).ok();
            let profile = profile.map(|(p, _)| p);
            let is_in_source = |p: &&Part| {
                let own = own_sources(integration, &there, h.id(), p);
                matches!(&p.kind, Kind::Files { files, .. } if !own.is_empty() && own.len() == files.len())
            };
            let parts = profile.iter().flat_map(Profile::parts);
            let in_source = parts.filter(is_in_source);
            out.push(Elsewhere {
                in_source: in_source.map(|p| p.name().to_string()).collect(),
                profile,
                harness: h.id().to_string(),
                table: table.clone(),
                given,
                folder: folder.clone(),
                in_use: folder.zip(now).is_some_and(|(a, b)| fs::same_dir(&a, &b)),
                declined: store.declined(h.id())?,
                earlier: h
                    .earlier_locations(Item::Instructions, cx.scope)
                    .iter()
                    .map(|l| there.location(l))
                    .collect(),
                reads: Item::ALL
                    .into_iter()
                    .filter_map(|i| Some((i, reads(h.as_ref(), i, &there).ok()?)))
                    .collect(),
            });
        }
    }
    Ok(out)
}

impl Elsewhere {
    /// Whether this install uses `part` at `location`:
    ///
    /// - `Some(true)` when the harness's own part is at `location`.
    /// - `Some(false)` when the harness might load `part` from `location` but
    ///   renders its own part in another location, and one of these is true: the
    ///   harness doesn't have its own part, because the record has no value for
    ///   it and not every file of it is its own source, or the record lists
    ///   `part` at `location` for the harness.
    /// - `None` when the install doesn't use `part`, such as when the user
    ///   declined it and the record has no value for it. When the record has
    ///   a value for a declined part, this install wrote the part before the
    ///   user declined it, and the user's choice doesn't change the result.
    ///   Also `None` for an external part, whose location is only shown in
    ///   the report, and isn't a path to compare.
    ///
    /// When the locations of the harness's own parts can't be found, the
    /// harness's own part counts as being at `location` if the record has a
    /// value for it, unless the part is an item that the harness never loads
    /// from there.
    pub(super) fn uses(&self, record: &Record, part: &Part, location: &str) -> Option<bool> {
        let written = self.value(record, part).is_some();
        let declined = self.declined.iter().any(|d| d == part.name());
        if matches!(part.kind, Kind::External(_)) || (declined && !written) {
            return None;
        }
        // A raw part can have a name that isn't an item's.
        let item = part.name().parse::<Item>().ok();
        let might = item
            .and_then(|i| self.reads.get(&i))
            .is_some_and(|r| r.may_load(location));
        let own = match &self.profile {
            Some(profile) => profile.part(part.name())?.location() == location,
            None => written && (might || item.is_none()),
        };
        if own {
            Some(true)
        } else {
            // The record lists the part there when an uninstall of another
            // harness kept it for this install.
            let kept = record
                .written(&self.table, part.name())
                .is_some_and(|w| w.copies().any(|c| c.location == location));
            let has_own = written || self.in_source.iter().any(|p| p == part.name());
            (might && (!has_own || kept)).then_some(false)
        }
    }

    /// Whether an uninstall keeps `part` at `location` for this install: the
    /// result of [`Self::uses`], but also `None` when the harness's own part at
    /// `location` has different content, as it can in a folder that a variable
    /// gives to several harnesses. A block of the tool counts whatever its
    /// text, because the harness would have no block without it.
    pub(super) fn needs(&self, record: &Record, part: &Part, location: &str) -> Option<bool> {
        let own = self.profile.as_ref().and_then(|p| p.part(part.name()));
        let differs = own.is_some_and(|p| {
            p.location() == location && !p.same_content(part) && !p.same_block(part)
        });
        self.uses(record, part, location).filter(|_| !differs)
    }

    /// The harness's own part named `name` in this folder, to compare with a
    /// part of another install that might be the same through a link. `None`
    /// when this folder is the same directory as the folder in use, because
    /// both installs then have the same files. Also `None` when the user
    /// declined the part and the record has no value for it, and when the
    /// harness has no such part or its parts can't be found.
    pub(super) fn linked_part(&self, record: &Record, name: &str) -> Option<&Part> {
        let declined = self.declined.iter().any(|d| d == name);
        let written = record.value(&self.table, name).is_some();
        let counts = !self.in_use && (written || !declined);
        self.profile.as_ref().filter(|_| counts)?.part(name)
    }

    /// The value of `part` in this install's table of `record`.
    fn value<'a>(&self, record: &'a Record, part: &Part) -> Option<&'a Recorded> {
        record.value(&self.table, part.name())
    }
}
