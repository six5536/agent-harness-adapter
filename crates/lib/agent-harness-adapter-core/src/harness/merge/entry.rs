//! The recorded form of a merge operation: where an entry is, what finds
//! it, and the plain hash of its value, but never the value itself, which
//! can contain a secret. From this form, a later run finds an entry that the
//! tool no longer declares.

use serde_json::{Map, Value, json};

use super::{
    Doc,
    op::{EntryMatch, MergeOp, Op},
    rule::{Effect, In, Rule},
};
use crate::{
    harness::meaning::{self, Vouch},
    integration::DISPATCH,
};

/// One recorded entry of a merge part, or all the tool's entries of one hook
/// event, which share one hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// The path of the entry's container.
    path: Vec<String>,
    by: Finder,
    /// The plain hash of the entry's value, in the text form of `same-same`.
    hash: String,
    /// The path of the content that needs the entry, as [`MergeOp::needed_by`]
    /// gives it, or an empty path.
    needed_by: Vec<String>,
    /// Whether the entry counts as the user's, because it was in the file
    /// before the tool first declared it, or because the file is or was its
    /// source.
    pub(crate) found: bool,
}

/// What finds an entry in its container.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Finder {
    /// Nothing but the hash of its value, for one entry of an array.
    Hash,
    /// Its key, for a member of an object.
    Key(String),
    /// The pattern of an ordered rule, for a member of an object. The rule is
    /// there only while the member has the recorded effect.
    Rule(String),
    /// The field, and the match for the field's value, that find all the
    /// tool's entries of an array, and, for entries in groups, the key of a
    /// group's entries.
    Owned {
        field: String,
        owned: EntryMatch,
        entries: Option<String>,
    },
}

/// The plain hash of `value` as compact JSON with the keys of each object
/// sorted.
pub(crate) fn digest(value: &Value) -> same_same::Fingerprint {
    let mut value = value.clone();
    value.sort_all_objects();
    meaning::plain(value.to_string().as_bytes())
}

/// `owned` in the record's form: `{"prefix": …}`, `{"contains": …}`, or
/// `{"any": […]}`.
fn match_value(owned: &EntryMatch) -> Value {
    match owned {
        EntryMatch::Prefix(p) => json!({ "prefix": p }),
        EntryMatch::Contains(c) => json!({ "contains": c }),
        EntryMatch::Any(all) => {
            json!({ "any": all.iter().map(match_value).collect::<Vec<_>>() })
        }
    }
}

/// The match from `value`, its form in the record, or `None` when `value` has
/// another form.
fn match_of(value: &Value) -> Option<EntryMatch> {
    let map = value.as_object().filter(|m| m.len() == 1)?;
    let (key, value) = map.iter().next()?;
    match key.as_str() {
        "prefix" => Some(EntryMatch::Prefix(value.as_str()?.to_string())),
        "contains" => Some(EntryMatch::Contains(value.as_str()?.to_string())),
        "any" => value
            .as_array()?
            .iter()
            .map(match_of)
            .collect::<Option<Vec<_>>>()
            .map(EntryMatch::Any),
        _ => None,
    }
}

/// The single matches in `owned`, in their order.
fn leaves(owned: &EntryMatch) -> Vec<EntryMatch> {
    match owned {
        EntryMatch::Any(all) => all.iter().flat_map(leaves).collect(),
        one => vec![one.clone()],
    }
}

/// What `owned` says of a field, such as ``starts with `mytool ` ``.
fn phrase(owned: &EntryMatch) -> String {
    match owned {
        EntryMatch::Contains(c) => format!("contains `{c}`"),
        EntryMatch::Prefix(p) => format!("starts with `{p}`"),
        EntryMatch::Any(all) => {
            let all: Vec<String> = all.iter().map(phrase).collect();
            all.join(" or ")
        }
    }
}

impl Entry {
    /// Whether `other`, an entry of the same file, is in the content that
    /// needs this entry.
    pub(crate) fn is_needed_by(&self, other: &Entry) -> bool {
        !self.needed_by.is_empty() && other.path.starts_with(&self.needed_by)
    }

    /// Whether the other entries of the array at `path` need this one, or `None`
    /// when this entry isn't in that array.
    pub(crate) fn in_array(&self, path: &[String]) -> Option<bool> {
        (self.by_value() && self.path == path).then_some(!self.needed_by.is_empty())
    }

