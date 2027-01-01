//! The writer of text spans of the JSON merge. A [`Draft`] is the text of a
//! file under edit. Each edit rewrites only the text of the entries that it
//! adds, changes, moves, or takes out, with the commas and the whitespace
//! beside them. jsonc-parser's syntax tree gives the span of each entry, and
//! the module `jsonc` gives the span of each comment.
//!
//! A comment that starts after an entry, on the line on which the entry ends,
//! belongs to the entry. An edit that moves the entry or takes it out does the
//! same with the comment. Every other comment outside the entry stays.
//!
//! The module doesn't write the file from its parsed value, because that would
//! lay out the user's lines again. It doesn't edit through the concrete syntax
//! tree of jsonc-parser 0.34 either, because an insertion there lays out a
//! one-line object again, and indents an item between two others wrongly.

use std::ops::Range;

use jsonc_parser::{CollectOptions, ParseOptions, ast, common::Ranged, parse_to_ast};
use serde_json::Value;

use super::json::{indent_of, json_text, parse_json};
use crate::{
    Error, Result,
    jsonc::{self, Comment},
};

/// The span of a value in the file and, for an object or an array, its
/// entries in order.
#[derive(Debug)]
struct Node {
    start: usize,
    end: usize,
    entries: Vec<Slot>,
}

/// One member of an object, or one item of an array.
#[derive(Debug)]
struct Slot {
    /// The start of the member's key, or of the item.
    start: usize,
    value: Node,
}

/// What is between an entry and the next one, or the closing bracket.
struct Gap {
    comma: Option<usize>,
    /// The end of the last comment that belongs to the entry, or else of the
    /// entry.
    own: usize,
    /// The start of the first comment that doesn't belong to the entry.
    other: Option<usize>,
    /// The end of the last comment or of the comma, whichever is later, or
    /// else of the entry.
    last: usize,
    /// Whether a `//` comment ends at `last`.
    line: bool,
}

/// The comments that belong to an entry, with the whitespace before each.
pub(super) struct Own {
    text: String,
    /// Whether the last of them is a `//` comment.
    line: bool,
}

/// A new entry: its key, for a member of an object, and its value.
pub(super) type New = (Option<String>, Value);

/// The place of a value: the index of the entry to take at each depth, from
/// the top-level object.
pub(super) type Place = Vec<usize>;

/// The text of a JSON file under edit. Each edit reads the changed text
/// again, so a place is valid until an edit changes an object or an array that
/// contains the value there.
#[derive(Debug)]
pub(super) struct Draft<'a> {
    file: &'a str,
    /// The byte order mark at the start of the file, or an empty string. `text`
    /// doesn't contain it, so that it moves no span, and [`Draft::finish`] puts it
    /// back.
    mark: &'static str,
    text: String,
    /// The file's indent for one level, for the lines inside a new value, and
    /// for a new entry when no entry beside it starts a line.
    unit: String,
    /// The file's line ending, for the lines added by an edit.
    eol: &'static str,
    /// The value of the file before the first edit.
    before: Value,
    value: Value,
    root: Node,
    comments: Vec<Comment>,
    /// Whether the file has both a comment and a duplicate key. The duplicate
    /// key means that the file can only be written whole, which would lose the
    /// comment.
    locked: bool,
}

impl<'a> Draft<'a> {
    /// The draft of `text`, the text of the file `file`, or the refusal of a
    /// text that [`parse_json`] refuses. In a file with a duplicate key, the
    /// entries of the text don't match those of the value. The draft of such a
    /// file therefore starts from the value, written whole in the file's own
    /// indent and line endings.
    pub(super) fn open(file: &'a str, text: &str) -> Result<Self> {
        let (mark, text) = jsonc::split_mark(text);
        let value = parse_json(file, text)?;
        let plain = jsonc::plain(text);
        let unit = indent_of(text, &plain.text);
        let mut draft = Draft {
            file,
            mark,
            text: text.to_string(),
            unit,
            eol: if text.contains("\r\n") { "\r\n" } else { "\n" },
            before: value.clone(),
            value,
            root: Node {
                start: 0,
                end: 0,
                entries: Vec::new(),
            },
            comments: plain.comments,
            locked: false,
        };
        if let Some(root) = tree(&plain.text, &draft.value) {
            draft.root = root;
        } else {
            draft.locked = !draft.comments.is_empty();
            let whole = json_text(&draft.value, &draft.unit, text.ends_with('\n'));
            draft.text = whole.replace('\n', draft.eol);
            draft.read()?;
            // A long decimal can change when it is written and read again.
            draft.before = draft.value.clone();
        }
        Ok(draft)
    }

