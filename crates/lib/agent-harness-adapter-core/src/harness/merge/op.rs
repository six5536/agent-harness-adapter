//! The merge operations, which state the entries of a harness's
//! configuration file that the tool owns.

use serde_json::Value;

use super::rule::{Effect, Lists, Rule};

/// Entries owned by the tool in a JSON or TOML file, built by
/// [`MergeOp::array_entry`], [`MergeOp::object_member`],
/// [`MergeOp::owned_entries`], or [`MergeOp::group_entries`].
// sokf-implements: KIT-2_AC-3
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOp(pub(crate) Op);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Op {
    ArrayEntry {
        path: Vec<String>,
        value: Value,
        /// Whether the array's other entries need this one, because the array
        /// replaces a list of defaults. A removal leaves the default entries
        /// while the array has any other entry.
        is_default: bool,
    },
    ObjectMember {
        path: Vec<String>,
        key: String,
        value: Value,
        /// Whether the op finds the member only while the member has the
        /// value. Only an op for a removal is exact.
        exact: bool,
        /// The path of the content that needs the member, or an empty path
        /// for a member that nothing else needs. A removal from a JSON file
        /// leaves the member while the file has something other than comments
        /// at the path.
        needed_by: Vec<String>,
    },
    /// An ordered rule, as a member of an object or an entry of an array.
    Rule(Rule),
    OwnedEntries {
        path: Vec<String>,
        field: String,
        owned: EntryMatch,
        entries: Value,
    },
    GroupEntries {
        path: Vec<String>,
        entries: String,
        field: String,
        owned: EntryMatch,
        groups: Value,
    },
}

// sokf:begin entry-match
/// Which entries are the tool's: those whose owning field matches. See
/// [`MergeOp::owned_entries`] and [`MergeOp::group_entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EntryMatch {
    /// The field starts with the text, such as `mytool hook `.
    Prefix(String),
    /// The field contains the text, such as ` hook `, for a tool whose
    /// program users might rename or call by its path.
    Contains(String),
    /// At least one of the matches in the list matches.
    Any(Vec<EntryMatch>),
}
// sokf:end entry-match

impl EntryMatch {
    /// Whether `text` matches.
    pub fn matches(&self, text: &str) -> bool {
        match self {
            EntryMatch::Prefix(p) => text.starts_with(p.as_str()),
            EntryMatch::Contains(c) => text.contains(c.as_str()),
            EntryMatch::Any(all) => all.iter().any(|m| m.matches(text)),
        }
    }

    /// One match for all of `matches`: the match itself when `matches` has
    /// one distinct match, else [`EntryMatch::Any`] of the distinct matches.
    pub fn any_of<I: IntoIterator<Item = EntryMatch>>(matches: I) -> Self {
        let mut all: Vec<EntryMatch> = Vec::new();
        for m in matches {
            if !all.contains(&m) {
                all.push(m);
            }
        }
        if all.len() == 1 {
            all.pop().expect("one")
        } else {
            EntryMatch::Any(all)
        }
    }
}

fn segments<P: IntoIterator<Item = S>, S: Into<String>>(path: P) -> Vec<String> {
    path.into_iter().map(Into::into).collect()
}

impl MergeOp {
    /// An op that adds `value` to the array at `path`, unless the array
    /// already contains it. `path` is a list of keys from the top-level
    /// object, such as `["permissions", "allow"]`. The op finds the entry by
    /// equality.
    pub fn array_entry<P: IntoIterator<Item = S>, S: Into<String>>(
        path: P,
        value: impl Into<Value>,
    ) -> Self {
        MergeOp(Op::ArrayEntry {
            path: segments(path),
            value: value.into(),
            is_default: false,
        })
    }

    /// An op that adds `value` to the array at `path`, as
    /// [`MergeOp::array_entry`] does. `value` is one of the defaults that the
    /// harness uses without the array. A removal leaves the entry while the
    /// array has an entry other than the defaults, because the harness would
    /// otherwise no longer use this default.
    pub(crate) fn default_entry<P: IntoIterator<Item = S>, S: Into<String>>(
        path: P,
        value: impl Into<Value>,
    ) -> Self {
        MergeOp(Op::ArrayEntry {
            path: segments(path),
            value: value.into(),
            is_default: true,
        })
    }

    /// An op that sets the member `key` of the object, or TOML table, at
    /// `path` to `value`, such as `tool` under `["mcpServers"]`. `path` is
    /// empty for the top level. The op finds the member by its key. It's the
    /// only operation that a TOML file takes.
    pub fn object_member<P: IntoIterator<Item = S>, S: Into<String>>(
        path: P,
        key: impl Into<String>,
        value: impl Into<Value>,
    ) -> Self {
        MergeOp(Op::ObjectMember {
            path: segments(path),
            key: key.into(),
            value: value.into(),
            exact: false,
            needed_by: Vec::new(),
        })
    }

    /// An op for the ordered rule `pattern` with `effect` in a JSON file whose
    /// rules are in `lists`. It's for a harness that applies the last of its
    /// rules that matches, such as OpenCode with its `permission.bash`. The
    /// merge finds the rule's place among the other rules.
    pub(crate) fn rule(lists: Lists, pattern: impl Into<String>, effect: Effect) -> Self {
        MergeOp(Op::Rule(Rule::new(lists, pattern.into(), effect)))
    }

    /// An op for the removal of the member `key` of the object at `path`, only
    /// while the member has the value `value`.
    pub(super) fn exact_member(path: Vec<String>, key: &str, value: Value) -> Self {
        MergeOp(Op::ObjectMember {
            path,
            key: key.into(),
            value,
            exact: true,
            needed_by: Vec::new(),
        })
    }

