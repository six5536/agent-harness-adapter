//! The hooks and the denied commands of an integration left out of a
//! harness's files, and the notes that say so.

use crate::{
    harness::{Harness, Profile},
    hook::Event,
    integration::{Integration, Item},
};

/// What a harness that takes hooks leaves out of the integration's hooks,
/// and what any harness leaves out of the integration's denied commands.
#[derive(Debug, Default)]
pub(super) struct Missed {
    /// The hook events of the integration that the harness doesn't run.
    events: Vec<Event>,
    /// Claude Code's names for the tools, named by the integration's hooks
    /// at pre tool and post tool, for which the harness has no matcher.
    tools: Vec<String>,
    /// Whether the integration has denied commands and the harness takes
    /// none.
    denied: bool,
}

impl Missed {
    /// What `harness` leaves out of the hooks of `integration`, when its
    /// `profile` has a hooks part, and of the denied commands of
    /// `integration`, when `harness` takes none.
    pub(super) fn of(harness: &dyn Harness, integration: &Integration, profile: &Profile) -> Self {
        let mut missed = Missed {
            denied: !integration.denied_commands().is_empty() && !harness.takes_denied_commands(),
            ..Missed::default()
        };
        if profile.part(Item::Hooks.as_str()).is_none() {
            return missed;
        }
        for h in integration.hooks() {
            let e = h.event();
            if !harness.hook_events().contains(&e) {
                if !missed.events.contains(&e) {
                    missed.events.push(e);
                }
                continue;
            }
            if let Some(name) = h.tool_name()
                && h.left_out_by(harness)
                && !missed.tools.iter().any(|t| t == name)
            {
                missed.tools.push(name.to_string());
            }
        }
        missed
    }

    /// The notes about what the harness `id` leaves out: first the hook
    /// events that it doesn't run, then the tools that it has no matcher
    /// for, then the denied commands.
    // sokf-implements: KIT-20_AC-2
    // sokf-implements: KIT-20_AC-3
    // sokf-implements: KIT-20_AC-4
    pub(super) fn notes(&self, id: &str) -> Vec<String> {
        let mut notes = Vec::new();
        if !self.events.is_empty() {
            let events: Vec<&str> = self.events.iter().map(|e| e.as_str()).collect();
            notes.push(format!(
                "{id} runs no {} hooks: they are left out of its files",
                events.join(", ")
            ));
        }
        match self.tools.as_slice() {
            [] => {}
            [tool] => notes.push(format!(
                "{id} has no matcher for the tool {tool}: the hooks limited to it are left out of its files"
            )),
            tools => notes.push(format!(
                "{id} has no matcher for the tools {}: the hooks limited to them are left out of its files",
                tools.join(", ")
            )),
        }
        if self.denied {
            notes.push(format!(
                "{id} takes no denied commands: they are left out of its files"
            ));
        }
        notes
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{
        harness::{Context, Scope, builtin},
        integration::Hook,
        test_support::temp_dir,
    };

    fn handback() -> Integration {
        Integration::new()
            .hook(Hook::new(Event::PreTool, "t handback {harness}").tool("SubagentHandback"))
            .hook(Hook::new(Event::PostTool, "t after {harness}").tool("SubagentHandback"))
            .hook(Hook::new(Event::PreTool, "t other {harness}").tool("odd_name"))
            .hook(Hook::new(Event::PreCompact, "t compact {harness}"))
    }

    // sokf-tests: KIT-11_AC-10
    #[test]
    fn only_a_harness_with_a_matcher_installs_a_named_tools_hook() {
        let dir = temp_dir("missed-named");
        let integration = handback();
        for h in builtin() {
            if !h.scopes().contains(&Scope::Project) {
                continue;
            }
            let cx = Context::new("t", Scope::Project, &dir, None);
            let parts = format!("{:?}", h.render(&integration, &cx).unwrap());
            // A filled command contains the harness id, unlike a hook's
            // entry match.
            let has = |c: &str| parts.contains(&format!("{c} {}", h.id()));
            assert_eq!(has("t handback"), h.id() == "claude", "{}", h.id());
            assert_eq!(has("t after"), h.id() == "claude", "{}", h.id());
            assert!(!has("t other"), "{}", h.id());
            assert!(has("t compact") || h.id() != "claude", "{}", h.id());
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    // sokf-tests: KIT-20_AC-2
    // sokf-tests: KIT-20_AC-3
    #[test]
    fn the_notes_name_the_events_then_the_tools() {
        let dir = temp_dir("missed-notes");
        let integration = handback();
        let cx = Context::new("t", Scope::Project, &dir, None);
        let notes = |h: &dyn Harness| {
            let profile = Profile::new(h.render(&integration, &cx).unwrap());
            Missed::of(h, &integration, &profile).notes(h.id())
        };
        assert_eq!(
            notes(&crate::claude::Claude),
            [
                "claude has no matcher for the tool odd_name: the hooks limited to it are left out of its files"
            ]
        );
        assert_eq!(
            notes(&crate::devin::Devin),
            [
                "devin runs no pre-compact hooks: they are left out of its files",
                "devin has no matcher for the tools SubagentHandback, odd_name: the hooks limited to them are left out of its files",
            ]
        );
        // A harness without a hooks part leaves nothing out.
        let none = Missed::of(
            &crate::agents_md::AgentsMd,
            &integration,
            &Profile::new(Vec::new()),
        );
        assert_eq!(none.notes("agents"), Vec::<String>::new());
        fs::remove_dir_all(&dir).unwrap();
    }

    // sokf-tests: KIT-17_AC-1
    // sokf-tests: KIT-20_AC-4
    #[test]
    fn only_a_harness_that_takes_denied_commands_writes_them() {
        let dir = temp_dir("missed-denied");
        let takes = ["claude", "opencode", "kilo", "qwen", "devin"];
        let both = Integration::new()
            .allow_command("t")
            .deny_command("t trust");
        let alone = Integration::new().deny_command("t trust");
        for h in builtin() {
            assert_eq!(
                h.takes_denied_commands(),
                takes.contains(&h.id()),
                "{}",
                h.id()
            );
            for scope in h.scopes().iter().copied() {
                let cx = Context::new("t", scope, &dir, Some(dir.clone()));
                for integration in [&both, &alone] {
                    let parts = h.render(integration, &cx).unwrap();
                    let at = format!("{} at {scope}", h.id());
                    let written = format!("{parts:?}").contains("t trust");
                    assert_eq!(written, h.takes_denied_commands(), "{at}");
                    // A permissions part always has a rule to write.
                    if let Some(p) = parts.iter().find(|p| p.name() == "permissions") {
                        assert!(!p.ops().is_empty(), "{at}");
                    }
                    let note = format!(
                        "{} takes no denied commands: they are left out of its files",
                        h.id()
                    );
                    let notes =
                        Missed::of(h.as_ref(), integration, &Profile::new(parts)).notes(h.id());
                    assert_eq!(notes.contains(&note), !h.takes_denied_commands(), "{at}");
                }
            }
            // Without denied commands, no harness gets the note.
            let cx = Context::new("t", h.scopes()[0], &dir, Some(dir.clone()));
            let plain = Integration::new().allow_command("t");
            let profile = Profile::new(h.render(&plain, &cx).unwrap());
            assert_eq!(
                Missed::of(h.as_ref(), &plain, &profile).notes(h.id()),
                Vec::<String>::new(),
                "{}",
                h.id()
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
