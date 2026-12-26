//! What `install`, `uninstall`, and `status` report.

use std::path::PathBuf;

use serde::Serialize;

use crate::{
    fs::{one_line, push_line},
    harness::{Scope, State},
    integration::Item,
};

// sokf:begin result
// sokf:begin action
/// What install or uninstall did to a part.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Action {
    /// Written where nothing was.
    Created,
    /// A `file` part's files written again, or some of them removed because
    /// the tool no longer declares them.
    Rewrote,
    /// A region or merge part written into the existing file, some of a merge
    /// part's entries removed because the tool no longer declares them, or an
    /// external part written again.
    Updated,
    /// Removed by uninstall, or by install because the tool no longer writes
    /// the part at that path.
    Removed,
    /// Left by uninstall because other installed harnesses, named in `by`,
    /// still read it.
    Kept,
}
// sokf:end action

impl Action {
    /// The action's word in a report.
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Created => "created",
            Action::Rewrote => "rewrote",
            Action::Updated => "updated",
            Action::Removed => "removed",
            Action::Kept => "kept",
        }
    }
}

// sokf:begin part-result
/// One line of the report.
// sokf-implements: KIT-4_AC-3
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct PartResult {
    /// The part's name.
    pub part: String,
    /// The part's state before any write.
    pub state: State,
    /// What `install` or `uninstall` did, or `None` when the part was left
    /// as found, and always for `status`. The JSON leaves it out when it is
    /// `None`.
    // `default` makes the key optional in the schema, and serialisation
    // leaves the key out when the value is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schemars", schemars(with = "Action"))]
    pub action: Option<Action>,
    /// The part's path, relative to the root and `/`-separated, the location
    /// of an external part, or the location that covers a shared part. The
    /// path is a whole path when a variable, such as `CLAUDE_CONFIG_DIR`,
    /// moved the harness's folder out of the root. When the only change that
    /// a run makes, or would make, to a part is the removal of its earlier
    /// copy at another place, this is the path of that copy.
    pub path: String,
    /// The harness that writes a shared part, or, for a part that uninstall
    /// kept, the harnesses that still use it. The JSON leaves it out when it
    /// is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schemars", schemars(with = "String"))]
    pub by: Option<String>,
    /// Whether the shared part is in place: its harness loads the item's
    /// source, `path`, where it is. The JSON leaves it out when it is false.
    // `KIT-19_AC-8` defines when a part is in place.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_place: bool,
}
// sokf:end part-result

impl PartResult {
    /// Whether this run wrote the part: created, rewrote, or updated it.
    pub fn wrote(&self) -> bool {
        matches!(
            self.action,
            Some(Action::Created | Action::Rewrote | Action::Updated)
        )
    }

    /// Whether this run wrote or removed the part.
    pub fn changed(&self) -> bool {
        self.wrote() || self.action == Some(Action::Removed)
    }

    /// The part's word in the report: its action, or else its state.
    pub fn verb(&self) -> &'static str {
        self.action
            .map_or_else(|| self.state.as_str(), Action::as_str)
    }

    /// One line of text: `<verb> <path> (<part>)`, with the verb padded to
    /// seven columns. A part in place ends with `(<part>, in place)`, a
    /// shared part gives its writer with `(<part>, by <harness>)`, and a
    /// part kept by uninstall gives its users with
    /// `(<part>, used by <harnesses>)`. The line is escaped as
    /// [`one_line`] says.
    pub fn to_line(&self) -> String {
        let how = match (&self.by, self.action) {
            _ if self.in_place => ", in place".to_string(),
            (Some(by), Some(Action::Kept)) => format!(", used by {by}"),
            (Some(by), _) => format!(", by {by}"),
            (None, _) => String::new(),
        };
        one_line(&format!(
            "{:<7} {} ({}{how})",
            self.verb(),
            self.path,
            self.part
        ))
    }
}

// sokf:begin results
/// The outcome for one harness.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct HarnessResult {
    /// The harness id.
    pub harness: String,
    /// One entry for each part, in the order of the profile, and then one
    /// for each part that the tool no longer declares but of which the run
    /// found something left.
    pub parts: Vec<PartResult>,
    /// The integration's items that the harness doesn't support at the
    /// scope.
    pub unsupported: Vec<Item>,
    /// Notes for the user, such as what the user still has to do, or a
    /// removal that no entry of `parts` gives.
    pub notes: Vec<String>,
    /// The companion files that an install would still create, such as
    /// Claude Code's `CLAUDE.md` that imports `AGENTS.md`. The harnesses are
    /// in sync only when no harness has any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<String>,
}

