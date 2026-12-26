//! The `merge` kind of part: the tool's entries in the user's JSON or TOML
//! file, given by operations defined as data. The rest of the file keeps its
//! layout.

mod entry;
mod json;
mod op;
mod remove;
pub(crate) mod rule;
mod splice;
mod toml;

pub(crate) use entry::{Entry, digest};
use json::parse_json;
pub(crate) use json::render_restored;
pub(crate) use op::Op;
pub use op::{EntryMatch, MergeOp};
pub(crate) use remove::{holds_nothing, render_unmerge};
use serde_json::Value;
pub(crate) use toml::parse_toml;
use toml_edit::DocumentMut;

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

/// A parsed file into which a part merges.
#[derive(Debug, Clone)]
pub(crate) enum Doc {
    Json(Value),
    Toml(Box<DocumentMut>),
}

impl Doc {
    /// Parses `text`, the text of the file `file`. A file that doesn't parse
    /// gives a refusal with `file` as the file's name.
    pub(crate) fn parse(file: &str, text: &str) -> Result<Self> {
        Ok(if is_toml(file) {
            Doc::Toml(Box::new(parse_toml(file, text)?))
        } else {
            Doc::Json(parse_json(file, text)?)
        })
    }

    /// What `op` writes, as found in the file, in the form of
    /// [`MergeOp::value`], or `None` when the file has none of it.
    pub(crate) fn extract(&self, op: &MergeOp) -> Result<Option<Value>> {
        match self {
            Doc::Json(doc) => Ok(json::extract(doc, op)),
            Doc::Toml(doc) => toml::extract_toml(doc, op),
        }
    }

    /// The value of a JSON file. `None` for a TOML file.
    pub(crate) fn json(&self) -> Option<&Value> {
        match self {
            Doc::Json(doc) => Some(doc),
            Doc::Toml(_) => None,
        }
    }

    /// Whether the value of the top-level key `key`, or the whole file for
    /// `None`, contains anything but empty objects and arrays.
    pub(crate) fn has_content(&self, key: Option<&str>) -> bool {
        fn is_bare(value: &Value) -> bool {
            match value {
                Value::Array(items) => items.iter().all(is_bare),
                Value::Object(members) => members.values().all(is_bare),
                _ => false,
            }
        }
        let is_full = |value: &Value| match key {
            Some(key) => value.get(key).is_some_and(|v| !is_bare(v)),
            None => !is_bare(value),
        };
        match self {
            Doc::Json(doc) => is_full(doc),
            Doc::Toml(doc) => toml::to_json(doc.as_item()).is_some_and(|v| is_full(&v)),
        }
    }

    /// The file's text, for JSON without its comments and its layout.
    pub(crate) fn plain(&self) -> String {
        match self {
            Doc::Json(doc) => doc.to_string(),
            Doc::Toml(doc) => doc.to_string(),
        }
    }

    /// The array at `path` of a JSON file. `None` for a TOML file, into which
    /// the library merges only members of objects.
    pub(super) fn array(&self, path: &[String]) -> Option<&Vec<Value>> {
        match self {
            Doc::Json(doc) => json::get(doc, path)?.as_array(),
            Doc::Toml(_) => None,
        }
    }
}

/// The tool's entries that a forced install of `ops` would leave in the file
/// `text`, and those found there now. In both, an ordered rule has the effect
/// that the file gives its pattern, which can be the user's. A file that
/// doesn't parse gives a refusal with `file` as the file's name.
pub(crate) fn entries_forced(
    file: &str,
    text: &str,
    ops: &[MergeOp],
) -> Result<(Vec<Value>, Vec<Value>)> {
    let entries = |text: &str| -> Result<Vec<Value>> {
        let doc = Doc::parse(file, text)?;
        let found = |op: &MergeOp| match (op.as_rule(), doc.json()) {
            (Some(rule), Some(value)) => Ok(rule.as_found(value)),
            _ => doc.extract(op),
        };
        let found: Result<Vec<Option<Value>>> = ops.iter().map(found).collect();
        Ok(found?.into_iter().flatten().collect())
    };
    let after = render_merge(file, Some(text), ops)?;
    Ok((entries(after.as_deref().unwrap_or(text))?, entries(text)?))
}

/// The tool's entries of each op found in `text`, with nothing for an op
/// whose entries aren't there. A file that doesn't parse gives a refusal
/// with `file` as the file's name.
pub(crate) fn observe_entries(file: &str, text: &str, ops: &[MergeOp]) -> Result<Vec<Value>> {
    let doc = Doc::parse(file, text)?;
    let found: Result<Vec<Option<Value>>> = ops.iter().map(|op| doc.extract(op)).collect();
    Ok(found?.into_iter().flatten().collect())
}
