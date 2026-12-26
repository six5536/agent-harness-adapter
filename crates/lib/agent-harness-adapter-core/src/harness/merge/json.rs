//! The JSON merge, which applies the tool's entries, given by operations
//! defined as data, to the user's JSON file. The writer of text spans
//! changes only the text of the tool's entries.

use serde::Serialize;
use serde_json::{Map, Value, ser::PrettyFormatter};

use crate::{
    Error, Result,
    harness::merge::{
        EntryMatch, MergeOp,
        op::Op,
        remove::prune_json,
        rule::{self, Change, Effect, In, Rule, Spot},
        splice::{Draft, Place, child},
    },
    jsonc,
};

/// Parses the text of a target file, which can contain comments and trailing
/// commas. A file that departs from JSON in another way, or isn't an object,
/// gives a refusal with `display` as the file's name.
pub(crate) fn parse_json(display: &str, text: &str) -> Result<Value> {
    let doc = jsonc::parse(text)
        .map_err(|e| Error::file(display, format!("does not parse as JSON: {e}")))?;
    if !doc.is_object() {
        return Err(Error::file(display, "is not a JSON object"));
    }
    Ok(doc)
}

/// The indent of a file: the leading whitespace of its first indented line,
/// or two spaces. A line with nothing but comments doesn't count. `plain` is
/// `text` without its comments.
pub(super) fn indent_of(text: &str, plain: &str) -> String {
    text.lines()
        .zip(plain.lines())
        .filter(|(_, plain)| !plain.trim().is_empty())
        .map(|(l, _)| &l[..l.len() - l.trim_start_matches([' ', '\t']).len()])
        .find(|indent| !indent.is_empty())
        .unwrap_or("  ")
        .to_string()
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
        Op::ArrayEntry { path, value, .. } => get(doc, path)?
            .as_array()?
            .iter()
            .find(|v| *v == value)
            .cloned(),
        Op::ObjectMember {
            path,
            key,
            value,
            exact,
            ..
        } => {
            let found = get(doc, path)?.as_object()?.get(key)?;
            (!exact || found == value).then(|| found.clone())
        }
        // The effect of the rule in the file doesn't count, because an
        // install writes the right effect, or keeps a rule to which the
        // tool's gives way.
        // sokf-implements: KIT-3_AC-13
        Op::Rule(rule) => rule.is_present(doc).then(|| rule.value.clone()),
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

fn not_object(display: &str, path: &[String]) -> Error {
    Error::file(display, format!("`{}` is not an object", path.join(".")))
}

/// The place of the value at `path`. When the file has no such value, the
/// place has fewer steps than `path`, and is that of the object without the
/// next key. A step that isn't an object gives a refusal.
pub(super) fn locate(file: &Draft<'_>, path: &[String]) -> Result<Place> {
    let mut place = Place::new();
    let mut value = file.value();
    for (i, key) in path.iter().enumerate() {
        let members = value
            .as_object()
            .ok_or_else(|| not_object(file.file(), &path[..i]))?;
        let Some(at) = members.keys().position(|k| k == key) else {
            break;
        };
        place.push(at);
        value = &members[key];
    }
    Ok(place)
}

/// The items of the array at `path`, whose place is `place`. A value of
/// another type gives a refusal.
fn items<'f>(file: &'f Draft<'_>, place: &[usize], path: &[String]) -> Result<&'f Vec<Value>> {
    file.at(place)
        .as_array()
        .ok_or_else(|| Error::file(file.file(), format!("`{}` is not an array", path.join("."))))
}

/// The indexes of the tool's entries in `items`.
pub(super) fn tools_entries(items: &[Value], field: &str, owned: &EntryMatch) -> Vec<usize> {
    (0..items.len())
        .filter(|&i| is_tool_entry(&items[i], field, owned))
        .collect()
}

/// The container written by `op` at its path in a file that has none there,
/// with the op's own entries in it.
fn container(op: &MergeOp) -> Value {
    match &op.0 {
        Op::ArrayEntry { value, .. } => Value::Array(vec![value.clone()]),
        Op::ObjectMember { key, value, .. } => {
            Value::Object(Map::from_iter([(key.clone(), value.clone())]))
        }
        Op::OwnedEntries { .. } | Op::GroupEntries { .. } | Op::Rule(_) => op.value().clone(),
    }
}

/// Creates `value` at `path`, with each missing object on the path, if `file`
/// has nothing there, and returns whether it had nothing there. A step of the
/// path that isn't an object gives a refusal.
// sokf-implements: KIT-10_AC-2
fn create(file: &mut Draft<'_>, path: &[String], value: impl FnOnce() -> Value) -> Result<bool> {
    let place = locate(file, path)?;
    let [key, inner @ ..] = &path[place.len()..] else {
        return Ok(false);
    };
    let object = file
        .at(&place)
        .as_object()
        .ok_or_else(|| not_object(file.file(), &path[..place.len()]))?;
    let value = inner.iter().rev().fold(value(), |value, key| {
        Value::Object(Map::from_iter([(key.clone(), value)]))
    });
    file.insert(&place, object.len(), &[(Some(key.clone()), value)])?;
    Ok(true)
}

/// Merges `op` into `file`. A missing container is created, and a container of
/// another type gives a refusal.
fn apply(file: &mut Draft<'_>, op: &MergeOp) -> Result<()> {
    if let Some(rule) = op.as_rule() {
        return place_rules(file, &[rule]);
    }
    let path = op.path();
    // An op that only removes the tool's old entries creates nothing.
    // sokf-implements: KIT-10_AC-6
    if op.expects_nothing() && get(file.value(), path).is_none() {
        return Ok(());
    }
    if path.is_empty() && !matches!(op.0, Op::ObjectMember { .. }) {
        return Err(Error::Internal("an array entry needs a path".into()));
    }
    if create(file, path, || container(op))? {
        return Ok(());
    }
    let place = locate(file, path)?;
    match &op.0 {
        Op::Rule(_) => Ok(()),
        Op::ArrayEntry { value, .. } => {
            let items = items(file, &place, path)?;
            if items.contains(value) {
                return Ok(());
            }
            file.insert(&place, items.len(), &[(None, value.clone())])
        }
        Op::ObjectMember { key, value, .. } => {
            let members = file
                .at(&place)
                .as_object()
                .ok_or_else(|| not_object(file.file(), path))?;
            let len = members.len();
            match members.keys().position(|k| k == key) {
                Some(at) => file.set(&child(&place, at), value),
                None => file.insert(&place, len, &[(Some(key.clone()), value.clone())]),
            }
        }
        Op::OwnedEntries {
            field,
            owned,
            entries,
            ..
        } => {
            items(file, &place, path)?;
            set_entries(file, &place, field, owned, entries)
        }
        Op::GroupEntries {
            entries,
            field,
            owned,
            groups,
            ..
        } => {
            items(file, &place, path)?;
            set_groups(file, &place, (entries, field, owned), groups)
        }
    }
}

/// The maximum number of passes over the tool's rules in one merge. A few are
/// enough, and the limit only ends a merge whose rules would never settle.
const MOST_PASSES: usize = 16;

/// Puts each of `rules`, all the ordered rules of the tool in `file`, in its
/// place, the denied commands first. A rule that moves can change the right
/// place of another one, so the function repeats its pass over the rules until
/// one changes nothing, up to [`MOST_PASSES`] times.
// sokf-implements: KIT-10_AC-13
// sokf-implements: KIT-10_AC-15
fn place_rules(file: &mut Draft<'_>, rules: &[&Rule]) -> Result<()> {
    let allowed = rule::allowed_patterns(rules);
    let (denied, others): (Vec<&Rule>, Vec<&Rule>) =
        rules.iter().partition(|r| r.effect == Effect::Deny);
    let mut rules: Vec<Rule> = denied.into_iter().chain(others).cloned().collect();
    for _ in 0..MOST_PASSES {
        let mut is_settled = true;
        for rule in &mut rules {
            let change = rule::change(file.value(), rule, &allowed);
            is_settled &= matches!(change, Change::Nothing | Change::GivesWay);
            place_rule(file, rule, change)?;
        }
        if is_settled {
            break;
        }
    }
    Ok(())
}

/// Makes `change` to `rule` in `file`.
fn place_rule(file: &mut Draft<'_>, rule: &mut Rule, change: Change) -> Result<()> {
    let place_of = |file: &Draft<'_>, spot| -> Result<Option<(Place, usize)>> {
        Ok(match (rule.entry_at(spot), spot) {
            (Some((path, _)), Spot::Object(at) | Spot::Array(at)) => {
                Some((locate(file, &path)?, at))
            }
            _ => None,
        })
    };
    match change {
        Change::Nothing | Change::GivesWay => {}
        // sokf-implements: KIT-10_AC-14
        Change::Effect(at) => {
            if let Some((place, at)) = place_of(file, Spot::Object(at))? {
                file.set(&child(&place, at), &rule.effect.as_str().into())?;
            }
        }
        Change::Add(to) => {
            add_rule(file, rule, to)?;
            rule.own = to.container();
        }
        Change::Remove(from) => {
            if let Some((place, at)) = place_of(file, from)? {
                file.remove(&place, &[at])?;
                prune_rules(file, rule, from)?;
            }
        }
        Change::Move(from, to) => {
            let Some((place, at)) = place_of(file, from)? else {
                return Ok(());
            };
            if let (Spot::Object(_), Spot::Object(to)) | (Spot::Array(_), Spot::Array(to)) =
                (from, to)
            {
                return file.move_to(&place, at, to);
            }
            // The rule moves to the other list, in its other form.
            let own = file.own_comments(&place, at);
            file.remove(&place, &[at])?;
            prune_rules(file, rule, from)?;
            if let Some((place, at)) = add_rule(file, rule, to)? {
                file.put_comments(&place, at, own)?;
            }
            rule.own = to.container();
        }
    }
    Ok(())
}

