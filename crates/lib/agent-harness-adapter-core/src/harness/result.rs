//! What `install`, `uninstall`, and `status` report.

use std::{fmt::Write as _, path::PathBuf};

use serde::Serialize;

use crate::{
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
    /// A `file` part's files written again.
    Rewrote,
    /// A region or merge part written into the existing file, or an
    /// external part written again.
    Updated,
    /// Removed by uninstall.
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
    /// of an external part, or the location that covers a shared part.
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
    /// `(<part>, used by <harnesses>)`.
    pub fn to_line(&self) -> String {
        if self.in_place {
            return format!("{:<7} {} ({}, in place)", self.verb(), self.path, self.part);
        }
        match (&self.by, self.action) {
            (Some(by), Some(Action::Kept)) => {
                format!(
                    "{:<7} {} ({}, used by {by})",
                    self.verb(),
                    self.path,
                    self.part
                )
            }
            (Some(by), _) => format!("{:<7} {} ({}, by {by})", self.verb(), self.path, self.part),
            (None, _) => format!("{:<7} {} ({})", self.verb(), self.path, self.part),
        }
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
    /// One entry for each part, in the order of the profile.
    pub parts: Vec<PartResult>,
    /// The integration's items that the harness doesn't support at the
    /// scope.
    pub unsupported: Vec<Item>,
    /// What the user still has to do.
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

    /// The report as text: for each harness, `<id>:`, one line for each
    /// part, and the lines `unsupported: <items>` and `note: <text>`; then
    /// the lines `warning: <text>`; then the lines
    /// `missing source: <path> (<item>)`.
    // sokf-implements: KIT-4_AC-4
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for h in &self.harnesses {
            let _ = writeln!(out, "{}:", h.harness);
            for p in &h.parts {
                let _ = writeln!(out, "  {}", p.to_line());
            }
            if !h.unsupported.is_empty() {
                let items: Vec<&str> = h.unsupported.iter().map(|i| i.as_str()).collect();
                let _ = writeln!(out, "  unsupported: {}", items.join(", "));
            }
            for n in &h.notes {
                let _ = writeln!(out, "  note: {n}");
            }
        }
        for w in &self.warnings {
            let _ = writeln!(out, "warning: {w}");
        }
        for m in &self.missing {
            let _ = writeln!(out, "missing source: {} ({})", m.path, m.item);
        }
        out
    }

    /// Whether a part edited by hand was left as found (`KIT-28_AC-6`).
    pub(crate) fn edited_left(&self) -> bool {
        self.harnesses
            .iter()
            .flat_map(|h| &h.parts)
            .any(|p| p.state == State::Edited && !p.changed())
    }

    /// Whether every part reported is current, shared, in place, or
    /// skipped, and no harness has a pending companion file, so that
    /// `install` has nothing to do (`KIT-5_AC-3`, `KIT-5_AC-4`).
    // sokf-implements: KIT-5_AC-3
    pub fn in_sync(&self) -> bool {
        self.harnesses
            .iter()
            .flat_map(|h| &h.parts)
            .all(|p| matches!(p.state, State::Current | State::Shared | State::Skipped))
            && self.harnesses.iter().all(|h| h.pending.is_empty())
    }
}

#[cfg(test)]
mod tests {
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
            warnings: vec!["copilot may load the instructions twice: CLAUDE.md, AGENTS.md".into()],
        };
        assert_eq!(
            r.to_text(),
            "claude:\n  created .claude/settings.json (hooks)\n  edited  CLAUDE.md (instructions)\ncodex:\n  shared  AGENTS.md (instructions, by pi)\n  unsupported: permissions, commands\n  note: approve the hooks in /hooks\nwarning: copilot may load the instructions twice: CLAUDE.md, AGENTS.md\n"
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
                "warnings": ["copilot may load the instructions twice: CLAUDE.md, AGENTS.md"]
            })
        );
        assert_eq!(r.harness("codex").unwrap().parts.len(), 1);
        assert!(r.harness("pi").is_none());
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
}
