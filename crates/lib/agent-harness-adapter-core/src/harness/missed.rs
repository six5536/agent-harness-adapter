//! The hooks and the denied commands of an integration left out of a
//! harness's files, and the notes that say so.

use std::borrow::Cow;

use crate::{
    harness::{Context, Harness, Part},
    hook::Event,
    integration::{Background, Integration, Item},
};

/// The integration that `harness` renders: `integration` without each
/// background hook of a kind that the harness lacks at the hook's event. A
/// harness that doesn't know the setting, such as one from outside the
/// library, would install the hook as an ordinary one, which the agent waits
/// for.
// sokf-implements: KIT-11_AC-13
// sokf-implements: KIT-18_AC-5
pub(super) fn rendered<'a>(
    harness: &dyn Harness,
    integration: &'a Integration,
) -> Cow<'a, Integration> {
    integration.without_hooks(|h| h.waits_in(harness))
}

/// The hooks part that `harness` would have at `cx` if [`rendered`] left out
/// no background hook. `None` when it leaves none out, or when the harness
/// renders no hooks part. A version up to 0.7.1 could have written those
/// background hooks as ordinary ones.
// sokf-implements: KIT-30_AC-11
pub(super) fn whole_hooks(
    harness: &dyn Harness,
    integration: &Integration,
    cx: &Context,
) -> Option<Part> {
    if !integration.hooks().iter().any(|h| h.waits_in(harness)) {
        return None;
    }
    let parts = harness.render(integration, cx).ok()?;
    let part = parts
        .into_iter()
        .find(|p| p.name() == Item::Hooks.as_str())?;
    Some(part.relocated(|l| cx.location(l)))
}

/// Whether `harness` takes hooks at `cx`, found by rendering an example hook,
/// because an integration from which [`rendered`] left out every hook doesn't
/// show it.
pub(super) fn takes_hooks(harness: &dyn Harness, cx: &Context) -> bool {
    harness
        .render(&Integration::example(Item::Hooks), cx)
        .is_ok_and(|parts| parts.iter().any(|p| p.name() == Item::Hooks.as_str()))
}

/// What a harness that takes hooks leaves out of the integration's hooks,
/// and what any harness leaves out of the integration's denied commands.
#[derive(Debug, Default)]
pub(super) struct Missed {
    /// The hook events of the integration that the harness doesn't run.
    events: Vec<Event>,
    /// Claude Code's names for the tools, named by the integration's hooks
    /// at pre tool and post tool, for which the harness has no matcher.
    tools: Vec<String>,
    /// The background hooks of a kind that the harness lacks at their event:
    /// the event, the kind, and the command of each, or no command when the note
    /// can't show it.
    background: Vec<(Event, Background, Option<String>)>,
    /// Whether the integration has denied commands and the harness takes
    /// none.
    denied: bool,
}

impl Missed {
    /// What `harness` leaves out of the hooks and the denied commands of
    /// `integration`. `unsupported` lists the items that the harness doesn't
    /// take. If it includes the hooks, the result has no hooks. `private` says
    /// whether a hook comes from a file whose text the run can't show, and then
    /// the result has no command of any hook.
    pub(super) fn of(
        harness: &dyn Harness,
        integration: &Integration,
        unsupported: &[Item],
        private: bool,
    ) -> Self {
        let mut missed = Missed {
            denied: !integration.denied_commands().is_empty() && !harness.takes_denied_commands(),
            ..Missed::default()
        };
        if unsupported.contains(&Item::Hooks) {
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
                && h.unmatched_by(harness)
                && !missed.tools.iter().any(|t| t == name)
            {
                missed.tools.push(name.to_string());
            }
            if let Some(kind) = h.background_value().filter(|_| h.waits_in(harness)) {
                let command = (!private).then(|| h.noted_command(harness.id()));
                let hook = (e, kind, command);
                if !missed.background.contains(&hook) {
                    missed.background.push(hook);
                }
            }
        }
        missed
    }