/// Removes the container in which `rule` was at `from`, and each object around
/// the container, when the removal of the rule leaves them empty.
fn prune_rules(file: &mut Draft<'_>, rule: &Rule, from: Spot) -> Result<()> {
    match rule.entry_at(from) {
        Some((path, _)) => prune_json(file, &path),
        None => Ok(()),
    }
}

/// Adds `rule` to `file` at `to`, and returns its place there. An effect in
/// the place of an object of rules becomes the first rule of an object.
// sokf-implements: KIT-10_AC-17
fn add_rule(file: &mut Draft<'_>, rule: &Rule, to: Spot) -> Result<Option<(Place, usize)>> {
    let (Some((path, value)), Spot::Object(at) | Spot::Array(at)) = (rule.entry_at(to), to) else {
        return Ok(None);
    };
    let is_member = to.container() == Some(In::Object);
    for depth in (1..=path.len()).filter(|_| is_member) {
        let effect = get(file.value(), &path[..depth]).and_then(rule::as_object);
        if let Some(object) = effect {
            let place = locate(file, &path[..depth])?;
            file.set(&place, &object)?;
        }
    }
    let new = (is_member.then(|| rule.pattern.clone()), value);
    let container = || match &new {
        (Some(key), value) => Value::Object(Map::from_iter([(key.clone(), value.clone())])),
        (None, value) => Value::Array(vec![value.clone()]),
    };
    let is_new = create(file, &path, container)?;
    let place = locate(file, &path)?;
    if is_new {
        return Ok(Some((place, 0)));
    }
    if !is_member {
        items(file, &place, &path)?;
    } else if !file.at(&place).is_object() {
        return Err(not_object(file.file(), &path));
    }
    file.insert(&place, at, &[new])?;
    Ok(Some((place, at)))
}

