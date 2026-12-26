//! The hooks file (`KIT-24`), such as `.agents/hooks.json`, which contains
//! hooks written once, in the format of Claude Code's settings. The ordinary
//! entries of each event become one dispatch hook
//! (`agent-harness-adapter hook --hooks <path>`), which runs them at hook
//! time, in every harness that doesn't always load the hooks file itself. Each
//! entry that runs in the background becomes a separate dispatch hook, in the
//! harnesses that have background hooks of its kind.

use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Error, Result,
    common::parts,
    fs,
    harness::{MergeOp, Part},
    hook::{Event, wire},
    integration::{Background, Integration, Item},
    parse,
};

// sokf:begin hooks-file
/// A hooks file: Claude Code's `hooks` object, which maps each event name to
/// its groups.
// sokf-implements: KIT-24_AC-1
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct HooksFile {
    /// Each of Claude Code's event names, such as `PreToolUse`, mapped to its
    /// groups.
    #[serde(default)]
    pub hooks: BTreeMap<String, Vec<Group>>,
    /// A sentence about each setting without an effect
    /// ([`HooksFile::other_settings`]).
    #[serde(skip)]
    ignored: Vec<String>,
}

/// A group: a matcher on Claude Code's tool name, or on a sub-agent's type,
/// and its entries.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Group {
    /// A regular expression that must match the whole tool name, at a
    /// sub-agent's start and stop the whole type of the sub-agent, and at
    /// `SessionStart`, `SessionEnd`, and `PreCompact` the whole of the
    /// input's `source`, `reason`, or `trigger`. At those three events, the
    /// matcher applies only to Claude Code's values, and the group runs when
    /// the field is absent or its value isn't one of Claude Code's. An absent
    /// or empty matcher, or `*`, matches every value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    /// The entries, which run in order, except those that run in the
    /// background.
    pub hooks: Vec<Entry>,
}

/// One hook entry.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Entry {
    /// The entry's type: `command` for a shell command line. The library
    /// keeps an entry of another of Claude Code's types, such as `prompt`,
    /// but doesn't run it.
    #[serde(rename = "type", default = "command_type")]
    pub kind: String,
    /// The shell command line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The number of seconds before the command is stopped, or 60 when it is
    /// absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    /// The tool that wrote the entry. The tool installs its entries into
    /// each harness itself, so dispatch skips them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// Whether the entry runs in the background, while the agent continues its
    /// work. A harness without background hooks leaves the entry out.
    #[serde(
        rename = "async",
        default,
        deserialize_with = "flag",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub run_async: bool,
    /// Whether the entry runs in the background, and also wakes the agent when
    /// its command exits with the code 2. A harness that can't wake the agent
    /// leaves the entry out.
    #[serde(
        rename = "asyncRewake",
        default,
        deserialize_with = "flag",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub async_rewake: bool,
}
// sokf:end hooks-file

/// The settings of an entry that the library knows.
const SETTINGS: [&str; 6] = ["type", "command", "timeout", "tool", "async", "asyncRewake"];

/// A setting that is true or false. Any other value counts as false, because
/// an error would stop every hook of the file.
fn flag<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
    Ok(Value::deserialize(d)?.as_bool().unwrap_or_default())
}

fn command_type() -> String {
    "command".into()
}

/// The timeout, in seconds, of an entry that gives none, the same as Claude
/// Code's.
pub const DEFAULT_TIMEOUT: u64 = 60;

impl Entry {
    /// A command entry.
    pub fn command(command: impl Into<String>) -> Self {
        Entry {
            kind: command_type(),
            command: Some(command.into()),
            timeout: None,
            tool: None,
            run_async: false,
            async_rewake: false,
        }
    }

    /// Whether dispatch runs the entry: true for a command entry with a
    /// command, written by no tool.
    pub fn dispatched(&self) -> bool {
        self.kind == "command" && self.command.is_some() && self.tool.is_none()
    }