/// The outcome of install, uninstall, or status.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct InstallResult {
    /// The scope.
    pub scope: Scope,
    /// The root directory, to which the paths are relative.
    pub root: PathBuf,
    /// One entry for each harness named, in the tool's order.
    pub harnesses: Vec<HarnessResult>,
    /// Warnings for the user, such as about content that an agent might
    /// load twice, or about hooks that don't run.
    pub warnings: Vec<String>,
    /// The sources that don't exist. The JSON leaves it out when it is empty.
    // `KIT-17_AC-8` promises this list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<MissingSource>,
    /// The list of harnesses that the run wrote into the config. The JSON
    /// leaves it out when the run changed no list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schemars", schemars(with = "HarnessList"))]
    pub list: Option<HarnessList>,
    /// The harnesses in which a status found the setup, but which the
    /// config's list leaves out. The harnesses are in sync only when there are
    /// none, and the JSON then leaves out the field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_listed: Vec<String>,
    /// The harnesses on the config's list in which a status didn't find the
    /// setup. The harnesses are in sync only when there are none, and the JSON
    /// then leaves out the field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_installed: Vec<String>,
    /// Whether an uninstall left content that the tool no longer declares,
    /// because someone changed it. The result reports such content only in a
    /// warning.
    #[serde(skip)]
    pub(crate) left_changed: bool,
}

/// The list of the harnesses that a project uses, as a run wrote it.
// sokf-implements: KIT-4_AC-6
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct HarnessList {
    /// The config's path, relative to the root, after `~/` at the user scope.
    pub config: String,
    /// The harness ids, in the list's order.
    pub harnesses: Vec<String>,
}

impl HarnessList {
    /// The line of the report: `list: <ids> (<config>)`, with `none` for an
    /// empty list.
    pub(crate) fn to_line(&self) -> String {
        let ids = if self.harnesses.is_empty() {
            "none".to_string()
        } else {
            self.harnesses.join(", ")
        };
        format!("list: {ids} ({})", self.config)
    }
}

/// A source that doesn't exist, so that its item gets nothing.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct MissingSource {
    /// The item.
    pub item: Item,
    /// The source's path, relative to the root when the source is under it.
    pub path: String,
}
// sokf:end results
// sokf:end result

impl InstallResult {
    /// The JSON Schema of the result's JSON (`--json`).
    #[cfg(feature = "schemars")]
    pub fn schema() -> serde_json::Value {
        let mut s = serde_json::to_value(schemars::schema_for!(InstallResult))
            .expect("a schema serialises");
        s["title"] = "AHA install result".into();
        s
    }

    /// The result of the harness `id`.
    pub fn harness(&self, id: &str) -> Option<&HarnessResult> {
        self.harnesses.iter().find(|h| h.harness == id)
    }

