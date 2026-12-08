//! The JSON merge, which applies the tool's entries, given by operations
//! defined as data, to the user's JSON file. The writer of text spans
//! changes only the text of the tool's entries.

use serde::Serialize;
use serde_json::{Map, Value, ser::PrettyFormatter};

use crate::{
    Error, Result,
    harness::merge::{EntryMatch, MergeOp, op::Op, splice},
};

/// Parse the text of a target file. A file that doesn't parse, or isn't an
/// object, gives a refusal with `display` as the file's name.
pub(crate) fn parse_json(display: &str, text: &str) -> Result<Value> {
    let doc: Value = serde_json::from_str(text)
        .map_err(|e| Error::file(display, format!("does not parse as JSON: {e}")))?;
    if !doc.is_object() {
        return Err(Error::file(display, "is not a JSON object"));
    }
    Ok(doc)
}

/// The indent of a file: the leading whitespace of its first indented line,
/// or two spaces.
pub(super) fn indent_of(text: &str) -> String {
    text.lines()
        .find(|l| l.starts_with(' ') || l.starts_with('\t'))
        .map(|l| l[..l.len() - l.trim_start().len()].to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "  ".to_string())
}

/// The value at `path` in `doc`, when every step is an object member.
pub(super) fn get<'a>(doc: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(doc, |v, k| v.as_object()?.get(k))
}

/// Whether an entry is the tool's: its member `field` is a string that
/// `owned` matches.
pub(super) fn is_tool_entry(entry: &Value, field: &str, owned: &EntryMatch) -> bool {
    entry[field].as_str().is_some_and(|c| owned.matches(c))
}

/// A group's keys other than its entries, such as a `matcher`, which tell
/// groups apart.
fn other_keys(group: &Value, entries: &str) -> Map<String, Value> {
    group
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, _)| *k != entries)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// What `op` writes, as found in `doc`, in the form of [`MergeOp::value`],
/// or `None` when `doc` has none of it.
pub(crate) fn extract(doc: &Value, op: &MergeOp) -> Option<Value> {
    match &op.0 {
        Op::ArrayEntry { path, value } => get(doc, path)?
            .as_array()?
            .iter()
            .find(|v| *v == value)
            .cloned(),
        Op::ObjectMember { path, key, .. } => get(doc, path)?.as_object()?.get(key).cloned(),
        Op::OwnedEntries {
            path, field, owned, ..
        } => {
            let ours: Vec<Value> = get(doc, path)?
                .as_array()?
                .iter()
                .filter(|e| is_tool_entry(e, field, owned))
                .cloned()
                .collect();
            (!ours.is_empty()).then_some(Value::Array(ours))
        }
        Op::GroupEntries {
            path,
            entries,
            field,
            owned,
            ..
        } => {
            // Only the tool's entries, in the groups where they're found.
            // The user's entries and keys beside them belong to the user,
            // and aren't an edit of the tool's entries.
            let mut groups = Vec::new();
            for g in get(doc, path)?.as_array()? {
                let ours: Vec<Value> = g[entries.as_str()]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|e| is_tool_entry(e, field, owned))
                    .cloned()
                    .collect();
                if !ours.is_empty() {
                    let mut out = other_keys(g, entries);
                    out.insert(entries.clone(), Value::Array(ours));
                    groups.push(Value::Object(out));
                }
            }
            (!groups.is_empty()).then_some(Value::Array(groups))
        }
    }
}

/// The object at `path` in `doc`, created along the way when absent.
fn object_at<'a>(
    doc: &'a mut Value,
    path: &[String],
    display: &str,
) -> Result<&'a mut Map<String, Value>> {
    let mut cur = doc;
    for (i, key) in path.iter().enumerate() {
        let map = cur
            .as_object_mut()
            .ok_or_else(|| not_object(display, &path[..i]))?;
        cur = map
            .entry(key.clone())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    cur.as_object_mut().ok_or_else(|| not_object(display, path))
}

fn not_object(display: &str, path: &[String]) -> Error {
    Error::file(display, format!("`{}` is not an object", path.join(".")))
}

/// The array at `path`, a path of at least one key, in `doc`, created along
/// the way when absent.
fn array_at<'a>(doc: &'a mut Value, path: &[String], display: &str) -> Result<&'a mut Vec<Value>> {
    let (last, parents) = path
        .split_last()
        .ok_or_else(|| Error::Internal("an array entry needs a path".into()))?;
    object_at(doc, parents, display)?
        .entry(last.clone())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| Error::file(display, format!("`{}` is not an array", path.join("."))))
}

