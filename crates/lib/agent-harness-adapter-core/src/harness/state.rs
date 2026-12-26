//! The state of a part, from a comparison of its content with the tool's by
//! meaning, and the value that the record keeps for a content.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::{
    Result,
    fs::read_text,
    harness::{
        Context, Markers, meaning,
        meaning::{Unusable, Vouch},
        merge::{digest, observe_entries},
        part::{Kind, Part},
        record::Recorded,
    },
};

// sokf:begin state
/// The state of a part.
// sokf-implements: KIT-3_AC-1
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum State {
    /// Declined by the user.
    Skipped,
    /// Another harness's part puts the same content in a location that this
    /// harness loads, or the part is in place, shared by the item's source.
    /// Nothing is written for it.
    Shared,
    /// The file, the block, or the entries aren't there.
    Absent,
    /// The same as the tool's content, by its meaning.
    Current,
    /// Differs from the tool's content and matches the recorded value: the
    /// tool wrote the content, and the tool's content has changed since.
    /// A part that isn't edited is also stale when content that the tool
    /// wrote for it, and no longer writes, is still there and unchanged, or
    /// when one of its files lacks the permission to execute that its source
    /// has.
    Stale,
    /// Differs from the tool's content and from the recorded value, or is
    /// present without a recorded value that can vouch for it.
    Edited,
}
// sokf:end state

impl State {
    /// The state's name in a report.
    pub fn as_str(self) -> &'static str {
        match self {
            State::Skipped => "skipped",
            State::Shared => "shared",
            State::Absent => "absent",
            State::Current => "current",
            State::Stale => "stale",
            State::Edited => "edited",
        }
    }
}

// sokf:begin found
/// A part's content in a form that can be compared: what the tool wants, or
/// what the files under the root contain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    /// A `file` part's files, as pairs of a relative path and a text.
    Files(Vec<(String, String)>),
    /// A `region` part's block, compared in the format chosen by its file's
    /// name.
    Block {
        /// The file that contains the block, relative to the root.
        file: String,
        /// The block, with LF line endings.
        text: String,
    },
    /// A `merge` part's entries that are present, in the order of the
    /// operations.
    Entries(Vec<Value>),
    /// An `external` part's text.
    Text(String),
}
// sokf:end found

/// What the files under the root contain for a part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Observed {
    /// Nothing the tool could own.
    Absent,
    /// The part's content as found.
    Present(Found),
}

/// The content that the tool wants for `part`.
pub(crate) fn expected(part: &Part) -> Found {
    match &part.kind {
        Kind::Files { files, .. } => Found::Files(files.clone()),
        // The block as the region contains it, so that the comparison by
        // bytes of a file with no known format finds the block that the
        // tool wrote.
        Kind::Region { file, block } => Found::Block {
            file: file.clone(),
            text: Markers::body(block),
        },
        // An operation that owns entries but has none, such as one for a
        // hook event that the tool no longer uses, expects nothing, so its
        // old entries make the part stale.
        Kind::Merge { ops, .. } => Found::Entries(
            ops.iter()
                .filter(|op| !op.expects_nothing())
                .map(|op| op.value().clone())
                .collect(),
        ),
        Kind::External(ext) => Found::Text(ext.expected()),
    }
}

/// Reads a part's content at the location `path` in the context `cx`, by the
/// part's kind. Returns a refusal for a `merge` file that doesn't parse.
pub(crate) fn observe(
    cx: &Context,
    part: &Part,
    path: &str,
    markers: &Markers,
) -> Result<Observed> {
    let fs_path = cx.path(path);
    Ok(match &part.kind {
        // Only the files that exist. A part with some of its files missing
        // differs from the tool's content, so that an edited file among the
        // others is never rewritten without `--force`. The part is absent
        // only when none of its files exists.
        Kind::Files { files, .. } => {
            let mut found = Vec::new();
            for (rel, _) in files {
                if let Some(text) = read_text(&fs_path.join(rel))? {
                    found.push((rel.clone(), text));
                }
            }
            if found.is_empty() {
                Observed::Absent
            } else {
                Observed::Present(Found::Files(found))
            }
        }
        Kind::Region { .. } => match read_text(&fs_path)?.and_then(|t| markers.find(&t)) {
            Some(text) => Observed::Present(Found::Block {
                file: path.to_string(),
                text,
            }),
            None => Observed::Absent,
        },
        Kind::Merge { ops, .. } => match read_text(&fs_path)? {
            Some(text) => {
                let entries = observe_entries(path, &text, ops)?;
                if entries.is_empty() {
                    Observed::Absent
                } else {
                    Observed::Present(Found::Entries(entries))
                }
            }
            None => Observed::Absent,
        },
        Kind::External(ext) => match ext.observe()? {
            Some(text) => Observed::Present(Found::Text(text)),
            None => Observed::Absent,
        },
    })
}

/// A content's fingerprints: one, or one for each file of a file part.
enum Prints {
    One(same_same::Fingerprint),
    Files(Vec<(String, same_same::Fingerprint)>),
}

/// The fingerprints of a content: each file's in the format chosen by its
/// name, a block's as a fragment in the format chosen by its file's name,
/// an external text's by its bytes, and the plain hash of a merge part's
/// entries.
fn prints(content: &Found) -> Prints {
    match content {
        Found::Files(files) => Prints::Files(
            files
                .iter()
                .map(|(path, text)| (path.clone(), meaning::file(path, text)))
                .collect(),
        ),
        Found::Block { file, text } => Prints::One(meaning::block(file, text)),
        Found::Entries(entries) => Prints::One(digest(&Value::Array(entries.clone()))),
        Found::Text(text) => Prints::One(meaning::text(text)),
    }
}