    /// How the entry runs in the background, or `None` for an ordinary entry.
    /// An entry with both settings wakes the agent.
    pub fn background(&self) -> Option<Background> {
        if self.async_rewake {
            Some(Background::Wake)
        } else {
            self.run_async.then_some(Background::Run)
        }
    }
}

/// Two files are equal when their hooks are equal. The comparison ignores
/// [`HooksFile::other_settings`], because a file written from this value
/// doesn't contain those settings.
impl PartialEq for HooksFile {
    fn eq(&self, other: &Self) -> bool {
        self.hooks == other.hooks
    }
}

impl HooksFile {
    /// `text`, the contents of the hooks file at `path`, parsed and checked.
    /// Each error message gives `path`.
    // sokf-implements: KIT-24_AC-4
    pub fn parse(text: &str, path: &str) -> Result<Self> {
        let value: Value =
            serde_json::from_str(text).map_err(|e| Error::file(path, e.to_string()))?;
        let ignored = ignored(&value);
        let mut file: HooksFile = parse::json_value(value, text)
            .map_err(|e| Error::file(path, format!("not a hooks file: {e}")))?;
        for (event, groups) in &file.hooks {
            for (g, group) in groups.iter().enumerate() {
                for (i, entry) in group.hooks.iter().enumerate() {
                    if entry.kind == "command" && entry.command.is_none() {
                        return Err(Error::file(
                            path,
                            format!(
                                "hooks.{event}[{g}].hooks[{i}]: a command entry needs `command`"
                            ),
                        ));
                    }
                }
            }
        }
        file.ignored = ignored;
        Ok(file)
    }

    /// The hooks file at `path`, or `None` when there is none.
    pub fn read(path: &Path) -> Result<Option<Self>> {
        match fs::read_text(path)? {
            Some(text) => Self::parse(&text, &path.display().to_string()).map(Some),
            None => Ok(None),
        }
    }

    /// The events with an entry run by dispatch, in the order of
    /// [`Event::ALL`].
    // sokf-implements: KIT-24_AC-2
    pub fn events(&self) -> Vec<Event> {
        Event::ALL
            .into_iter()
            .filter(|e| {
                self.groups(*e)
                    .iter()
                    .any(|g| g.hooks.iter().any(Entry::dispatched))
            })
            .collect()
    }

    /// The groups of `event`.
    pub fn groups(&self, event: Event) -> &[Group] {
        self.hooks
            .get(wire::event_name(event))
            .map_or(&[], Vec::as_slice)
    }

    /// The entries of `event` run by dispatch, each with its group, in the
    /// file's order: the background entries of the kind `kind`, or, for `None`,
    /// the ordinary entries.
    // sokf-implements: KIT-24_AC-8
    // sokf-implements: KIT-24_AC-9
    pub fn entries(
        &self,
        event: Event,
        kind: Option<Background>,
    ) -> impl Iterator<Item = (&Group, &Entry)> {
        self.groups(event)
            .iter()
            .flat_map(|g| g.hooks.iter().map(move |e| (g, e)))
            .filter(move |(_, e)| e.dispatched() && e.background() == kind)
    }

    /// The settings without an effect in the entries run by dispatch, each as
    /// one sentence that gives the setting, the event, and the reason. Such a
    /// setting is one that the library doesn't know, or an `async` or
    /// `asyncRewake` whose value is neither true nor false. Only a file read
    /// with [`HooksFile::parse`] or [`HooksFile::read`] has any.
    // sokf-implements: KIT-24_AC-10
    pub fn other_settings(&self) -> &[String] {
        &self.ignored
    }

    /// The file's event names that aren't hook events. Nothing runs their
    /// entries (`KIT-24_AC-7`).
    // sokf-implements: KIT-24_AC-7
    pub fn other_events(&self) -> Vec<&str> {
        self.hooks
            .keys()
            .map(String::as_str)
            .filter(|n| wire::event_from_name(n).is_none())
            .collect()
    }