/// Replaces the tool's entries in the array at `place` with those of the array
/// `new`. The new entries go where the tool's first entry is, or else at the
/// end of the array.
// sokf-implements: KIT-10_AC-4
fn set_entries(
    file: &mut Draft<'_>,
    place: &[usize],
    field: &str,
    owned: &EntryMatch,
    new: &Value,
) -> Result<()> {
    let items = file.at(place).as_array().map_or(&[][..], Vec::as_slice);
    let mut ours = tools_entries(items, field, owned);
    let start = ours.first().copied().unwrap_or(items.len());
    let run = ours
        .iter()
        .zip(start..)
        .take_while(|(a, b)| *a == b)
        .count();
    let apart = ours.split_off(run);
    let new = new.as_array().map_or(&[][..], Vec::as_slice);
    file.set_items(place, start..start + run, apart, new)
}

/// Puts each of the tool's groups `new` into the array at `place`. The entries
/// of a new group replace the tool's entries in the first group of the array
/// that has some and has the same other keys. A new group with no such match
/// goes at the end of the array. The tool's entries in the other groups are
/// taken out. `finder` is the key of a group's entries, and then the field and
/// the match that find the tool's entries.
// sokf-implements: KIT-10_AC-3
fn set_groups(
    file: &mut Draft<'_>,
    place: &[usize],
    finder: (&str, &str, &EntryMatch),
    new: &Value,
) -> Result<()> {
    let (entries, field, owned) = finder;
    let groups = file.at(place).as_array().map_or(&[][..], Vec::as_slice);
    let len = groups.len();
    // The groups with an entry of the tool, each with its other keys.
    let mut held: Vec<(usize, Map<String, Value>)> = groups
        .iter()
        .enumerate()
        .filter(|(_, g)| {
            g[entries]
                .as_array()
                .is_some_and(|es| es.iter().any(|e| is_tool_entry(e, field, owned)))
        })
        .map(|(i, g)| (i, other_keys(g, entries)))
        .collect();
    let mut added = Vec::new();
    for group in new.as_array().into_iter().flatten() {
        let keys = other_keys(group, entries);
        if let Some(n) = held.iter().position(|(_, k)| *k == keys) {
            let (i, _) = held.remove(n);
            let place = entries_place(file, place, i, entries);
            set_entries(file, &place, field, owned, &group[entries])?;
        } else {
            added.push((None, group.clone()));
        }
    }
    file.insert(place, len, &added)?;
    let unused: Vec<usize> = held.into_iter().map(|(i, _)| i).collect();
    take_from_groups(file, place, finder, &unused)
}