/// Apply `op` to `doc`. A missing container is created, and a container of
/// another type gives a refusal with `display` as the file's name.
// sokf-implements: KIT-10_AC-2
// sokf-implements: KIT-10_AC-3
// sokf-implements: KIT-10_AC-4
fn apply(doc: &mut Value, op: &MergeOp, display: &str) -> Result<()> {
    // An op that only removes the tool's old entries creates nothing.
    // sokf-implements: KIT-10_AC-6
    if op.expects_nothing() && get(doc, op.path()).is_none() {
        return Ok(());
    }
    match &op.0 {
        Op::ArrayEntry { path, value } => {
            let array = array_at(doc, path, display)?;
            if !array.contains(value) {
                array.push(value.clone());
            }
        }
        Op::ObjectMember {
            path,
            key,
            value,
            last,
        } => {
            let object = object_at(doc, path, display)?;
            if *last {
                object.shift_remove(key);
            }
            object.insert(key.clone(), value.clone());
        }
        Op::OwnedEntries {
            path,
            field,
            owned,
            entries,
        } => {
            let array = array_at(doc, path, display)?;
            // The tool's entries go where the tool's first entry was.
            let at = array
                .iter()
                .position(|e| is_tool_entry(e, field, owned))
                .unwrap_or(array.len());
            array.retain(|e| !is_tool_entry(e, field, owned));
            let ours = entries.as_array().cloned().unwrap_or_default();
            array.splice(at..at, ours);
        }
        Op::GroupEntries {
            path,
            entries,
            field,
            owned,
            groups: wanted,
        } => {
            let groups = array_at(doc, path, display)?;
            // The place of the tool's first entry in each group, found
            // before the tool's entries are removed from every group.
            let mut held: Vec<Option<usize>> = Vec::with_capacity(groups.len());
            for g in groups.iter_mut() {
                let es = g[entries.as_str()].as_array_mut();
                let at = es
                    .as_ref()
                    .and_then(|es| es.iter().position(|e| is_tool_entry(e, field, owned)));
                if let (Some(es), Some(_)) = (es, at) {
                    es.retain(|e| !is_tool_entry(e, field, owned));
                }
                held.push(at);
            }
            let mut used = vec![false; groups.len()];
            let mut appended = Vec::new();
            for w in wanted.as_array().into_iter().flatten() {
                let keys = other_keys(w, entries);
                let ours = w[entries.as_str()].as_array().cloned().unwrap_or_default();
                let slot = (0..held.len()).find(|&i| {
                    held[i].is_some() && !used[i] && other_keys(&groups[i], entries) == keys
                });
                match slot {
                    Some(i) => {
                        used[i] = true;
                        let at = held[i].expect("held");
                        if let Some(es) = groups[i][entries.as_str()].as_array_mut() {
                            es.splice(at..at, ours);
                        }
                    }
                    None => appended.push(w.clone()),
                }
            }
            // A group that had only the tool's entries, and got none back,
            // goes.
            let mut i = 0;
            groups.retain(|g| {
                let keep = !(held[i].is_some()
                    && !used[i]
                    && g[entries.as_str()].as_array().is_some_and(Vec::is_empty));
                i += 1;
                keep
            });
            groups.extend(appended);
        }
    }
    Ok(())
}

/// Serialise `doc` with the indent `indent` and, with `trailing_newline`, a
/// final newline.
pub(super) fn json_text(doc: &Value, indent: &str, trailing_newline: bool) -> String {
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(
        &mut buf,
        PrettyFormatter::with_indent(indent.as_bytes()),
    );
    doc.serialize(&mut ser).expect("a JSON value serialises");
    let mut text = String::from_utf8(buf).expect("serde_json writes UTF-8");
    if trailing_newline {
        text.push('\n');
    }
    text
}

/// The file to write with `ops` merged into `existing`, or `None` when the
/// value doesn't change. Only the text of the tool's entries changes, unless
/// the writer of text spans can't patch the file, such as a file with a
/// duplicate key, which is then written whole in its own indent. A new file
/// has an indent of two spaces and a final newline. A refusal gives
/// `display` as the file's name.
// sokf-implements: KIT-10_AC-1
pub(crate) fn render_merge(
    existing: Option<&str>,
    ops: &[MergeOp],
    display: &str,
) -> Result<Option<String>> {
    let Some(text) = existing else {
        let mut doc = Value::Object(Map::new());
        for op in ops {
            apply(&mut doc, op, display)?;
        }
        return Ok(Some(json_text(&doc, "  ", true)));
    };
    let old = parse_json(display, text)?;
    let mut doc = old.clone();
    for op in ops {
        apply(&mut doc, op, display)?;
    }
    if doc == old {
        return Ok(None);
    }
    let indent = indent_of(text);
    // sokf-implements: KIT-10_AC-7
    let out = splice::patch(text, &old, &doc, &indent)
        .unwrap_or_else(|| json_text(&doc, &indent, text.ends_with('\n')));
    Ok((out != text).then_some(out))
}

#[cfg(test)]
mod tests;