    /// The number of entries, in every event, whose type isn't `command`.
    /// Nothing runs them.
    pub fn other_types(&self) -> usize {
        self.hooks
            .values()
            .flatten()
            .flat_map(|g| &g.hooks)
            .filter(|e| e.kind != "command")
            .count()
    }
}

/// The sentences of [`HooksFile::other_settings`] for the hooks file `value`,
/// without duplicates, in the order of [`Event::ALL`].
// sokf-implements: KIT-24_AC-10
fn ignored(value: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    for name in Event::ALL.map(wire::event_name) {
        let entries = list(&value["hooks"][name])
            .into_iter()
            .flat_map(|g| list(&g["hooks"]));
        for entry in entries {
            let is_command = entry.get("type").is_none_or(|t| t == "command");
            let Some(settings) = entry
                .as_object()
                .filter(|e| is_command && e.get("tool").is_none_or(Value::is_null))
            else {
                continue;
            };
            for (key, v) in settings {
                let why = if !SETTINGS.contains(&key.as_str()) {
                    "agent-harness-adapter doesn't know it"
                } else if key.starts_with("async") && !v.is_boolean() {
                    "its value is neither true nor false"
                } else {
                    continue;
                };
                let says = format!("`{key}` of a `{name}` hook has no effect: {why}");
                if !out.contains(&says) {
                    out.push(says);
                }
            }
        }
    }
    out
}

/// A tool's declared hooks as the tool's part in the hooks file at
/// `location`, for a harness that loads that file natively. `harness` is the
/// harness's id, which replaces `{harness}` in each command. The part
/// contains owned group entries under Claude Code's event names and
/// matchers, and each entry has `tool` (`KIT-24_AC-5`), so that dispatch
/// skips the entries and uninstall removes only them. A harness from outside
/// the library calls this function in its `render`. The part contains the
/// hooks of every event, a sub-agent's start and stop included, so the
/// harness's `Harness::hook_events` must list every event that the harness
/// runs from the file. An install notes each other event with hooks as one
/// that the harness doesn't run. The harness's `Harness::background_hooks`
/// must give the kinds of background hook that the harness runs from the
/// file, because an install leaves out the hooks of any other kind. A hook
/// limited to a named tool gets Claude Code's matcher for the tool, or is left
/// out when Claude Code has none, so the harness's `Harness::tool_matcher`
/// must give the same matcher as `Claude.tool_matcher(name)`.
// sokf-implements: KIT-24_AC-5
pub fn tool_part(
    integration: &Integration,
    tool: &str,
    harness: &str,
    location: &str,
) -> Result<Part> {
    let hooks: Vec<_> = integration.hooks().iter().collect();
    let owned = parts::owner(integration, &hooks)?;
    let mut ops = Vec::new();
    for event in Event::ALL {
        let mut groups: Vec<(Option<&str>, Vec<Value>)> = Vec::new();
        for h in hooks
            .iter()
            .filter(|h| h.event() == event && !parts::left_out(h, crate::claude::named_matcher))
        {
            let matcher = parts::tool_matcher(
                event,
                h,
                crate::claude::matcher,
                crate::claude::named_matcher,
            );
            let mut entry = serde_json::json!({ "type": "command", "command": h.command(harness), "tool": tool });
            if let Some(t) = h.timeout_value() {
                entry["timeout"] = parts::seconds(t);
            }
            if let Some(b) = h.background_value() {
                entry[b.setting()] = true.into();
            }
            match groups.iter_mut().find(|(m, _)| *m == matcher) {
                Some((_, es)) => es.push(entry),
                None => groups.push((matcher, vec![entry])),
            }
        }
        let groups = groups
            .into_iter()
            .map(|(m, es)| match m {
                Some(m) => serde_json::json!({ "matcher": m, "hooks": es }),
                None => serde_json::json!({ "hooks": es }),
            })
            .collect();
        ops.push(MergeOp::group_entries(
            ["hooks", wire::event_name(event)],
            "hooks",
            "command",
            owned.clone(),
            groups,
        ));
    }
    Ok(Part::merge(Item::Hooks.as_str(), location, ops))
}

