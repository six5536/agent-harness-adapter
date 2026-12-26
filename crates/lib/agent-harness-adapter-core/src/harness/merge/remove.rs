//! The inverse of a merge (`KIT-22_AC-1`): the removal of the tool's entries
//! from a JSON or TOML file, and then of each container on an operation's
//! path left empty by the removal. The rest of the file, its order, and
//! its style stay, with two exceptions. A JSON file with a duplicate key is
//! written whole in its own indent. In a TOML file, the removal takes out
//! whole lines, with the comments on them, and the blank lines before them,
//! but from an inline table it takes out only the member.
//!
//! In a JSON file, an object or an array with a comment inside it, or after
//! its closing bracket on the same line, isn't empty.

use std::ops::Range;

use serde_json::Value;
use toml_edit::{Item, Key, Table, TableLike};

use super::{
    is_toml,
    json::{get, locate, take_from_groups, tools_entries},
    op::{MergeOp, Op},
    splice::{Draft, child},
    toml::{members, parse_toml, read_toml},
};
use crate::Result;

/// Whether `v` is an empty array or object.
fn is_empty_container(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    }
}

/// Removes what `op` writes from `file`, and then each container on the op's
/// path left empty by the removal.
fn remove_json(file: &mut Draft<'_>, op: &MergeOp) -> Result<()> {
    if let Some(rule) = op.as_rule() {
        let removal = rule.found_in(file.value()).and_then(|at| rule.removal(at));
        return removal.map_or(Ok(()), |removal| remove_json(file, &removal));
    }
    let path = op.path();
    let Some(target) = get(file.value(), path) else {
        return Ok(());
    };
    let items = target.as_array().map_or(&[][..], Vec::as_slice);
    let place = locate(file, path)?;
    match &op.0 {
        Op::ArrayEntry { value, .. } => {
            let gone: Vec<usize> = (0..items.len()).filter(|&i| items[i] == *value).collect();
            file.remove(&place, &gone)?;
        }
        Op::Rule(_) => {}
        Op::ObjectMember {
            key, value, exact, ..
        } => {
            let mut members = target.as_object().into_iter().flatten();
            // sokf-implements: KIT-22_AC-16
            if let Some(at) = members.position(|(k, v)| k == key && (!exact || v == value)) {
                file.remove(&place, &[at])?;
            }
        }
        Op::OwnedEntries { field, owned, .. } => {
            let gone = tools_entries(items, field, owned);
            file.remove(&place, &gone)?;
        }
        // A group that had the tool's entries and is left with none goes, as
        // on install.
        Op::GroupEntries {
            entries,
            field,
            owned,
            ..
        } => {
            let all: Vec<usize> = (0..items.len()).collect();
            take_from_groups(file, &place, (entries, field, owned), &all)?;
        }
    }
    prune_json(file, path)
}

/// Removes each container on `path` left empty by the removal, deepest
/// first.
// sokf-implements: KIT-22_AC-11
pub(super) fn prune_json(file: &mut Draft<'_>, path: &[String]) -> Result<()> {
    for depth in (1..=path.len()).rev() {
        let path = &path[..depth];
        if !get(file.value(), path).is_some_and(is_empty_container) {
            break;
        }
        let place = locate(file, path)?;
        if file.holds_comment(&place, &[], &[]) {
            break;
        }
        if let Some((last, parent)) = place.split_last() {
            file.remove(parent, &[*last])?;
        }
    }
    Ok(())
}

/// Whether the entry at `place` is an object or an array that has a comment
/// and no entry, or whose entries are all such objects and arrays. An empty
/// object or array without a comment gives `false`.
fn has_only_comments(file: &Draft<'_>, place: &[usize]) -> bool {
    let len = match file.at(place) {
        Value::Array(items) => items.len(),
        Value::Object(members) => members.len(),
        _ => return false,
    };
    if len == 0 {
        file.holds_comment(place, &[], &[])
    } else {
        (0..len).all(|i| has_only_comments(file, &child(place, i)))
    }
}

/// `existing` with `ops` taken out. The removal takes out only their text and
/// the text of each container left empty, except in a file with a duplicate
/// key. `None` when nothing changes.
fn render_json_unmerge(existing: &str, ops: &[MergeOp], display: &str) -> Result<Option<String>> {
    let mut file = Draft::open(display, existing)?;
    // A member or an entry that other content needs comes last, because only
    // then does the file show whether any of that content stays.
    // sokf-implements: KIT-22_AC-10
    // sokf-implements: KIT-22_AC-12
    let (free, needed): (Vec<_>, Vec<_>) = ops.iter().partition(|op| op.needed_by().is_empty());
    for op in free {
        remove_json(&mut file, op)?;
    }
    // The defaults of an array don't need each other. Every check comes before
    // the first of these removals, so that the defaults of an array all stay or
    // are all removed.
    let is_free = |op: &&MergeOp| {
        let by = op.needed_by();
        Ok(match (get(file.value(), by), &op.0) {
            (None, _) => true,
            (Some(Value::Array(items)), Op::ArrayEntry { path, .. }) => {
                let defaults = needed.iter().filter(|o| o.path() == path);
                let defaults: Vec<&Value> = defaults.map(|o| o.value()).collect();
                items.iter().all(|item| defaults.contains(&item))
            }
            _ => has_only_comments(&file, &locate(&file, by)?),
        })
    };
    let mut gone = Vec::new();
    for op in &needed {
        if is_free(op)? {
            gone.push(*op);
        }
    }
    for op in gone {
        remove_json(&mut file, op)?;
    }
    Ok(file.finish()?.filter(|out| out != existing))
}