/// Whether two contents mean the same. The files of a file part compare by
/// their paths and their meanings, a block or an external text by its
/// meaning, and entries by their values.
// sokf-implements: KIT-3_AC-2
fn equal(a: &Found, prints_a: &Prints, b: &Found) -> bool {
    match (a, prints_a, b) {
        (Found::Entries(x), _, Found::Entries(y)) => x == y,
        (Found::Files(_), Prints::Files(x), Found::Files(_)) => {
            let Prints::Files(y) = prints(b) else {
                return false;
            };
            x.len() == y.len()
                && x.iter()
                    .zip(&y)
                    .all(|((p, s), (q, t))| p == q && meaning::same(s, t))
        }
        (Found::Block { .. }, Prints::One(x), Found::Block { .. })
        | (Found::Text(_), Prints::One(x), Found::Text(_)) => {
            let Prints::One(y) = prints(b) else {
                return false;
            };
            meaning::same(x, &y)
        }
        _ => false,
    }
}

/// What the record says of a content found, by its fingerprints. The record
/// vouches for a file part's content when each recorded file that the tool
/// still wants is found, and each file found is recorded and matches its
/// recorded value. A recorded file that the tool no longer wants can be
/// absent. The record vouches for any other part's content when the
/// content matches the part's one recorded value.
fn vouch(recorded: &Recorded, found: &Prints, expected: &Found) -> Vouch {
    match (recorded, found, expected) {
        (Recorded::One(value), Prints::One(print), _) => {
            let wanted = match prints(expected) {
                Prints::One(w) => Some(w),
                Prints::Files(_) => None,
            };
            meaning::vouch(value, print, wanted.as_ref())
        }
        (Recorded::Files(values), Prints::Files(prints), Found::Files(wanted)) => {
            let missing = wanted.iter().any(|(path, _)| {
                values.contains_key(path) && !prints.iter().any(|(p, _)| p == path)
            });
            if missing || prints.iter().any(|(p, _)| !values.contains_key(p)) {
                return Vouch::Differs;
            }
            let vouches: Vec<Vouch> = prints
                .iter()
                .map(|(path, print)| {
                    let wanted = wanted
                        .iter()
                        .find(|(p, _)| p == path)
                        .map(|(p, t)| meaning::file(p, t));
                    meaning::vouch(&values[path], print, wanted.as_ref())
                })
                .collect();
            if vouches.contains(&Vouch::Differs) {
                Vouch::Differs
            } else {
                vouches
                    .into_iter()
                    .find(|v| matches!(v, Vouch::Unusable(_)))
                    .unwrap_or(Vouch::Holds)
            }
        }
        // For a file part, a string that isn't a fingerprint is a hash in
        // the form of 0.4.0. Any other value that doesn't fit the part has
        // the record's form but not the part's shape.
        (Recorded::One(value), Prints::Files(_), _)
            if value.parse::<same_same::Fingerprint>().is_err() =>
        {
            Vouch::Unusable(Unusable::Old)
        }
        _ => Vouch::Unusable(Unusable::Shape),
    }
}

/// The state of a part, from the content found, the tool's content, and the
/// recorded value. When the part is edited because the record couldn't
/// tell an edit from the tool's earlier content, also gives the reason.
// sokf-implements: KIT-3_AC-10
pub(crate) fn state(
    observed: &Observed,
    expected: &Found,
    recorded: Option<&Recorded>,
    declined: bool,
) -> (State, Option<Unusable>) {
    if declined {
        return (State::Skipped, None);
    }
    let Observed::Present(found) = observed else {
        return (State::Absent, None);
    };
    let found_prints = prints(found);
    if equal(found, &found_prints, expected) {
        return (State::Current, None);
    }
    match recorded.map(|r| vouch(r, &found_prints, expected)) {
        Some(Vouch::Holds) => (State::Stale, None),
        Some(Vouch::Unusable(why)) => (State::Edited, Some(why)),
        Some(Vouch::Differs) | None => (State::Edited, None),
    }
}

/// The value that the record keeps for a content, in the text form of
/// `same-same`: the fingerprint of a region's block or of an external text,
/// the plain hash of a merge part's entries, or a table of each file's
/// fingerprint by its path in the part.
// sokf-implements: KIT-3_AC-9
pub(crate) fn hash(content: &Found) -> Recorded {
    match prints(content) {
        Prints::One(print) => Recorded::One(print.to_string()),
        Prints::Files(files) => Recorded::Files(
            files
                .into_iter()
                .map(|(path, print)| (path, print.to_string()))
                .collect::<BTreeMap<_, _>>(),
        ),
    }
}

/// Whether `recorded` is the value of `content`. `false` for a value that the
/// library can't compare.
pub(crate) fn holds(recorded: &Recorded, content: &Found) -> bool {
    vouch(recorded, &prints(content), content) == Vouch::Holds
}

/// Whether `recorded` is the value of content other than `content`. `false`
/// for a value that the library can't compare.
pub(crate) fn differs(recorded: &Recorded, content: &Found) -> bool {
    vouch(recorded, &prints(content), content) == Vouch::Differs
}

#[cfg(test)]
mod tests;
