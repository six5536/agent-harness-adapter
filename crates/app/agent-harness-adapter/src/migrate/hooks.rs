//! The move of the hooks in Claude Code's settings into the config's hooks file.

use std::path::Path;

use agent_harness_adapter_core::{Error as CoreError, Item, fs as kit_fs, hook::wire, jsonc};
use serde_json::{Map, Value};

use super::{Move, Places, Plan, read};
use crate::error::Result;

/// The groups of `hooks` in `.claude/settings.json` under the hook events,
/// made only of command entries, into the config's hooks file. The other groups
/// stay. Every group stays when [`Sources::target`] gives no hooks file, and when
/// the hooks file is `.claude/settings.json` itself. In a file with a comment,
/// every group stays too, because the migration writes the file whole, which would
/// lose the comment.
///
/// [`Sources::target`]: super::Sources::target
pub(super) fn hooks(p: &Places, root: &Path, plan: &mut Plan) -> Result<()> {
    let Some(text) = read(&p.settings)? else {
        return Ok(());
    };
    let display = p.settings.display().to_string();
    let mut settings = jsonc::parse(&text).map_err(|e| CoreError::file(&display, e.to_string()))?;
    if settings.get("permissions").is_some() {
        plan.left
            .push(format!("{}/settings.json permissions", p.claude_name));
    }
    let Some(Value::Object(events)) = settings.get_mut("hooks") else {
        return Ok(());
    };
    let source = p.sources.get(Item::Hooks);
    if source.is_some_and(|s| kit_fs::shown(root, s) == kit_fs::shown(root, &p.settings)) {
        let line = "settings.json hooks (already the config's source)";
        plan.left.push(format!("{}/{line}", p.claude_name));
        return Ok(());
    }
    let comments = || "the move would lose the file's comments".to_string();
    let target = p.sources.target(Item::Hooks);
    let all_stay = target
        .err()
        .or_else(|| jsonc::has_comments(&text).then(comments));
    let mut moving: Vec<(String, Vec<Value>)> = Vec::new();
    for (event, groups) in events.iter_mut() {
        let Value::Array(list) = groups else { continue };
        if wire::event_from_name(event).is_none() {
            plan.left.push(format!(
                "{}/settings.json {event} hooks (not run outside Claude Code)",
                p.claude_name
            ));
            continue;
        }
        let (go, stay): (Vec<Value>, Vec<Value>) = list.drain(..).partition(movable);
        for g in &stay {
            let why = if runs_adapter(g) {
                "installed by agent-harness-adapter or a tool"
            } else {
                "of a type other than `command`"
            };
            let line = format!("{}/settings.json {event} hooks {why}", p.claude_name);
            if !plan.left.contains(&line) {
                plan.left.push(line);
            }
        }
        *list = stay;
        if go.is_empty() {
            continue;
        }
        match &all_stay {
            Some(why) => plan.left.push(format!(
                "{}/settings.json {event} hooks ({why})",
                p.claude_name
            )),
            None => moving.push((event.clone(), go)),
        }
    }
    let moved: usize = moving.iter().map(|(_, groups)| groups.len()).sum();
    let Some(file) = source.filter(|_| moved > 0) else {
        return Ok(());
    };
    events.retain(|_, v| !matches!(v, Value::Array(a) if a.is_empty()));
    if events.is_empty() {
        settings.as_object_mut().map(|o| o.remove("hooks"));
    }
    let (target, is_added) = with_hooks(file, moving)?;
    plan.add_move(
        Move {
            what: format!("{moved} hook group{}", if moved == 1 { "" } else { "s" }),
            from: p.settings.clone(),
            to: file.to_path_buf(),
        },
        file,
    );
    plan.keep_source(root, &p.settings, file, is_added);
    plan.keep_permissions(&p.settings, p.settings.clone());
    plan.writes
        .push((file.to_path_buf(), Some(pretty(&target))));
    let empty = settings.as_object().is_none_or(Map::is_empty);
    plan.writes
        .push((p.settings.clone(), (!empty).then(|| pretty(&settings))));
    Ok(())
}

/// The hooks file `file` with the groups of each event in `moving`, and whether
/// it doesn't have all of them yet.
fn with_hooks(file: &Path, moving: Vec<(String, Vec<Value>)>) -> Result<(Value, bool)> {
    let bad = |message: String| CoreError::file(file.display().to_string(), message);
    let mut target: Value = match read(file)? {
        Some(t) => serde_json::from_str(jsonc::without_mark(&t)).map_err(|e| bad(e.to_string()))?,
        None => serde_json::json!({ "hooks": {} }),
    };
    // A hooks file without the key is valid too.
    if let Some(all) = target.as_object_mut() {
        all.entry("hooks").or_insert_with(|| Map::new().into());
    }
    let mut is_added = false;
    for (event, groups) in moving {
        let dest = target["hooks"]
            .as_object_mut()
            .ok_or_else(|| bad("`hooks` is not an object".into()))?
            .entry(event.clone())
            .or_insert_with(|| Value::Array(Vec::new()));
        let Value::Array(dest) = dest else {
            return Err(bad(format!("`hooks.{event}` is not an array")).into());
        };
        for g in groups {
            if !dest.contains(&g) {
                dest.push(g);
                is_added = true;
            }
        }
    }
    Ok((target, is_added))
}

/// A group that is only command entries, none run by agent-harness-adapter.
fn movable(group: &Value) -> bool {
    !runs_adapter(group)
        && group["hooks"].as_array().is_some_and(|h| {
            h.iter()
                .all(|e| e.get("type").and_then(Value::as_str).unwrap_or("command") == "command")
        })
}

/// Whether an entry of `group` runs `agent-harness-adapter hook`: its own
/// dispatch entries (in the hooks file they would run themselves) and tools'
/// bridged hooks stay where they are.
fn runs_adapter(group: &Value) -> bool {
    group["hooks"].as_array().is_some_and(|h| {
        h.iter().any(|e| {
            e.get("command").and_then(Value::as_str).is_some_and(|c| {
                c.contains("agent-harness-adapter hook")
                    || c.contains(" hook --hooks ")
                    || c.contains(" hook --tool ")
            })
        })
    })
}

fn pretty(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).expect("JSON serialises");
    s.push('\n');
    s
}