    /// The text after the edits, or `None` when they change neither the file's
    /// value nor the order of its members. A change to a file with both a
    /// comment and a duplicate key gives a refusal, because the write would
    /// lose the comment.
    pub(super) fn finish(self) -> Result<Option<String>> {
        // Two objects whose members differ only in their order are equal, but
        // their texts aren't.
        let written = |value: &Value| value.to_string();
        if written(&self.value) == written(&self.before) {
            return Ok(None);
        }
        if self.locked {
            return Err(Error::file(
                self.file,
                "has both a comment and an object with a duplicate key, so a change would lose \
                 the comment; remove the duplicate key",
            ));
        }
        Ok(Some(format!("{}{}", self.mark, self.text)))
    }

    /// The name of the file, as a refusal shows it.
    pub(super) fn file(&self) -> &'a str {
        self.file
    }

    /// Makes each later edit use the indent for one level and the line ending
    /// of `other` for the lines that it adds.
    pub(super) fn lay_out_as(&mut self, other: &Draft) {
        self.unit.clone_from(&other.unit);
        self.eol = other.eol;
    }

    /// The byte order mark at the start of the file, or an empty string.
    pub(super) fn mark(&self) -> &'static str {
        self.mark
    }

    /// The file's line ending.
    pub(super) fn eol(&self) -> &'static str {
        self.eol
    }

    /// The file's value, with the edits.
    pub(super) fn value(&self) -> &Value {
        &self.value
    }

    /// The value at `place`.
    pub(super) fn at(&self, place: &[usize]) -> &Value {
        place.iter().fold(&self.value, |v, &i| match v {
            Value::Array(items) => &items[i],
            Value::Object(members) => members.values().nth(i).expect("a place in the file"),
            _ => unreachable!("a place in the file"),
        })
    }

    /// Whether the file has a comment.
    pub(super) fn has_comments(&self) -> bool {
        !self.comments.is_empty()
    }

    /// Whether the entry at `place`, which isn't the top level, has a comment
    /// inside it, or a comment after it that belongs to it. The comments of the
    /// entries `except` of the container at `inner` don't count.
    pub(super) fn holds_comment(&self, place: &[usize], inner: &[usize], except: &[usize]) -> bool {
        let except: Vec<Range<usize>> = except.iter().map(|&i| self.extent(inner, i)).collect();
        let (last, container) = place.split_last().expect("an entry");
        let all = self.extent(container, *last);
        self.comments_in(all)
            .iter()
            .any(|c| !except.iter().any(|e| e.contains(&c.start)))
    }

    /// The span of the entry `i` of the container at `place`, with the
    /// comments that belong to it.
    fn extent(&self, place: &[usize], i: usize) -> Range<usize> {
        let node = self.node(place);
        node.entries[i].start..self.gap(node, i).own
    }

    fn node(&self, place: &[usize]) -> &Node {
        place
            .iter()
            .fold(&self.root, |node, &i| &node.entries[i].value)
    }

    /// The comments that start in `span`.
    fn comments_in(&self, span: Range<usize>) -> &[Comment] {
        let from = self.comments.partition_point(|c| c.start < span.start);
        let to = self.comments.partition_point(|c| c.start < span.end);
        &self.comments[from..to.max(from)]
    }

    /// What follows the entry `i` of `node`.
    fn gap(&self, node: &Node, i: usize) -> Gap {
        let end = node.entries[i].value.end;
        let limit = node.entries.get(i + 1).map_or(node.end - 1, |s| s.start);
        let comments = self.comments_in(end..limit);
        let owned = comments
            .iter()
            .take_while(|c| !has_break(&self.text[end..c.start]))
            .count();
        // The loop looks for the comma only between the comments, because a
        // comment can contain one.
        let mut from = end;
        let mut comma = None;
        for (to, next) in comments
            .iter()
            .map(|c| (c.start, c.end))
            .chain([(limit, limit)])
        {
            comma = comma.or_else(|| Some(from + self.text[from..to].find(',')?));
            from = next;
        }
        let last = comments
            .last()
            .filter(|c| comma.is_none_or(|at| at < c.end));
        Gap {
            comma,
            own: owned.checked_sub(1).map_or(end, |n| comments[n].end),
            other: comments.get(owned).map(|c| c.start),
            last: last.map_or_else(|| comma.map_or(end, |at| at + 1), |c| c.end),
            line: last.is_some_and(|c| c.line),
        }
    }

    /// Makes the value at `place` equal to `new`. An entry that is in both
    /// values stays where it is, so that the edit writes only the text that
    /// changes.
    pub(super) fn set(&mut self, place: &[usize], new: &Value) -> Result<()> {
        let old = self.at(place);
        if old == new {
            return Ok(());
        }
        match (old, new) {
            (Value::Object(o), Value::Object(n)) if o.keys().any(|k| n.contains_key(k)) => {
                let old: Vec<String> = o.keys().cloned().collect();
                for (i, value) in old
                    .iter()
                    .enumerate()
                    .filter_map(|(i, k)| Some((i, n.get(k)?)))
                {
                    self.set(&child(place, i), value)?;
                }
                let gone: Vec<usize> = (0..old.len())
                    .filter(|&i| !n.contains_key(&old[i]))
                    .collect();
                self.remove(place, &gone)?;
                for (at, (key, value)) in n.iter().enumerate() {
                    if !old.contains(key) {
                        self.insert(place, at, &[(Some(key.clone()), value.clone())])?;
                    }
                }
                Ok(())
            }
            (Value::Array(o), Value::Array(n)) if !o.is_empty() && !n.is_empty() => {
                self.set_items(place, 0..o.len(), Vec::new(), n)
            }
            _ => {
                let node = self.node(place);
                let text = if node.entries.is_empty() || self.is_multiline(node) {
                    self.pretty(new, line_indent(&self.text, node.start))
                } else {
                    compact(new)
                };
                let span = node.start..node.end;
                self.edit(vec![(span, text)])
            }
        }
    }

    /// Replaces the items `run` of the array at `place` with the items `new`,
    /// and takes out the items `gone`, which come after `run`. An item of `run`
    /// that is also in `new` stays. Each other item of `run` is changed into
    /// the new item at its place, or taken out when there's none.
    pub(super) fn set_items(
        &mut self,
        place: &[usize],
        run: Range<usize>,
        mut gone: Vec<usize>,
        new: &[Value],
    ) -> Result<()> {
        let old: Vec<Value> = run
            .clone()
            .map(|i| self.at(&child(place, i)).clone())
            .collect();
        let mut added: Vec<Range<usize>> = Vec::new();
        let (mut i, mut j) = (0, 0);
        for (same, at) in common(&old, new)
            .into_iter()
            .chain([(old.len(), new.len())])
        {
            while i < same && j < at {
                self.set(&child(place, run.start + i), &new[j])?;
                i += 1;
                j += 1;
            }
            gone.extend((i..same).map(|i| run.start + i));
            added.push(j..at);
            (i, j) = (same + 1, at + 1);
        }
        self.remove(place, &gone)?;
        for items in added {
            let at = run.start + items.start;
            let items: Vec<New> = new[items].iter().map(|v| (None, v.clone())).collect();
            self.insert(place, at, &items)?;
        }
        Ok(())
    }

    /// Takes the entries `gone` out of the container at `place`, each with its
    /// comma and the comments that belong to it. The last entry that stays has
    /// a trailing comma only if the last entry had one.
    pub(super) fn remove(&mut self, place: &[usize], gone: &[usize]) -> Result<()> {
        if gone.is_empty() {
            return Ok(());
        }
        let node = self.node(place);
        let entries = &node.entries;
        let gaps: Vec<Gap> = (0..entries.len()).map(|i| self.gap(node, i)).collect();
        let close = node.end - 1;
        let mut edits = Vec::new();
        let trailing = gaps.last().is_some_and(|g| g.comma.is_some());
        let kept = (0..entries.len()).rev().find(|i| !gone.contains(i));
        if let Some(i) = kept.filter(|&i| i + 1 < entries.len() && !trailing)
            && let Some(comma) = gaps[i].comma
        {
            let end = entries[i].value.end;
            // The line break before a comma stays when a comment of the user
            // follows the comma, because the comment would otherwise move to
            // the line of the entry, and belong to it.
            let follows = |&c: &usize| c > comma && !has_break(&self.text[comma..c]);
            let from = if !self.comments_in(end..comma).is_empty()
                || (has_break(&self.text[end..comma])
                    && gaps[i].other.as_ref().is_some_and(follows))
            {
                comma
            } else {
                end
            };
            edits.push((from..comma + 1, String::new()));
        }
        let mut i = 0;
        while i < entries.len() {
            if !gone.contains(&i) {
                i += 1;
                continue;
            }
            // One edit takes out the adjacent entries that have no comment of
            // the user between them.
            let first = i;
            while gaps[i].other.is_none() && i + 1 < entries.len() && gone.contains(&(i + 1)) {
                i += 1;
            }
            let gap = &gaps[i];
            let start = entries[first].start;
            // Where the text before the entries ends, and whether it ends with
            // a `//` comment or with the opening bracket.
            let (before, line, opening) = if let Some(i) = first.checked_sub(1) {
                (gaps[i].last, gaps[i].line, false)
            } else {
                match self.comments_in(node.start..start).last() {
                    Some(c) => (c.end, c.line, false),
                    None => (node.start + 1, false, true),
                }
            };
            let mut end = gap.own;
            match gap.comma {
                Some(comma) if gap.other.is_some_and(|c| c < comma) => {
                    edits.push((comma..comma + 1, String::new()));
                }
                Some(comma) => end = end.max(comma + 1),
                None => {}
            }
            edits.push(if let Some(other) = gap.other {
                // The comment stays below the line of the entry before it. On
                // that line, it would belong to that entry.
                if has_break(&self.text[end..other]) {
                    (before..end, String::new())
                } else {
                    let indent = line_indent(&self.text, start);
                    (before..other, format!("{}{indent}", self.eol))
                }
            } else if let Some(next) = entries.get(i + 1) {
                (start..next.start, String::new())
            } else if opening {
                (before..close, String::new())
            } else if line && !has_break(&self.text[end..close]) {
                (start..close, String::new())
            } else {
                (before..end, String::new())
            });
            i += 1;
        }
        self.edit(edits)
    }

    /// Adds `new` to the container at `place` before the entry `at`, or at its
    /// end, in the layout of its entries. The new entries come after the
    /// comments on the line of the entry before them.
    pub(super) fn insert(&mut self, place: &[usize], at: usize, new: &[New]) -> Result<()> {
        if new.is_empty() {
            return Ok(());
        }
        let node = self.node(place);
        let multiline = self.is_multiline(node);
        let indent = self.indent_in(node);
        let new: Vec<String> = new
            .iter()
            .map(|(key, value)| {
                let value = if multiline {
                    self.pretty(value, &indent)
                } else {
                    compact(value)
                };
                key.as_ref().map_or(value.clone(), |key| {
                    format!("{}: {value}", Value::String(key.clone()))
                })
            })
            .collect();
        self.insert_text(place, at, &new)
    }

    /// Replaces the text of the value at `place` with the text of the value at
    /// `other_place` of `other`, including the comments and the layout inside
    /// that value.
    pub(super) fn copy(
        &mut self,
        place: &[usize],
        other: &Draft<'_>,
        other_place: &[usize],
    ) -> Result<()> {
        let node = other.node(other_place);
        let text = other.text[node.start..node.end].to_string();
        let node = self.node(place);
        self.edit(vec![(node.start..node.end, text)])
    }

    /// Adds the entries whose texts are `new`, as [`Draft::insert`] does.
    fn insert_text(&mut self, place: &[usize], at: usize, new: &[String]) -> Result<()> {
        let node = self.node(place);
        let entries = &node.entries;
        let outer = line_indent(&self.text, node.start);
        let multiline = self.is_multiline(node);
        let line = format!("{}{}", self.eol, self.indent_in(node));
        // In an empty container, each new entry goes on a separate line.
        if entries.is_empty() {
            let close = node.end - 1;
            let last = self.comments_in(node.start..close).last();
            let from = last.map_or(node.start + 1, |c| c.end);
            let body = format!("{line}{}", new.join(&format!(",{line}")));
            return self.edit(vec![
                if last.is_some() && has_break(&self.text[from..close]) {
                    (from..from, body)
                } else {
                    (from..close, format!("{body}{}{outer}", self.eol))
                },
            ]);
        }
        let separator = entries
            .windows(2)
            .map(|pair| &self.text[pair[0].value.end..pair[1].start])
            .find(|between| between.trim() == ",")
            .map_or_else(
                || {
                    if multiline {
                        format!(",{line}")
                    } else {
                        ", ".to_string()
                    }
                },
                str::to_string,
            );
        let Some(before) = at.checked_sub(1) else {
            let start = entries[0].start;
            // The new entries go before the comments on the lines above the
            // first entry, because those comments can be about that entry.
            let mut to = node.start + 1;
            for c in self.comments_in(to..start) {
                if has_break(&self.text[to..c.start]) {
                    let text = format!("{line}{},", new.join(&format!(",{line}")));
                    return self.edit(vec![(to..to, text)]);
                }
                to = c.end;
            }
            let text = format!("{}{separator}", new.join(&separator));
            return self.edit(vec![(start..start, text)]);
        };
        let end = entries[before].value.end;
        let gap = self.gap(node, before);
        let comma = gap.comma;
        // A comma at the start of the next entry's line stays there, so the new
        // entries go before it, each with a comma at the start of a line.
        let leads = |comma| {
            let between: &str = self.text.get(gap.own..comma).unwrap_or_default();
            at < entries.len() && has_break(between) && between.trim().is_empty()
        };
        if comma.is_some_and(leads) {
            let text = format!("{line}, {}", new.join(&format!("{line}, ")));
            return self.edit(vec![(gap.own..gap.own, text)]);
        }
        // The new entries go after the comma, or else after the entry, and
        // after each comment that follows on the same line.
        let mut to = comma.map_or(end, |comma| comma + 1);
        let limit = entries.get(at).map_or(node.end - 1, |next| next.start);
        for c in self.comments_in(to..limit) {
            if has_break(&self.text[to..c.start]) {
                break;
            }
            to = c.end;
        }
        let Some(last) = self.comments_in(end..to).last() else {
            let text = format!("{separator}{}", new.join(&separator));
            return self.edit(vec![(end..end, text)]);
        };
        let mut lead = separator.replacen(',', "", 1);
        if last.line && last.end == to && !has_break(&lead) {
            lead = line;
        }
        let mut text = format!("{lead}{}", new.join(&format!(",{lead}")));
        let mut edits = Vec::new();
        if comma.is_some() {
            text.push(',');
        } else {
            edits.push((end..end, ",".to_string()));
        }
        edits.push((to..to, text));
        self.edit(edits)
    }

    /// Moves the entry `at` of the container at `place` to the index `to`, with
    /// the comments that belong to the entry. `to` counts the entries without
    /// the moved one.
    pub(super) fn move_to(&mut self, place: &[usize], at: usize, to: usize) -> Result<()> {
        let slot = &self.node(place).entries[at];
        let entry = self.text[slot.start..slot.value.end].to_string();
        let own = self.own_comments(place, at);
        self.remove(place, &[at])?;
        self.insert_text(place, to, &[entry])?;
        self.put_comments(place, to, own)
    }

    /// The comments that belong to the entry `at` of the container at `place`.
    pub(super) fn own_comments(&self, place: &[usize], at: usize) -> Own {
        let node = self.node(place);
        let end = node.entries[at].value.end;
        let gap = self.gap(node, at);
        let mut text = self.text[end..gap.own].to_string();
        if let Some(comma) = gap.comma.filter(|&comma| comma < gap.own) {
            text.remove(comma - end);
        }
        let last = self.comments_in(end..gap.own).last();
        let line = last.is_some_and(|c| c.line);
        Own { text, line }
    }

    /// Puts `own`, the comments that belonged to an entry before a move, on the
    /// line of the entry `at` of the container at `place`.
    pub(super) fn put_comments(&mut self, place: &[usize], at: usize, own: Own) -> Result<()> {
        let Own { mut text, line } = own;
        if text.is_empty() {
            return Ok(());
        }
        let node = self.node(place);
        let end = node.entries[at].value.end;
        // The entry's comments go after the comma, unless the comma is at the
        // start of the next line.
        let follows = |&comma: &usize| !has_break(&self.text[end..comma]);
        let comma = self.gap(node, at).comma.filter(follows);
        let to = comma.map_or(end, |comma| comma + 1);
        let (limit, indent) = match node.entries.get(at + 1) {
            Some(next) => (next.start, self.indent_in(node)),
            None => (
                node.end - 1,
                line_indent(&self.text, node.start).to_string(),
            ),
        };
        if line && !has_break(&self.text[to..limit]) {
            let rest = &self.text[to..];
            let spaces = rest.len() - rest.trim_start_matches([' ', '\t']).len();
            text = format!("{text}{}{indent}", self.eol);
            return self.edit(vec![(to..to + spaces, text)]);
        }
        self.edit(vec![(to..to, text)])
    }

    /// Replaces each span with its new text, and reads the text again. The
    /// spans don't overlap.
    fn edit(&mut self, mut edits: Vec<(Range<usize>, String)>) -> Result<()> {
        // The loop replaces the last span first, so that no replacement moves a
        // span that is still to be replaced.
        edits.sort_by_key(|(span, _)| std::cmp::Reverse((span.start, span.end)));
        for (span, with) in edits {
            self.text.replace_range(span, &with);
        }
        self.read()
    }

    /// Reads the value, the entries, and the comments of the text again.
    fn read(&mut self) -> Result<()> {
        let plain = jsonc::plain(&self.text);
        let broken = || Error::Internal(format!("{}: an edit broke the file", self.file));
        self.value = serde_json::from_str(&plain.text).map_err(|_| broken())?;
        self.root = tree(&plain.text, &self.value).ok_or_else(broken)?;
        self.comments = plain.comments;
        Ok(())
    }

    /// Whether the first entry of `node` isn't on the line of the opening
    /// bracket, or `node` has no entry.
    fn is_multiline(&self, node: &Node) -> bool {
        node.entries
            .first()
            .is_none_or(|first| has_break(&self.text[node.start..first.start]))
    }

    /// The indent of an entry of `node` that starts a line.
    fn indent_in(&self, node: &Node) -> String {
        match node.entries.first() {
            Some(first) if self.is_multiline(node) => {
                line_indent(&self.text, first.start).to_string()
            }
            _ => format!("{}{}", line_indent(&self.text, node.start), self.unit),
        }
    }

    /// `value` as pretty JSON. Each line after the first starts with `indent`,
    /// the indent of the line on which the value starts.
    fn pretty(&self, value: &Value, indent: &str) -> String {
        json_text(value, &self.unit, false).replace('\n', &format!("{}{indent}", self.eol))
    }
}