    /// The notes about what the harness `id` leaves out: first the hook
    /// events that it doesn't run, then the tools that it has no matcher
    /// for, then each background hook of a kind that it lacks, then the denied
    /// commands.
    // sokf-implements: KIT-20_AC-2
    // sokf-implements: KIT-20_AC-3
    // sokf-implements: KIT-20_AC-4
    // sokf-implements: KIT-20_AC-5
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
        for (event, kind, command) in &self.background {
            let lacks = match kind {
                Background::Run => "runs no background hooks",
                Background::Wake => "has no hooks that wake the agent",
            };
            let hook = match command {
                Some(command) => format!("`{command}`"),
                None => "a hook from outside the repository".to_string(),
            };
            notes.push(format!(
                "{id} {lacks} at {event}: {hook} is left out of its files"
            ));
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
        harness::{Scope, builtin, install::profile},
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
            let (_, unsupported) = profile(h, &integration, &cx).unwrap();
            Missed::of(h, &integration, &unsupported, false).notes(h.id())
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
            &[Item::Hooks],
            false,
        );
        assert_eq!(none.notes("agents"), Vec::<String>::new());
        fs::remove_dir_all(&dir).unwrap();
    }

    // sokf-tests: KIT-11_AC-12
    // sokf-tests: KIT-11_AC-13
    // sokf-tests: KIT-18_AC-5
    // sokf-tests: KIT-20_AC-5
    // sokf-tests: HAR-1_AC-11
    // sokf-tests: HAR-2_AC-8
    // sokf-tests: HAR-13_AC-9
    #[test]
    fn a_background_hook_reaches_only_a_harness_that_has_its_kind() {
        let dir = temp_dir("missed-background");
        let cx = Context::new("t", Scope::Project, &dir, None);
        for h in builtin() {
            let id = h.id();
            for event in Event::ALL {
                for (kind, flag) in [
                    (Background::Run, "\"async\": Bool(true)"),
                    (Background::Wake, "\"asyncRewake\": Bool(true)"),
                ] {
                    let at = format!("{id} at {event}, {kind:?}");
                    let alone = Integration::new()
                        .hook(Hook::new(event, "t bg {harness}").background(kind));
                    let (found, unsupported) = profile(h.as_ref(), &alone, &cx).unwrap();
                    let has = match (id, kind) {
                        ("claude", _) => true,
                        ("codex", Background::Run) => event != Event::SessionEnd,
                        ("qwen", Background::Run) => h.hook_events().contains(&event),
                        _ => false,
                    };
                    let parts = format!("{:?}", found.parts());
                    assert_eq!(parts.contains(&format!("t bg {id}")), has, "{at}: {parts}");
                    assert_eq!(parts.contains(flag), has, "{at}: {parts}");
                    // Hooks are unsupported only in a harness that takes none.
                    // Any other harness that leaves the hook out gets a note.
                    assert_eq!(unsupported.contains(&Item::Hooks), id == "agents", "{at}");
                    let notes = Missed::of(h.as_ref(), &alone, &unsupported, false).notes(id);
                    let want = if id == "agents" || has {
                        Vec::new()
                    } else if !h.hook_events().contains(&event) {
                        vec![format!(
                            "{id} runs no {event} hooks: they are left out of its files"
                        )]
                    } else if kind == Background::Run {
                        vec![format!(
                            "{id} runs no background hooks at {event}: `t bg {id}` is left out of its files"
                        )]
                    } else {
                        vec![format!(
                            "{id} has no hooks that wake the agent at {event}: `t bg {id}` is left out of its files"
                        )]
                    };
                    assert_eq!(notes, want, "{at}");
                }
            }
        }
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
                    let notes = Missed::of(h.as_ref(), integration, &[], false).notes(h.id());
                    assert_eq!(notes.contains(&note), !h.takes_denied_commands(), "{at}");
                }
            }
            // Without denied commands, no harness gets the note.
            let plain = Integration::new().allow_command("t");
            assert_eq!(
                Missed::of(h.as_ref(), &plain, &[], false).notes(h.id()),
                Vec::<String>::new(),
                "{}",
                h.id()
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
