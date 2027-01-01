//! The harnesses of a tool: `expand`, which reads `all` as every harness
//! with files at a scope, `installed`, which gives those in the record, and
//! `unknown_tables`, which gives what the record has of other harnesses.

use std::sync::Arc;

use crate::{
    Result,
    fs::shown,
    harness::{
        Harness, Scope, Tool, builtin, installed_in, is_table_of, read_record, record_of, root_of,
    },
};

/// The harness ids of `names` at `scope`. When `names` contains `all`,
/// gives the id of every harness of the tool with files at the scope, in
/// the tool's order. Otherwise, gives `names` unchanged.
pub fn expand<T: Tool + ?Sized, S: AsRef<str>>(tool: &T, names: &[S], scope: Scope) -> Vec<String> {
    if names.iter().any(|n| n.as_ref() == "all") {
        return tool
            .harnesses()
            .iter()
            .filter(|h| h.scopes().contains(&scope))
            .map(|h| h.id().to_string())
            .collect();
    }
    names.iter().map(|n| n.as_ref().to_string()).collect()
}

/// The ids of the harnesses installed at `scope`, which are those in the
/// record, in the tool's order. A harness whose folder a variable moved is
/// installed only when the record lists it in that folder. Writes nothing.
pub fn installed<T: Tool + ?Sized>(tool: &T, scope: Scope) -> Result<Vec<String>> {
    let root = root_of(tool, scope)?;
    let path = record_of(tool, scope)?;
    let record = read_record(&path, &shown(&root, &path))?;
    let home = root_of(tool, Scope::User).ok();
    let mut out = Vec::new();
    for h in tool.harnesses() {
        let tables = record.harnesses.keys();
        if installed_in(h.as_ref(), scope, &root, home.as_deref(), tables)?.is_some() {
            out.push(h.id().to_string());
        }
    }
    Ok(out)
}

/// Those of `tables`, the names of a record's tables, that belong to none of
/// `harnesses`, such as the table of a harness that only a later version of
/// the library has, or that only an earlier version of the tool supported. No
/// run removes such a table, because another clone can use the other version,
/// which finds what it wrote only through the table.
pub(crate) fn unknown_tables<'a>(
    harnesses: &[Arc<dyn Harness>],
    tables: impl IntoIterator<Item = &'a String>,
) -> Vec<String> {
    tables
        .into_iter()
        .filter(|t| !harnesses.iter().any(|h| is_table_of(t, h.id())))
        .cloned()
        .collect()
}

/// The message about `table`, one of [`unknown_tables`] in the record `file`.
pub(crate) fn skipped_note(table: &str, file: &str) -> String {
    if builtin().iter().any(|h| is_table_of(table, h.id())) {
        format!("{file} lists `{table}`, which the tool doesn't support: skipped")
    } else {
        unknown_note(table, file)
    }
}

/// The message about `id`, a harness that `file`, a config or a record, lists
/// and the library doesn't know.
pub(crate) fn unknown_note(id: &str, file: &str) -> String {
    format!("{file} lists `{id}`, which this version doesn't know: skipped")
}