/// The JSON Schema of a hooks file.
// sokf-implements: KIT-24_AC-6
#[cfg(feature = "schemars")]
pub fn schema() -> Value {
    let mut schema =
        serde_json::to_value(schemars::schema_for!(HooksFile)).expect("a schema serialises");
    schema["title"] = "AHA hooks file".into();
    schema
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    // sokf-tests: KIT-24_AC-1
    // sokf-tests: KIT-24_AC-4
    #[test]
    fn reads_claude_codes_format() {
        let f = HooksFile::parse(
            &json!({"hooks": {
                "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "guard.sh", "timeout": 5}]}],
                "Stop": [{"hooks": [{"type": "command", "command": "t", "tool": "sokf"}]}],
                "Notification": [{"hooks": [{"type": "command", "command": "n"}]}],
                "PostToolUse": [{"hooks": [{"type": "prompt", "prompt": "check"}]}]
            }})
            .to_string(),
            "h.json",
        )
        .unwrap();
        assert_eq!(f.events(), vec![Event::PreTool]);
        assert_eq!(f.groups(Event::PreTool)[0].matcher.as_deref(), Some("Bash"));
        assert_eq!(f.groups(Event::PreTool)[0].hooks[0].timeout, Some(5));
        let groups = f.groups(Event::SessionEnd);
        assert!(groups.is_empty(), "{groups:?}");
        assert_eq!(f.other_events(), vec!["Notification"]);
        assert_eq!(f.other_types(), 1);
        for (bad, says) in [
            ("nope", "h.json"),
            (r#"{"hooks": []}"#, "not a hooks file"),
            (
                r#"{"hooks": {"Stop": [{"matcher": "x"}]}}"#,
                "not a hooks file",
            ),
            (
                r#"{"hooks": {"Stop": [{"hooks": [{"type": "command"}]}]}}"#,
                "hooks.Stop[0].hooks[0]",
            ),
        ] {
            let e = HooksFile::parse(bad, "h.json").unwrap_err().to_string();
            assert!(e.contains(says), "{bad}: {e}");
        }
        assert_eq!(HooksFile::parse("{}", "h").unwrap(), HooksFile::default());
    }

    // sokf-tests: KIT-24_AC-8
    // sokf-tests: KIT-24_AC-9
    // sokf-tests: KIT-24_AC-10
    // sokf-tests: KIT_P-17
    #[test]
    fn background_entries_and_unknown_settings_are_told_apart() {
        let entry = |c: &str, more: Value| {
            let mut e = json!({"type": "command", "command": c});
            e.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            e
        };
        let f = HooksFile::parse(
            &json!({"hooks": {
                "Stop": [
                    {"hooks": [
                        entry("a", json!({"async": true})),
                        entry("b", json!({"async": false, "asyncRewake": false, "if": "x"})),
                        entry("mine", json!({"async": true, "tool": "t", "args": []})),
                    ]},
                    {"matcher": "x", "hooks": [
                        entry("c", json!({"async": true, "asyncRewake": true})),
                        entry("d", json!({"async": "yes", "if": "y"})),
                        entry("e", json!({"async": true, "args": []})),
                        {"type": "prompt", "prompt": "p", "model": "m"},
                    ]},
                ],
                "Notification": [{"hooks": [entry("n", json!({"if": "x"}))]}],
            }})
            .to_string(),
            "h.json",
        )
        .unwrap();
        let commands = |kind| -> Vec<&str> {
            f.entries(Event::Stop, kind)
                .map(|(_, e)| e.command.as_deref().unwrap())
                .collect()
        };
        assert_eq!(commands(None), ["b", "d"]);
        assert_eq!(commands(Some(Background::Run)), ["a", "e"]);
        assert_eq!(commands(Some(Background::Wake)), ["c"]);
        assert_eq!(f.entries(Event::PreTool, None).count(), 0);
        assert_eq!(
            f.other_settings(),
            [
                "`if` of a `Stop` hook has no effect: agent-harness-adapter doesn't know it",
                "`async` of a `Stop` hook has no effect: its value is neither true nor false",
                "`args` of a `Stop` hook has no effect: agent-harness-adapter doesn't know it",
            ]
        );
        // The written text lacks the settings without an effect, but the file
        // read from it is still equal to the first one.
        let text = serde_json::to_string(&f).unwrap();
        assert_eq!(HooksFile::parse(&text, "h.json").unwrap(), f);
    }

    // sokf-tests: KIT-24_AC-5
    // sokf-tests: KIT-11_AC-12
    #[test]
    fn a_tools_part_has_the_background_setting() {
        use crate::integration::Hook;
        let i = Integration::new()
            .hook(Hook::new(Event::Stop, "t a").background(Background::Run))
            .hook(Hook::new(Event::Stop, "t b").background(Background::Wake));
        let part = tool_part(&i, "t", "x", ".agents/hooks.json").unwrap();
        let stop = part
            .ops()
            .iter()
            .map(MergeOp::value)
            .find(|v| v.as_array().is_some_and(|a| !a.is_empty()))
            .unwrap();
        assert_eq!(
            stop,
            &json!([{"hooks": [
                {"type": "command", "command": "t a", "tool": "t", "async": true},
                {"type": "command", "command": "t b", "tool": "t", "asyncRewake": true},
            ]}])
        );
    }

    // sokf-tests: KIT-24_AC-6
    #[cfg(feature = "schemars")]
    #[test]
    fn the_schema_names_the_hooks_file() {
        let s = schema();
        assert_eq!(s["title"], "AHA hooks file");
        assert!(s["properties"]["hooks"].is_object());
    }

    #[test]
    fn a_missing_file_is_none() {
        let dir = std::env::temp_dir().join(format!("aha-hooks-file-{}", std::process::id()));
        assert_eq!(HooksFile::read(&dir.join("none.json")).unwrap(), None);
    }

    fn files() -> impl Strategy<Value = HooksFile> {
        let entry = (
            "[a-z ]{1,10}",
            proptest::option::of(1u64..100),
            proptest::option::of("[a-z]{1,5}"),
            any::<(bool, bool)>(),
        )
            .prop_map(|(c, timeout, tool, (run_async, async_rewake))| Entry {
                timeout,
                tool,
                run_async,
                async_rewake,
                ..Entry::command(c)
            });
        let group = (
            proptest::option::of("[A-Za-z|]{0,8}"),
            proptest::collection::vec(entry, 1..3),
        )
            .prop_map(|(matcher, hooks)| Group { matcher, hooks });
        let event = proptest::sample::select(Event::ALL.map(wire::event_name).to_vec());
        proptest::collection::btree_map(
            event.prop_map(String::from),
            proptest::collection::vec(group, 0..3),
            0..4,
        )
        .prop_map(|hooks| HooksFile {
            hooks,
            ..HooksFile::default()
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]
        // sokf-tests: KIT_P-17
        #[test]
        fn hooks_files_round_trip(f in files()) {
            let text = serde_json::to_string(&f).unwrap();
            prop_assert_eq!(&HooksFile::parse(&text, "h").unwrap(), &f);
            let want: Vec<Event> = Event::ALL
                .into_iter()
                .filter(|e| f.groups(*e).iter().flat_map(|g| &g.hooks).any(|x| x.tool.is_none()))
                .collect();
            prop_assert_eq!(f.events(), want);
        }
    }
}
