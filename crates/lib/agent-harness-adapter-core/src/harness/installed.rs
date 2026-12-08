//! The harnesses of a tool: `expand`, which reads `all` as every harness
//! with files at a scope, and `installed`, which gives those in the record.

use crate::{
    Result,
    fs::shown,
    harness::{Scope, Tool, read_record},
};

/// The harness ids of `names` at `scope`. When `names` contains `all`,
/// gives the id of every harness of the tool with files at the scope, in
/// the tool's order. Otherwise, gives `names` unchanged.
// sokf-implements: KIT-1_AC-3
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
/// record, in the tool's order. Writes nothing.
// sokf-implements: KIT-5_AC-2
pub fn installed<T: Tool + ?Sized>(tool: &T, scope: Scope) -> Result<Vec<String>> {
    let root = tool.root(scope)?;
    let path = tool.record_path(scope)?;
    let record = read_record(&path, &shown(&root, &path))?;
    Ok(tool
        .harnesses()
        .iter()
        .map(|h| h.id().to_string())
        .filter(|id| record.harnesses.contains_key(id))
        .collect())
}