    /// The report as text. It starts, for each harness, with `<id>:`, one line
    /// for each part, and the lines `unsupported: <items>` and
    /// `note: <text>`. The lines `warning: <text>` follow, and then the lines
    /// `missing source: <path> (<item>)`. The last lines are
    /// `not listed: <ids>`, `not installed: <ids>`, and
    /// `list: <ids> (<config>)`, each only when the result has it. Each line is
    /// escaped as [`one_line`] says, so that a path or a name from a clone
    /// can't add a line or change the terminal.
    // sokf-implements: KIT-4_AC-4
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for h in &self.harnesses {
            push_line(&mut out, &format!("{}:", h.harness));
            for p in &h.parts {
                push_line(&mut out, &format!("  {}", p.to_line()));
            }
            if !h.unsupported.is_empty() {
                let items: Vec<&str> = h.unsupported.iter().map(|i| i.as_str()).collect();
                push_line(&mut out, &format!("  unsupported: {}", items.join(", ")));
            }
            for n in &h.notes {
                push_line(&mut out, &format!("  note: {n}"));
            }
        }
        for w in &self.warnings {
            push_line(&mut out, &format!("warning: {w}"));
        }
        for m in &self.missing {
            push_line(
                &mut out,
                &format!("missing source: {} ({})", m.path, m.item),
            );
        }
        for (label, ids) in [
            ("not listed", &self.not_listed),
            ("not installed", &self.not_installed),
        ] {
            if !ids.is_empty() {
                push_line(&mut out, &format!("{label}: {}", ids.join(", ")));
            }
        }
        if let Some(list) = &self.list {
            push_line(&mut out, &list.to_line());
        }
        out
    }

    /// The result of an install, with `earlier`, the harnesses of an uninstall
    /// that ran just before it. A part in both results appears once, with the
    /// state that it had before both runs, and with the action of the uninstall
    /// when the install had nothing to do.
    // sokf-implements: AHA-8_AC-9
    pub(crate) fn with_earlier(mut self, earlier: Vec<HarnessResult>) -> Self {
        for before in earlier {
            let mut own = self.harnesses.iter_mut();
            let Some(after) = own.find(|h| h.harness == before.harness) else {
                self.harnesses.push(before);
                continue;
            };
            for part in before.parts {
                match after.parts.iter_mut().find(|p| p.part == part.part) {
                    Some(own) => {
                        own.state = part.state;
                        own.action = own.action.or(part.action);
                    }
                    None => after.parts.push(part),
                }
            }
            for note in before.notes {
                if !after.notes.contains(&note) {
                    after.notes.push(note);
                }
            }
        }
        self
    }

    /// Whether a part edited by hand was left as found, or an uninstall left
    /// changed content of the tool (`KIT-28_AC-6`).
    pub(crate) fn edited_left(&self) -> bool {
        self.left_changed
            || self
                .harnesses
                .iter()
                .flat_map(|h| &h.parts)
                .any(|p| p.state == State::Edited && !p.changed())
    }

    /// Whether every part reported is current, shared, in place, or
    /// skipped, no harness has a pending companion file, and the setup is in
    /// exactly the harnesses that the config lists, so that `install` has
    /// nothing to do (`KIT-5_AC-3`, `KIT-5_AC-4`, `KIT-5_AC-5`).
    // sokf-implements: KIT-5_AC-3
    // sokf-implements: KIT-5_AC-5
    pub fn in_sync(&self) -> bool {
        self.harnesses
            .iter()
            .flat_map(|h| &h.parts)
            .all(|p| matches!(p.state, State::Current | State::Shared | State::Skipped))
            && self.harnesses.iter().all(|h| h.pending.is_empty())
            && self.not_listed.is_empty()
            && self.not_installed.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn part(name: &str, state: State, action: Option<Action>, path: &str) -> PartResult {
        PartResult {
            part: name.into(),
            state,
            action,
            path: path.into(),
            by: None,
            in_place: false,
        }
    }

    // sokf-tests: KIT-4_AC-3
    // sokf-tests: KIT-4_AC-4
    #[test]
    fn text_and_json_carry_the_same_content() {
        let r = InstallResult {
            missing: Vec::new(),
            list: None,
            not_listed: Vec::new(),
            not_installed: Vec::new(),
            left_changed: false,
            scope: Scope::Project,
            root: "/r".into(),
            harnesses: vec![
                HarnessResult {
                    harness: "claude".into(),
                    parts: vec![
                        part(
                            "hooks",
                            State::Absent,
                            Some(Action::Created),
                            ".claude/settings.json",
                        ),
                        part("instructions", State::Edited, None, "CLAUDE.md"),
                    ],
                    unsupported: vec![],
                    notes: vec![],
                    pending: vec![],
                },
                HarnessResult {
                    harness: "codex".into(),
                    parts: vec![PartResult {
                        by: Some("pi".into()),
                        ..part("instructions", State::Shared, None, "AGENTS.md")
                    }],
                    unsupported: vec![Item::Permissions, Item::Commands],
                    notes: vec!["approve the hooks in /hooks".into()],
                    pending: vec![],
                },
            ],
            warnings: vec![
                "copilot might load the instructions twice: CLAUDE.md, AGENTS.md".into(),
            ],
        };
        assert_eq!(
            r.to_text(),
            "claude:\n  created .claude/settings.json (hooks)\n  edited  CLAUDE.md (instructions)\ncodex:\n  shared  AGENTS.md (instructions, by pi)\n  unsupported: permissions, commands\n  note: approve the hooks in /hooks\nwarning: copilot might load the instructions twice: CLAUDE.md, AGENTS.md\n"
        );
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            serde_json::json!({
                "scope": "project",
                "root": "/r",
                "harnesses": [
                    {
                        "harness": "claude",
                        "parts": [
                            {"part": "hooks", "state": "absent", "action": "created", "path": ".claude/settings.json"},
                            {"part": "instructions", "state": "edited", "path": "CLAUDE.md"}
                        ],
                        "unsupported": [],
                        "notes": []
                    },
                    {
                        "harness": "codex",
                        "parts": [{"part": "instructions", "state": "shared", "path": "AGENTS.md", "by": "pi"}],
                        "unsupported": ["permissions", "commands"],
                        "notes": ["approve the hooks in /hooks"]
                    }
                ],
                "warnings": ["copilot might load the instructions twice: CLAUDE.md, AGENTS.md"]
            })
        );
        assert_eq!(r.harness("codex").unwrap().parts.len(), 1);
        assert!(r.harness("pi").is_none());
    }

    // sokf-tests: KIT-4_AC-6
    // sokf-tests: KIT-5_AC-5
    #[test]
    fn the_list_and_what_differs_from_it_are_reported() {
        let mut r = InstallResult {
            scope: Scope::Project,
            root: "/r".into(),
            harnesses: vec![],
            warnings: vec![],
            missing: vec![],
            list: None,
            not_listed: vec![],
            not_installed: vec![],
            left_changed: false,
        };
        assert!(r.in_sync());
        assert_eq!(r.to_text(), "");
        r.list = Some(HarnessList {
            config: ".agents/agent-harness-adapter.toml".into(),
            harnesses: vec!["claude".into(), "cursor".into()],
        });
        assert!(r.in_sync());
        r.not_listed = vec!["codex".into()];
        assert!(!r.in_sync());
        r.not_installed = vec!["cursor".into()];
        assert_eq!(
            r.to_text(),
            "not listed: codex\nnot installed: cursor\nlist: claude, cursor (.agents/agent-harness-adapter.toml)\n"
        );
        r.not_listed.clear();
        assert!(!r.in_sync());
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            serde_json::json!({
                "scope": "project",
                "root": "/r",
                "harnesses": [],
                "warnings": [],
                "list": {
                    "config": ".agents/agent-harness-adapter.toml",
                    "harnesses": ["claude", "cursor"]
                },
                "not_installed": ["cursor"]
            })
        );
        r.list.as_mut().unwrap().harnesses.clear();
        assert!(r.to_text().contains("\nlist: none ("));
    }

    #[cfg(feature = "schemars")]
    #[test]
    fn the_schema_describes_the_json() {
        let schema = InstallResult::schema();
        assert_eq!(schema["title"], "AHA install result");
        let part = &schema["$defs"]["PartResult"];
        let required: Vec<_> = part["required"].as_array().unwrap().iter().collect();
        assert!(required.contains(&&serde_json::json!("state")));
        assert!(!required.contains(&&serde_json::json!("action")));
        assert!(!required.contains(&&serde_json::json!("by")));
        // `action` and `by` are left out when absent, never `null`.
        assert!(
            !part["properties"]["action"].to_string().contains("null"),
            "{part}"
        );
        assert!(
            !part["properties"]["by"].to_string().contains("null"),
            "{part}"
        );
        let text = schema.to_string();
        assert!(
            !text.contains("[`"),
            "rustdoc links leak into the schema: {text}"
        );
        let state = schema["$defs"]["State"].to_string();
        for word in ["skipped", "shared", "absent", "current", "stale", "edited"] {
            assert!(state.contains(&format!("\"{word}\"")), "{state}");
        }
    }

    /// The result of a run, with `text` in every place that a clone can fill.
    fn result(text: &str) -> InstallResult {
        let odd = || text.to_string();
        let shared = |action, in_place| PartResult {
            by: Some(odd()),
            in_place,
            ..part(text, State::Shared, action, text)
        };
        InstallResult {
            scope: Scope::Project,
            root: "/r".into(),
            harnesses: vec![HarnessResult {
                harness: "claude".into(),
                parts: vec![
                    part(text, State::Current, None, text),
                    shared(None, false),
                    shared(None, true),
                    shared(Some(Action::Kept), false),
                ],
                unsupported: vec![],
                notes: vec![odd()],
                pending: vec![],
            }],
            warnings: vec![odd()],
            missing: vec![MissingSource {
                item: Item::Skills,
                path: odd(),
            }],
            list: Some(HarnessList {
                config: odd(),
                harnesses: vec![odd()],
            }),
            not_listed: vec![odd()],
            not_installed: vec![odd()],
            left_changed: false,
        }
    }

    proptest! {
        // sokf-tests: KIT-4_AC-4
        #[test]
        fn no_text_adds_a_line_or_a_control_character(text in any::<String>()) {
            let r = result(&text);
            let lines: Vec<String> = r.to_text().split('\n').map(String::from).collect();
            prop_assert_eq!(lines.len(), result("a").to_text().split('\n').count());
            for line in &lines {
                prop_assert!(!line.contains(char::is_control), "{line:?}");
            }
            for p in &r.harnesses[0].parts {
                let line = format!("  {}", p.to_line());
                prop_assert!(lines.contains(&line), "{line:?}");
            }
            let json = serde_json::to_value(&r).unwrap();
            prop_assert_eq!(&json["warnings"][0], &serde_json::json!(text));
        }
    }
}