    /// Whether the entry is directly in the value of the file's top-level key
    /// `key`.
    pub(crate) fn is_in_object(&self, key: &str) -> bool {
        self.path == [key]
    }

    /// Whether the entry is the file's top-level member `key`, or is in the
    /// member's value, at any depth.
    pub(crate) fn is_in_member(&self, key: &str) -> bool {
        match (self.path.first(), &self.by) {
            (Some(first), _) => first == key,
            (None, Finder::Key(member) | Finder::Rule(member)) => member == key,
            (None, _) => false,
        }
    }

    /// The file's top-level key whose value has the content that needs the
    /// entry, or, when no other content needs it, the entry itself. `None` for
    /// an entry that is a top-level member of the file, and that no other
    /// content needs.
    pub(crate) fn top_key(&self) -> Option<&str> {
        let key = self.needed_by.first().or(self.path.first());
        key.map(String::as_str)
    }

    /// The recorded form of what `op` writes.
    pub(crate) fn of(op: &MergeOp) -> Self {
        let by = match &op.0 {
            Op::ArrayEntry { .. } => Finder::Hash,
            Op::ObjectMember { key, .. } => Finder::Key(key.clone()),
            Op::Rule(rule) => match rule.containers().first() {
                Some(In::Object) => Finder::Rule(rule.pattern.clone()),
                _ => Finder::Hash,
            },
            Op::OwnedEntries { field, owned, .. } => Finder::Owned {
                field: field.clone(),
                owned: owned.clone(),
                entries: None,
            },
            Op::GroupEntries {
                field,
                owned,
                entries,
                ..
            } => Finder::Owned {
                field: field.clone(),
                owned: owned.clone(),
                entries: Some(entries.clone()),
            },
        };
        Entry {
            path: op.path().to_vec(),
            by,
            hash: digest(op.value()).to_string(),
            needed_by: op.needed_by().to_vec(),
            found: false,
        }
    }

    /// The recorded form of `rule` in the container `within`, or `None` when
    /// the rule can't be in that container.
    pub(crate) fn of_rule(rule: &Rule, within: In) -> Option<Self> {
        let (path, value) = rule.entry_in(within)?;
        Some(Entry {
            path,
            by: match within {
                In::Object => Finder::Rule(rule.pattern.clone()),
                In::Array => Finder::Hash,
            },
            hash: digest(&value).to_string(),
            needed_by: Vec::new(),
            found: false,
        })
    }

    /// The recorded forms of what `op` can write: one for each container that
    /// an ordered rule can be in, and a single one for any other op.
    pub(crate) fn all_of(op: &MergeOp) -> Vec<Self> {
        let Some(rule) = op.as_rule() else {
            return vec![Entry::of(op)];
        };
        let containers = rule.containers().into_iter();
        containers
            .filter_map(|at| Entry::of_rule(rule, at))
            .collect()
    }

    /// The entry, with the hash of `value` as its recorded hash.
    pub(crate) fn with(self, value: &Value) -> Self {
        Entry {
            hash: digest(value).to_string(),
            ..self
        }
    }