/// `existing` with the members of `ops` taken out as [`remove_toml`] does,
/// and with the order and the layout of the rest kept. `None` when nothing
/// changes.
fn render_toml_unmerge(existing: &str, ops: &[MergeOp], display: &str) -> Result<Option<String>> {
    let mut out = existing.to_string();
    for op in ops {
        let (path, key, _) = members(op)?;
        out = remove_toml(&out, path, key, display)?;
    }
    Ok(Some(out).filter(|out| out != existing))
}

/// `text` without the member `key` of the table at `path`, and without each
/// table on the path left empty by the removal. Takes out the whole lines of
/// each header and of each key with its value, and the blank lines before
/// them. A comment on a separate line stays, unless it is inside a value. When
/// the table at `path` is an inline table or inside one, [`remove_inline`]
/// does the removal, and the rest of the line stays.
fn remove_toml(text: &str, path: &[String], key: &str, display: &str) -> Result<String> {
    let doc = read_toml(display, text)?;
    let mut table = doc.as_table();
    // The outermost member on the path that contains only the removed one, or
    // else the removed one itself.
    let mut top = None;
    for (depth, step) in path.iter().map(String::as_str).chain([key]).enumerate() {
        let Some((k, item)) = table.get_key_value(step) else {
            return Ok(text.to_string());
        };
        if top.is_none() || table.len() > 1 {
            top = Some((k, item));
        }
        match item {
            Item::Table(child) => table = child,
            _ if depth < path.len() => return remove_inline(text, path, key, display),
            _ => {}
        }
    }
    let mut spans = Vec::new();
    if let Some((k, item)) = top {
        spans_of(k, item, &mut spans);
    }
    spans.sort_by_key(|s| std::cmp::Reverse(s.start));
    let mut out = text.to_string();
    for span in spans {
        let before = &text[..span.start];
        let line = before.rfind('\n').map_or(0, |i| i + 1);
        // The end of the last non-blank line before the span's first line.
        let start = match before[..line].trim_end() {
            "" => 0,
            kept => kept.len() + text[kept.len()..].find('\n').map_or(0, |i| i + 1),
        };
        let end = text[span.end..]
            .find('\n')
            .map_or(text.len(), |i| span.end + i + 1);
        out.replace_range(start..end, "");
    }
    Ok(out)
}

/// `text` without the member `key` of the table at `path`, which is an inline
/// table or inside one, and without each table on the path left empty by the
/// removal. Returns `text` unchanged when a step of `path` isn't a table.
fn remove_inline(text: &str, path: &[String], key: &str, display: &str) -> Result<String> {
    let mut doc = parse_toml(display, text)?;
    let keys: Vec<&str> = path.iter().map(String::as_str).chain([key]).collect();
    for depth in (0..keys.len()).rev() {
        let mut table: &mut dyn TableLike = doc.as_table_mut();
        for step in &keys[..depth] {
            match table.get_mut(step).and_then(Item::as_table_like_mut) {
                Some(child) => table = child,
                None => return Ok(text.to_string()),
            }
        }
        table.remove(keys[depth]);
        if !table.is_empty() {
            break;
        }
    }
    Ok(doc.to_string())
}

/// Adds to `spans` the range in the text of each table header in `item`, the
/// member `key` of a table, and of each key with its value.
fn spans_of(key: &Key, item: &Item, spans: &mut Vec<Range<usize>>) {
    let mut add_table = |table: &Table| {
        if !table.is_implicit() && !table.is_dotted() {
            spans.extend(table.span());
        }
        for (name, _) in table {
            if let Some((k, item)) = table.get_key_value(name) {
                spans_of(k, item, spans);
            }
        }
    };
    match item {
        Item::Table(table) => add_table(table),
        Item::ArrayOfTables(tables) => tables.iter().for_each(add_table),
        Item::Value(value) => {
            if let (Some(k), Some(v)) = (key.span(), value.span()) {
                spans.push(k.start..v.end);
            }
        }
        Item::None => {}
    }
}

/// The file with `ops` taken out of `existing`, or `None` when nothing
/// changes. `file` chooses the format, and a refusal gives it as the file's
/// name.
// sokf-implements: KIT-22_AC-1
pub(crate) fn render_unmerge(
    file: &str,
    existing: &str,
    ops: &[MergeOp],
) -> Result<Option<String>> {
    if is_toml(file) {
        render_toml_unmerge(existing, ops, file)
    } else {
        render_json_unmerge(existing, ops, file)
    }
}

/// Whether `text`, what a removal leaves of a file, contains nothing: only
/// whitespace, or, in a JSON file, an empty object without a comment. `file`
/// chooses the format.
// sokf-implements: KIT-22_AC-2
pub(crate) fn holds_nothing(file: &str, text: &str) -> bool {
    text.trim().is_empty()
        || !is_toml(file)
            && Draft::open(file, text)
                .is_ok_and(|draft| is_empty_container(draft.value()) && !draft.has_comments())
}

#[cfg(test)]
mod tests;