    /// The op's ordered rule, if it is for one.
    pub(crate) fn as_rule(&self) -> Option<&Rule> {
        match &self.0 {
            Op::Rule(rule) => Some(rule),
            _ => None,
        }
    }

    /// The op without the path of the content that needs its member or entry, so
    /// that a removal takes out the member or the entry even when the file has
    /// that content.
    pub(crate) fn unneeded(&self) -> Self {
        let mut out = self.clone();
        match &mut out.0 {
            Op::ObjectMember { needed_by, .. } => needed_by.clear(),
            Op::ArrayEntry { is_default, .. } => *is_default = false,
            _ => {}
        }
        out
    }

    /// An op that sets the member `key` at the top level of a JSON file to
    /// `value`, as [`MergeOp::object_member`] does. A removal leaves the
    /// member while the file has something other than comments at the path
    /// `needed_by`. The op is for a member that the user's own content needs
    /// too, such as the version of a hooks file.
    pub(crate) fn file_member<P: IntoIterator<Item = S>, S: Into<String>>(
        key: impl Into<String>,
        value: impl Into<Value>,
        needed_by: P,
    ) -> Self {
        MergeOp(Op::ObjectMember {
            path: Vec::new(),
            key: key.into(),
            value: value.into(),
            exact: false,
            needed_by: segments(needed_by),
        })
    }

    /// An op for the tool's entries of the array at `path`: the objects whose
    /// member `field` is a string that `owned` matches. The op removes the
    /// tool's entries, and puts `entries`, an array of objects, where the
    /// tool's first entry was, or else at the end of the array. The user's
    /// entries stay.
    pub fn owned_entries<P: IntoIterator<Item = S>, S: Into<String>>(
        path: P,
        field: impl Into<String>,
        owned: EntryMatch,
        entries: Vec<Value>,
    ) -> Self {
        MergeOp(Op::OwnedEntries {
            path: segments(path),
            field: field.into(),
            owned,
            entries: Value::Array(entries),
        })
    }

    /// An op for the tool's entries in the groups of the array at `path`.
    /// Each group is an object with its entries as an array under the key
    /// `entries`, and other keys, such as a `matcher`. An entry is the tool's
    /// when its member `field` is a string that `owned` matches. The tool
    /// owns those entries, not the groups. Each of `groups` is an object with
    /// the tool's entries under `entries`. The op removes the tool's entries,
    /// and then puts the entries of each of `groups` where the tool's first
    /// entry was in the first group that had one and has the same other
    /// keys. A group of `groups` with no such match goes at the end of the
    /// array. The user's entries and keys stay, and a group that had only the
    /// tool's entries and is left empty goes, unless it has a comment of the
    /// user.
    pub fn group_entries<P: IntoIterator<Item = S>, S: Into<String>>(
        path: P,
        entries: impl Into<String>,
        field: impl Into<String>,
        owned: EntryMatch,
        groups: Vec<Value>,
    ) -> Self {
        MergeOp(Op::GroupEntries {
            path: segments(path),
            entries: entries.into(),
            field: field.into(),
            owned,
            groups: Value::Array(groups),
        })
    }

    /// The value written by the op: the member, the entry, or the array of
    /// the tool's entries or groups.
    pub fn value(&self) -> &Value {
        match &self.0 {
            Op::ArrayEntry { value, .. } | Op::ObjectMember { value, .. } => value,
            Op::Rule(rule) => &rule.value,
            Op::OwnedEntries { entries, .. } => entries,
            Op::GroupEntries { groups, .. } => groups,
        }
    }

    /// The path of the op's container.
    pub(crate) fn path(&self) -> &[String] {
        match &self.0 {
            Op::ArrayEntry { path, .. }
            | Op::ObjectMember { path, .. }
            | Op::OwnedEntries { path, .. }
            | Op::GroupEntries { path, .. }
            | Op::Rule(Rule { path, .. }) => path,
        }
    }

    /// The path of the content that needs the op's member or entry, or an empty
    /// path. For a default entry, that content is the array with the entry.
    pub(crate) fn needed_by(&self) -> &[String] {
        match &self.0 {
            Op::ObjectMember { needed_by, .. } => needed_by,
            Op::ArrayEntry {
                path,
                is_default: true,
                ..
            } => path,
            _ => &[],
        }
    }

    /// Whether the op is for owned entries but has none to write, so that it
    /// only removes the tool's old entries.
    pub(crate) fn expects_nothing(&self) -> bool {
        match &self.0 {
            Op::OwnedEntries { entries: v, .. } | Op::GroupEntries { groups: v, .. } => {
                v.as_array().is_some_and(Vec::is_empty)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_matches() {
        assert!(EntryMatch::Prefix("a".into()).matches("ab"));
        assert!(!EntryMatch::Prefix("b".into()).matches("ab"));
        assert!(EntryMatch::Contains("b".into()).matches("abc"));
        let any = EntryMatch::any_of([
            EntryMatch::Prefix("x".into()),
            EntryMatch::Prefix("y".into()),
            EntryMatch::Prefix("x".into()),
        ]);
        assert_eq!(
            any,
            EntryMatch::Any(vec![
                EntryMatch::Prefix("x".into()),
                EntryMatch::Prefix("y".into())
            ])
        );
        assert!(any.matches("y1") && !any.matches("z"));
        assert_eq!(
            EntryMatch::any_of([EntryMatch::Prefix("x".into())]),
            EntryMatch::Prefix("x".into())
        );
    }
}