/// The place of the member `entries` of the group `i` of the array at `place`.
/// The group must have the member.
fn entries_place(file: &Draft<'_>, place: &[usize], i: usize, entries: &str) -> Place {
    let group = child(place, i);
    let keys = file.at(&group).as_object().map(|g| g.keys());
    let at = keys.and_then(|mut keys| keys.position(|k| k == entries));
    child(&group, at.expect("a group with entries"))
}

/// Takes the tool's entries out of the groups `from` of the array at `place`,
/// and then takes out each of these groups left with no entry, unless a comment
/// of the user is inside the group or belongs to it. `finder` is as for
/// [`set_groups`].
// sokf-implements: KIT-10_AC-3
pub(super) fn take_from_groups(
    file: &mut Draft<'_>,
    place: &[usize],
    finder: (&str, &str, &EntryMatch),
    from: &[usize],
) -> Result<()> {
    let (entries, field, owned) = finder;
    let mut gone = Vec::new();
    for &i in from {
        let group = child(place, i);
        let Some(items) = file.at(&group)[entries].as_array() else {
            continue;
        };
        let ours = tools_entries(items, field, owned);
        if ours.is_empty() {
            continue;
        }
        let all = ours.len() == items.len();
        let inner = entries_place(file, place, i, entries);
        if all && !file.holds_comment(&group, &inner, &ours) {
            gone.push(i);
        } else {
            file.remove(&inner, &ours)?;
        }
    }
    file.remove(place, &gone)
}

/// Serialises `doc` with the indent `indent` and, with `trailing_newline`, a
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

/// `existing` with the array at `path` as it is in `earlier`, including the
/// comments and the layout inside the array. `existing` is the text of a JSON
/// file, or an empty text for a new file, and `earlier` is an earlier text of
/// the same file. A refusal gives `display` as the file's name.
pub(crate) fn render_restored(
    existing: &str,
    earlier: &str,
    path: &[String],
    display: &str,
) -> Result<String> {
    let earlier = Draft::open(display, earlier)?;
    let from = locate(&earlier, path)?;
    let Some(first) = items(&earlier, &from, path)?.first() else {
        return Ok(existing.to_string());
    };
    let existing = match existing {
        "" => format!("{{}}{}", earlier.eol()),
        text => text.to_string(),
    };
    let mut file = Draft::open(display, &existing)?;
    // The layout comes from `earlier`, because `existing`, such as `{}`, might
    // have too few lines to show it.
    file.lay_out_as(&earlier);
    // The op creates the array, and each object around it, where the file
    // doesn't have it.
    apply(
        &mut file,
        &MergeOp::array_entry(path.to_vec(), first.clone()),
    )?;
    let place = locate(&file, path)?;
    file.copy(&place, &earlier, &from)?;
    Ok(file.finish()?.unwrap_or(existing))
}

/// The file to write with `ops` merged into `existing`, or `None` when the
/// value doesn't change. Only the text of the tool's entries changes, except
/// in a file with a duplicate key, which is written whole in its own indent,
/// or refused when it also has a comment. A new file has an indent of two
/// spaces and a final newline. A refusal gives `display` as the file's name.
// sokf-implements: KIT-10_AC-1
pub(crate) fn render_merge(
    existing: Option<&str>,
    ops: &[MergeOp],
    display: &str,
) -> Result<Option<String>> {
    const NEW: &str = "{}\n";
    let mut file = Draft::open(display, existing.unwrap_or(NEW))?;
    for op in ops.iter().filter(|op| op.as_rule().is_none()) {
        apply(&mut file, op)?;
    }
    let rules: Vec<&Rule> = ops.iter().filter_map(MergeOp::as_rule).collect();
    place_rules(&mut file, &rules)?;
    let out = file.finish()?;
    Ok(match existing {
        Some(text) => out.filter(|out| out != text),
        None => out.or_else(|| Some(NEW.to_string())),
    })
}

#[cfg(test)]
mod tests;