/// The place of the entry `i` of the container at `place`.
pub(super) fn child(place: &[usize], i: usize) -> Place {
    place.iter().copied().chain([i]).collect()
}

/// The spans of the values in `text`, strict JSON whose value is `value`, or
/// `None` when the entries of `text` don't match those of `value`, as in a
/// file with a duplicate key.
fn tree(text: &str, value: &Value) -> Option<Node> {
    let ast = parse_to_ast(text, &CollectOptions::default(), &ParseOptions::default());
    node(&ast.ok()?.value?, value)
}

fn node(ast: &ast::Value<'_>, value: &Value) -> Option<Node> {
    let entries = match (ast, value) {
        (ast::Value::Object(object), Value::Object(members)) => {
            if object.properties.len() != members.len() {
                return None;
            }
            object
                .properties
                .iter()
                .zip(members)
                .map(|(p, (key, value))| {
                    (p.name.as_str() == key).then_some(Slot {
                        start: p.start(),
                        value: node(&p.value, value)?,
                    })
                })
                .collect::<Option<Vec<_>>>()?
        }
        (ast::Value::Array(array), Value::Array(items)) => {
            if array.elements.len() != items.len() {
                return None;
            }
            array
                .elements
                .iter()
                .zip(items)
                .map(|(item, value)| {
                    Some(Slot {
                        start: item.start(),
                        value: node(item, value)?,
                    })
                })
                .collect::<Option<Vec<_>>>()?
        }
        _ => Vec::new(),
    };
    Some(Node {
        start: ast.start(),
        end: ast.end(),
        entries,
    })
}

/// Whether `text` has a line break.
fn has_break(text: &str) -> bool {
    text.contains(['\n', '\r'])
}

/// The leading whitespace of the line that contains byte `at`.
fn line_indent(text: &str, at: usize) -> &str {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line = &text[start..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// The pairs of indexes of a longest common subsequence of `old` and
/// `new`.
fn common(old: &[Value], new: &[Value]) -> Vec<(usize, usize)> {
    let mut len = vec![vec![0usize; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            len[i][j] = if old[i] == new[j] {
                len[i + 1][j + 1] + 1
            } else {
                len[i + 1][j].max(len[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut pairs) = (0, 0, Vec::new());
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if len[i + 1][j] >= len[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

/// `value` on one line, with a space after each `,` and `:`.
fn compact(value: &Value) -> String {
    match value {
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(compact).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(members) => {
            let members: Vec<String> = members
                .iter()
                .map(|(k, v)| format!("{}: {}", Value::String(k.clone()), compact(v)))
                .collect();
            format!("{{{}}}", members.join(", "))
        }
        _ => value.to_string(),
    }
}

#[cfg(test)]
pub(super) mod tests;