    /// The entry in the record's form.
    fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("path".into(), json!(self.path));
        match &self.by {
            Finder::Hash => {}
            Finder::Key(key) => {
                out.insert("key".into(), json!(key));
            }
            Finder::Rule(key) => {
                out.insert("key".into(), json!(key));
                out.insert("rule".into(), json!(true));
            }
            Finder::Owned {
                field,
                owned,
                entries,
            } => {
                if let Some(entries) = entries {
                    out.insert("entries".into(), json!(entries));
                }
                out.insert("field".into(), json!(field));
                out.insert("owned".into(), match_value(owned));
            }
        }
        if !self.needed_by.is_empty() {
            out.insert("neededBy".into(), json!(self.needed_by));
        }
        out.insert("hash".into(), json!(self.hash));
        if self.found {
            out.insert("found".into(), json!(true));
        }
        Value::Object(out)
    }

    /// The entry from `value`, its form in the record, or `None` when `value`
    /// has another form.
    fn from_value(value: &Value) -> Option<Self> {
        let text = |key: &str| match value.get(key) {
            None => Some(None),
            Some(v) => v.as_str().map(|s| Some(s.to_string())),
        };
        let keys = |v: &Value| {
            let keys = v.as_array()?.iter();
            keys.map(|k| k.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
        };
        let by = match (text("key")?, text("field")?, value.get("owned")) {
            (None, None, None) => Finder::Hash,
            (Some(key), None, None) => match value.get("rule").and_then(Value::as_bool) {
                Some(true) => Finder::Rule(key),
                _ => Finder::Key(key),
            },
            (None, Some(field), Some(owned)) => Finder::Owned {
                field,
                owned: match_of(owned)?,
                entries: text("entries")?,
            },
            _ => return None,
        };
        Some(Entry {
            path: keys(value.get("path")?)?,
            by,
            hash: text("hash")??,
            needed_by: value.get("neededBy").map_or(Some(Vec::new()), keys)?,
            found: value.get("found").and_then(Value::as_bool).unwrap_or(false),
        })
    }

    /// `entries` as the JSON array of the record.
    pub(crate) fn list_value(entries: &[Entry]) -> Value {
        Value::Array(entries.iter().map(Entry::to_value).collect())
    }

    /// The entries of the record's JSON array `value`, or `None` when one of
    /// them has another form.
    pub(crate) fn list_of(value: &Value) -> Option<Vec<Entry>> {
        value.as_array()?.iter().map(Entry::from_value).collect()
    }

    /// Whether both entries are at the same place in a file: the same member
    /// of an object, the same entry of an array, or the tool's entries of
    /// the same array, even when the two matches differ.
    pub(crate) fn same_place(&self, other: &Entry) -> bool {
        self.path == other.path
            && match (&self.by, &other.by) {
                (Finder::Hash, Finder::Hash) => self.hash == other.hash,
                (Finder::Key(a) | Finder::Rule(a), Finder::Key(b) | Finder::Rule(b)) => a == b,
                (
                    Finder::Owned {
                        field: f,
                        entries: e,
                        ..
                    },
                    Finder::Owned {
                        field: g,
                        entries: h,
                        ..
                    },
                ) => f == g && e == h,
                _ => false,
            }
    }

    /// Whether both entries are in the same container.
    pub(crate) fn is_beside(&self, other: &Entry) -> bool {
        self.path == other.path
    }

    /// Whether nothing but its value identifies the entry, as for one entry
    /// of an array.
    pub(crate) fn by_value(&self) -> bool {
        self.by == Finder::Hash
    }

    /// The container of the entry when it is an ordered rule.
    pub(crate) fn rule_container(&self) -> In {
        if self.by_value() {
            In::Array
        } else {
            In::Object
        }
    }

    /// Whether the entry denies a command: an entry of an array `deny`, or a
    /// rule with the effect `deny` in an object of ordered rules. Gives `false`
    /// for each entry of an array of ordered rules, because the record has only
    /// a hash of such an entry.
    pub(crate) fn is_denied(&self) -> bool {
        const DENY: &str = Effect::Deny.as_str();
        match self.by {
            Finder::Hash => self.path.last().is_some_and(|key| key == DENY),
            Finder::Rule(_) => self.matches(&DENY.into()),
            _ => false,
        }
    }

    /// Whether a match finds the entry. Such an entry belongs to the tool,
    /// even when someone else wrote it.
    pub(crate) fn is_owned(&self) -> bool {
        matches!(self.by, Finder::Owned { .. })
    }

    /// Whether the match that finds the entry, or one of the matches in it,
    /// finds the dispatch hooks of an integration, whatever its adapter is.
    pub(crate) fn is_dispatch(&self) -> bool {
        let Finder::Owned { owned, .. } = &self.by else {
            return false;
        };
        let mut all = leaves(owned).into_iter();
        all.any(|m| matches!(m, EntryMatch::Prefix(p) if p.ends_with(DISPATCH)))
    }

    /// Whether `other` is an entry at the same place with the same value.
    pub(crate) fn is_equal(&self, other: &Entry) -> bool {
        self.same_place(other) && self.has_value_of(other)
    }

    /// Whether both entries have the same recorded hash.
    pub(crate) fn has_value_of(&self, other: &Entry) -> bool {
        self.hash == other.hash
    }

    /// Whether `value` has the recorded hash of the entry's value.
    pub(crate) fn matches(&self, value: &Value) -> bool {
        meaning::vouch(&self.hash, &digest(value), None) == Vouch::Holds
    }

    /// The entry's value in `doc`, or `None` when it isn't there.
    pub(crate) fn find(&self, doc: &Doc) -> Option<Value> {
        if self.by_value() {
            return doc
                .array(&self.path)?
                .iter()
                .find(|v| self.matches(v))
                .cloned();
        }
        let found = doc.extract(&self.finder()).ok().flatten()?;
        let is_rule = matches!(self.by, Finder::Rule(_));
        // A rule with another effect isn't the recorded one.
        (!is_rule || self.matches(&found)).then_some(found)
    }

    /// An operation that finds the entry, which must not be one that is found
    /// by its value.
    fn finder(&self) -> MergeOp {
        match &self.by {
            Finder::Rule(key) => MergeOp::object_member(self.path.clone(), key, Value::Null),
            _ => self.removal(&Value::Null),
        }
    }

    /// An operation that [`render_unmerge`](super::render_unmerge) can use to
    /// remove the entry from its file. `value` is the entry's value as found
    /// there.
    pub(crate) fn removal(&self, value: &Value) -> MergeOp {
        let path = self.path.clone();
        match &self.by {
            Finder::Hash if !self.needed_by.is_empty() => {
                MergeOp::default_entry(path, value.clone())
            }
            Finder::Hash => MergeOp::array_entry(path, value.clone()),
            Finder::Key(key) if !self.needed_by.is_empty() => {
                MergeOp::file_member(key, value.clone(), self.needed_by.clone())
            }
            Finder::Key(key) => MergeOp::object_member(path, key, value.clone()),
            Finder::Rule(key) => MergeOp::exact_member(path, key, value.clone()),
            Finder::Owned {
                field,
                owned,
                entries: None,
            } => MergeOp::owned_entries(path, field, owned.clone(), Vec::new()),
            Finder::Owned {
                field,
                owned,
                entries: Some(entries),
            } => MergeOp::group_entries(path, entries, field, owned.clone(), Vec::new()),
        }
    }

    /// `op`, which is at the same place as this entry, with a match that also
    /// finds what this entry's match finds. An event's match changes with
    /// the hooks that the tool declares, so the match of `op` alone might
    /// not find the tool's older entries.
    pub(crate) fn widen(&self, op: &MergeOp) -> MergeOp {
        let mut out = op.clone();
        if let (
            Finder::Owned { owned: ours, .. },
            Op::OwnedEntries { owned, .. } | Op::GroupEntries { owned, .. },
        ) = (&self.by, &mut out.0)
        {
            *owned = EntryMatch::any_of(leaves(owned).into_iter().chain(leaves(ours)));
        }
        out
    }

    /// `op` with a wider match, as [`widen`](Entry::widen) gives it, but only
    /// with those of this entry's matches that one of `declared` also has at
    /// the same place. `declared` are operations for the same file.
    pub(crate) fn widen_within(&self, op: &MergeOp, declared: &[&MergeOp]) -> MergeOp {
        let known: Vec<Entry> = declared
            .iter()
            .flat_map(|op| Entry::of(op).single_matches())
            .collect();
        let is_known = |one: &Entry| known.iter().any(|k| k.path == one.path && k.by == one.by);
        let ours = self.single_matches().into_iter().filter(is_known);
        ours.fold(op.clone(), |op, one| one.widen(&op))
    }

    /// A copy of the entry for each of its single matches, with only that
    /// match. Empty when the entry has no match.
    pub(crate) fn single_matches(&self) -> Vec<Entry> {
        let Finder::Owned {
            field,
            owned,
            entries,
        } = &self.by
        else {
            return Vec::new();
        };
        let with = |owned| Entry {
            by: Finder::Owned {
                field: field.clone(),
                owned,
                entries: entries.clone(),
            },
            ..self.clone()
        };
        leaves(owned).into_iter().map(with).collect()
    }

    /// What the match says of each entry that it finds, such as
    /// ``its `command` starts with `mytool ` ``. `None` when the entry has no
    /// match.
    pub(crate) fn describe_match(&self) -> Option<String> {
        let Finder::Owned { field, owned, .. } = &self.by else {
            return None;
        };
        Some(format!("its `{field}` {}", phrase(owned)))
    }

    /// Where the entry is in its file, such as `mcpServers.tool`.
    pub(crate) fn place(&self) -> String {
        let key = match &self.by {
            Finder::Key(key) | Finder::Rule(key) => Some(key),
            _ => None,
        };
        let path: Vec<&str> = self.path.iter().chain(key).map(String::as_str).collect();
        path.join(".")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(owner: &str, command: &str) -> MergeOp {
        MergeOp::group_entries(
            ["hooks", "Stop"],
            "hooks",
            "command",
            EntryMatch::Prefix(owner.into()),
            vec![json!({ "hooks": [{ "command": command }] })],
        )
    }

    fn ops() -> Vec<MergeOp> {
        vec![
            MergeOp::array_entry(["permissions", "allow"], "Bash(t *)"),
            MergeOp::object_member(["mcpServers"], "t", json!({ "env": { "KEY": "s3cret" } })),
            MergeOp::owned_entries(
                ["hooks", "stop"],
                "command",
                EntryMatch::any_of([
                    EntryMatch::Prefix("t ".into()),
                    EntryMatch::Contains("/t ".into()),
                ]),
                vec![json!({ "command": "t stop" })],
            ),
            group("t hook ", "t hook stop"),
            MergeOp::file_member("version", 1, ["hooks"]),
            MergeOp::default_entry(["context", "fileName"], "G.md"),
        ]
    }

    #[test]
    fn entries_read_back_and_contain_no_value() {
        let mut entries: Vec<Entry> = ops().iter().map(Entry::of).collect();
        entries[0].found = true;
        let value = Entry::list_value(&entries);
        assert_eq!(Entry::list_of(&value).unwrap(), entries);
        let text = value.to_string();
        assert!(
            !text.contains("s3cret") && !text.contains("Bash("),
            "{text}"
        );
        for bad in [
            json!({}),
            json!([{}]),
            json!([{ "path": ["a"] }]),
            json!([{ "path": [1], "hash": "x" }]),
            json!([{ "path": ["a"], "hash": "x", "field": "f" }]),
            json!([{ "path": ["a"], "hash": "x", "field": "f", "owned": { "regex": "x" } }]),
            json!([{ "path": ["a"], "hash": 1, "key": "k" }]),
            json!([{ "path": [], "hash": "x", "key": "k", "neededBy": "hooks" }]),
        ] {
            assert_eq!(Entry::list_of(&bad), None, "{bad}");
        }
    }

    #[test]
    fn an_entry_is_found_again_and_removed() {
        let text = super::super::render_merge("a.json", None, &ops())
            .unwrap()
            .unwrap();
        let doc = Doc::parse("a.json", &text).unwrap();
        let mut removals = Vec::new();
        for op in ops() {
            let entry = Entry::of(&op);
            let value = entry.find(&doc).unwrap();
            assert_eq!(&value, op.value());
            assert!(entry.matches(&value), "{entry:?}");
            removals.push(entry.removal(&value));
        }
        let out = super::super::render_unmerge("a.json", &text, &removals).unwrap();
        assert_eq!(out.as_deref(), Some("{}\n"));
        // Another value of a member or of a hook event is found, but doesn't
        // match, and another entry of an array isn't found.
        let other = Doc::parse(
            "a.json",
            r#"{"permissions":{"allow":["Bash(x *)"]},"mcpServers":{"t":1},"hooks":{"Stop":[{"hooks":[{"command":"t hook x"}]}]}}"#,
        )
        .unwrap();
        let found: Vec<Option<bool>> = ops()
            .iter()
            .map(|op| {
                Entry::of(op)
                    .find(&other)
                    .map(|v| Entry::of(op).matches(&v))
            })
            .collect();
        assert_eq!(found, [None, Some(false), None, Some(false), None, None]);
    }

    #[test]
    fn a_changed_match_still_finds_the_same_event() {
        let old = Entry::of(&group("old ", "old x"));
        let new = group("new ", "new x");
        assert!(old.same_place(&Entry::of(&new)));
        let doc = Doc::parse(
            "a.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"command":"old x"}]}]}}"#,
        )
        .unwrap();
        assert_eq!(doc.extract(&new).unwrap(), None);
        assert!(doc.extract(&old.widen(&new)).unwrap().is_some());
        assert!(!old.same_place(&Entry::of(&ops()[2])));
        assert_eq!(old.place(), "hooks.Stop");
        assert_eq!(Entry::of(&ops()[1]).place(), "mcpServers.t");
    }
}
