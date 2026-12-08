//! The `merge` kind of part: the tool's entries in the user's JSON or TOML
//! file, given by operations defined as data. The rest of the file keeps its
//! layout.

mod json;
mod op;
mod remove;
mod splice;
mod toml;

use json::parse_json;
pub use op::{EntryMatch, MergeOp};
pub(crate) use remove::render_unmerge;
use serde_json::Value;
pub(crate) use toml::parse_toml;

use crate::Result;

/// Whether `file` is merged as TOML, by its extension, rather than as JSON.
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "the parts' paths are the harnesses' own lower-case names, and `.toml` alone is \
              a TOML file"
)]
fn is_toml(file: &str) -> bool {
    file.ends_with(".toml")
}

/// The file to write with `ops` merged into `existing`, or `None` when
/// nothing changes. `file`, the part's path, chooses the format, and a
/// refusal gives it as the file's name.
pub(crate) fn render_merge(
    file: &str,
    existing: Option<&str>,
    ops: &[MergeOp],
) -> Result<Option<String>> {
    if is_toml(file) {
        toml::render_toml_merge(existing, ops, file)
    } else {
        json::render_merge(existing, ops, file)
    }
}

/// The tool's entries of each op found in `text`, with nothing for an op
/// whose entries aren't there. A file that doesn't parse gives a refusal
/// with `file` as the file's name.
pub(crate) fn observe_entries(file: &str, text: &str, ops: &[MergeOp]) -> Result<Vec<Value>> {
    if is_toml(file) {
        let doc = parse_toml(file, text)?;
        let mut out = Vec::new();
        for op in ops {
            if let Some(v) = toml::extract_toml(&doc, op)? {
                out.push(v);
            }
        }
        Ok(out)
    } else {
        let doc = parse_json(file, text)?;
        Ok(ops
            .iter()
            .filter_map(|op| json::extract(&doc, op))
            .collect())
    }
}
