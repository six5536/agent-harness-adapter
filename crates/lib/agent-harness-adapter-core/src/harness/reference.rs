//! Which files a harness loads without its reference to the instructions'
//! source, so that the choice of the shared locations doesn't depend on
//! whether an earlier install wrote the reference.

use std::path::Path;

use serde_json::Value;

use crate::{
    Result,
    fs::read_text,
    harness::{
        Part, Reads,
        folder::reads,
        install::{Member, Run},
        leftover::copies,
        merge::{Doc, Entry, render_unmerge},
        part::Kind,
        record::CopyKind,
    },
    integration::Item,
};

impl Run {
    /// The locations from which the harness of `m` loads `item` without
    /// `part`, its reference to the item's source. For a reference that is a
    /// region, the result is only the region's file, because the harness might
    /// load its other files only through an import in that file, as Claude
    /// Code does. For a reference in a settings file, the result is the
    /// locations that the harness gives for the file without the tool's
    /// entries, because an entry can add a file to those that the harness
    /// loads.
    // sokf-implements: KIT-19_AC-11
    pub(super) fn reads_without(&self, m: &Member, item: Item, part: &Part) -> Result<Reads> {
        let Kind::Merge { file, .. } = &part.kind else {
            return Ok(Reads::always([part.location()]));
        };
        let mut cx = self.context(m);
        let Some(left) = self.without_own_entries(m, part, &cx.path(file))? else {
            return Ok(m.reads[&item].clone());
        };
        cx.rendered.clone_from(&m.rendered);
        cx.replaced = Some((file.clone(), left));
        reads(m.harness.as_ref(), item, &cx)
    }

    /// The text of the file of `part` at `path` without its comments and
    /// without the entries that the record lists there as the tool's. `None`
    /// when the file has none of these entries. The library reads the file
    /// only when the record lists such an entry, so that a file that doesn't
    /// parse causes no refusal when it has nothing of the tool.
    fn without_own_entries(&self, m: &Member, part: &Part, path: &Path) -> Result<Option<String>> {
        let (name, at) = (part.name(), part.location());
        let Some(value) = self.record.value(&m.table, name) else {
            return Ok(None);
        };
        let entries: Vec<Entry> = copies(self, &m.table, name, value, Some(part))
            .into_iter()
            .filter(|c| c.kind == CopyKind::Merge && self.same_place(&c.location, &at))
            .flat_map(|c| c.entries)
            .filter(|e| !e.found)
            .collect();
        if entries.is_empty() {
            return Ok(None);
        }
        let Some(text) = read_text(path)? else {
            return Ok(None);
        };
        let doc = Doc::parse(&at, &text)?;
        let ops = entries
            .iter()
            .filter_map(|e| Some(e.removal(&e.find(&doc)?)));
        // The text without comments, because the library refuses to change
        // some files with comments, and nothing here is written.
        render_unmerge(&at, &doc.plain(), &ops.collect::<Vec<_>>())
    }
}

/// Removes from `entries`, the entries of a reference written by a version up
/// to 0.7.1, all but the one with `source`, the location of the item's source.
/// The others, such as the default names in the list of Qwen Code's files, can
/// be the user's, and the record of such a version doesn't list the entries.
pub(super) fn keep_source(entries: &mut Vec<Entry>, source: Option<&str>) {
    entries.retain(|e| source.is_some_and(|s| e.matches(&Value::String(s.to_string()))));
}
