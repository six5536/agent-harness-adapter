//! A hook of an integration, and the filling of its command template.

use std::time::Duration;

use crate::{
    harness::{EntryMatch, Harness},
    hook::{Event, ToolKind},
};

/// How a hook runs while the agent continues its work.
// sokf-implements: KIT-11_AC-11
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Background {
    /// The hook only runs in the background.
    Run,
    /// The hook also wakes the agent when its command exits with the code 2.
    Wake,
}

impl Background {
    /// The setting that Claude Code uses for this kind in a hook entry. The
    /// other harnesses with background hooks use the same setting.
    pub(crate) fn setting(self) -> &'static str {
        match self {
            Background::Run => "async",
            Background::Wake => "asyncRewake",
        }
    }

    /// The option of `agent-harness-adapter hook --hooks` that runs one entry
    /// of this kind.
    pub(crate) fn option(self) -> &'static str {
        match self {
            Background::Run => "--background",
            Background::Wake => "--wake",
        }
    }
}

/// A hook: an event, and the command run by a harness for it.
///
/// The command is any command line. The harness id replaces each
/// `{harness}` in it, and the event's name replaces each `{event}`. Both
/// placeholders can appear anywhere, in any order, or not at all. `{{` and
/// `}}` give literal braces.
// sokf-implements: KIT-11_AC-2
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hook {
    event: Event,
    template: String,
    kind: Option<ToolKind>,
    tool: Option<String>,
    timeout: Option<Duration>,
    owned: Option<EntryMatch>,
    overrides: Vec<(String, String)>,
    background: Option<Background>,
    /// The command of the hooks file's entry that the hook dispatches, for a
    /// hook that dispatches a single entry.
    entry: Option<String>,
}

impl Hook {
    /// A hook that runs the command template `command` on `event`.
    pub fn new(event: Event, command: impl Into<String>) -> Self {
        Hook {
            event,
            template: command.into(),
            kind: None,
            tool: None,
            timeout: None,
            owned: None,
            overrides: Vec::new(),
            background: None,
            entry: None,
        }
    }

    /// The hook with the command template `command` for the harness
    /// `harness` instead of the hook's template, such as a template with a
    /// path through an environment variable that only that harness sets. It
    /// replaces any earlier template for the same harness.
    #[must_use]
    pub fn command_for(mut self, harness: impl Into<String>, command: impl Into<String>) -> Self {
        let harness = harness.into();
        self.overrides.retain(|(h, _)| *h != harness);
        self.overrides.push((harness, command.into()));
        self
    }

    /// The hook, limited to tool calls of `kind`, at pre tool and post tool.
    /// A harness that can match tool names installs the kind as the hook's
    /// matcher. Any other harness runs the hook for every tool, and the hook
    /// checks [`HookInput::tool`](crate::hook::HookInput::tool). It
    /// replaces a tool set by [`Hook::tool`].
    #[must_use]
    pub fn tools(mut self, kind: ToolKind) -> Self {
        self.kind = Some(kind);
        self.tool = None;
        self
    }

    /// The hook, limited to the tool that Claude Code names `name`, such as
    /// `SubagentHandback`, at pre tool and post tool. A harness that has a
    /// matcher for the tool
    /// ([`Harness::tool_matcher`](crate::harness::Harness::tool_matcher))
    /// installs that matcher as the hook's matcher, and every other harness
    /// leaves the hook out ([`Hook::left_out_by`]). An empty name matches no
    /// tool, so every harness leaves the hook out. It replaces a kind set
    /// by [`Hook::tools`].
    // sokf-implements: KIT-11_AC-10
    #[must_use]
    pub fn tool(mut self, name: impl Into<String>) -> Self {
        self.tool = Some(name.into());
        self.kind = None;
        self
    }

    /// The hook with a timeout.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// The hook with `owned` as the match of its entries in a harness's
    /// file, instead of the default: an entry is the hook's when `owned`
    /// matches its command (see
    /// [`Integration::hook_owner`](crate::integration::Integration::hook_owner)).
    #[must_use]
    pub fn owned(mut self, owned: EntryMatch) -> Self {
        self.owned = Some(owned);
        self
    }

    /// The hook, run in the background, so that its answer can block nothing.
    /// An install writes the hook only for a harness that has background
    /// hooks of the kind at the hook's event
    /// ([`Harness::background_hooks`](crate::harness::Harness::background_hooks)),
    /// and leaves it out of every other harness ([`Hook::left_out_by`]).
    // sokf-implements: KIT-11_AC-11
    #[must_use]
    pub fn background(mut self, background: Background) -> Self {
        self.background = Some(background);
        self
    }

    /// The hook, as the dispatch hook of a single entry, whose command is
    /// `command`.
    #[must_use]
    pub(crate) fn for_entry(mut self, command: impl Into<String>) -> Self {
        self.entry = Some(command.into());
        self
    }

    /// The event.
    pub fn event(&self) -> Event {
        self.event
    }

    /// The command template as given.
    pub fn template(&self) -> &str {
        &self.template
    }

    /// The template run by `harness`: the harness's own, else the hook's.
    pub fn template_for(&self, harness: &str) -> &str {
        self.overrides
            .iter()
            .find(|(h, _)| h == harness)
            .map_or(&self.template, |(_, t)| t)
    }

    /// The command run by `harness`, with its placeholders filled and its
    /// braces unescaped.
    pub fn command(&self, harness: &str) -> String {
        fill(self.template_for(harness), harness, self.event.as_str())
    }

    /// The kind of tool call to which the hook is limited.
    pub fn tool_kind(&self) -> Option<ToolKind> {
        self.kind
    }

    /// Claude Code's name for the tool to which the hook is limited.
    pub fn tool_name(&self) -> Option<&str> {
        self.tool.as_deref()
    }

    /// How the hook runs in the background, or `None` for an ordinary hook.
    pub fn background_value(&self) -> Option<Background> {
        self.background
    }

    /// Whether `harness` leaves the hook out of its files. An install's note
    /// says so. A harness leaves out these hooks:
    ///
    /// - A hook limited, at pre tool or post tool, to a named tool
    ///   ([`Hook::tool`]) for which
    ///   [`Harness::tool_matcher`](crate::harness::Harness::tool_matcher)
    ///   gives no matcher. A harness's `render` leaves out each such hook.
    /// - A background hook ([`Hook::background`]) of a kind that
    ///   [`Harness::background_hooks`](crate::harness::Harness::background_hooks)
    ///   doesn't give for the hook's event. An install leaves out each such
    ///   hook before the harness renders the integration.
    // sokf-implements: KIT-11_AC-10
    // sokf-implements: KIT-11_AC-13
    pub fn left_out_by(&self, harness: &dyn Harness) -> bool {
        self.unmatched_by(harness) || self.waits_in(harness)
    }

    /// Whether the hook is limited, at pre tool or post tool, to a named tool
    /// that `harness` has no matcher for.
    pub(crate) fn unmatched_by(&self, harness: &dyn Harness) -> bool {
        self.lacks_matcher(|name| harness.tool_matcher(name).is_some())
    }

    /// Whether the hook is a background hook of a kind that `harness` lacks at
    /// the hook's event. The harness would run such a hook as an ordinary one,
    /// which the agent waits for.
    pub(crate) fn waits_in(&self, harness: &dyn Harness) -> bool {
        self.background
            .is_some_and(|b| !harness.background_hooks(self.event).contains(&b))
    }

    /// The command that an install's note gives when `harness` leaves the hook
    /// out: for the dispatch hook of a single entry, the entry's command, and
    /// for any other hook, the hook's command.
    pub(crate) fn noted_command(&self, harness: &str) -> String {
        self.entry.clone().unwrap_or_else(|| self.command(harness))
    }

    /// Whether the hook is limited, at pre tool or post tool, to a named tool
    /// for which `has` is false. `has` returns whether a harness has a matcher
    /// for the tool that it is given.
    pub(crate) fn lacks_matcher(&self, has: impl Fn(&str) -> bool) -> bool {
        matches!(self.event, Event::PreTool | Event::PostTool)
            && self.tool.as_deref().is_some_and(|name| !has(name))
    }

    /// The timeout.
    pub fn timeout_value(&self) -> Option<Duration> {
        self.timeout
    }

    /// The entry match set on this hook.
    pub fn owned_by(&self) -> Option<&EntryMatch> {
        self.owned.as_ref()
    }

    /// For each template, the hook's and then each harness's own, its text
    /// before its first placeholder, unescaped, or the whole template when it
    /// has none.
    pub(crate) fn prefixes(&self) -> Vec<String> {
        std::iter::once(self.template.as_str())
            .chain(self.overrides.iter().map(|(_, t)| t.as_str()))
            .map(prefix)
            .collect()
    }
}

/// `template`'s text before its first placeholder, unescaped.
fn prefix(template: &str) -> String {
    let mut out = String::new();
    let mut rest = template;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("{{") {
            out.push('{');
            rest = r;
        } else if let Some(r) = rest.strip_prefix("}}") {
            out.push('}');
            rest = r;
        } else if rest.starts_with("{harness}") || rest.starts_with("{event}") {
            break;
        } else {
            let c = rest.chars().next().expect("not empty");
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// `template` with `{harness}` and `{event}` replaced, and `{{` and `}}`
/// unescaped. Any other brace stays as written.
fn fill(template: &str, harness: &str, event: &str) -> String {
    let mut out = String::new();
    let mut rest = template;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("{{") {
            out.push('{');
            rest = r;
        } else if let Some(r) = rest.strip_prefix("}}") {
            out.push('}');
            rest = r;
        } else if let Some(r) = rest.strip_prefix("{harness}") {
            out.push_str(harness);
            rest = r;
        } else if let Some(r) = rest.strip_prefix("{event}") {
            out.push_str(event);
            rest = r;
        } else {
            let c = rest.chars().next().expect("not empty");
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // sokf-tests: KIT-11_AC-10
    #[test]
    fn a_harness_without_a_matcher_for_a_named_tool_leaves_its_hook_out() {
        let (claude, gemini) = (&crate::claude::Claude, &crate::gemini::Gemini);
        let handback = Hook::new(Event::PreTool, "t").tool("SubagentHandback");
        assert!(!handback.left_out_by(claude));
        assert!(handback.left_out_by(gemini));
        let after = Hook::new(Event::PostTool, "t").tool("SubagentHandback");
        assert!(after.left_out_by(gemini));
        // Claude Code has no matcher for a name with other characters.
        assert!(
            Hook::new(Event::PreTool, "t")
                .tool("mcp__a__b")
                .left_out_by(claude)
        );
        // A named tool matters only before and after a tool, and a kind
        // never leaves a hook out.
        assert!(
            !Hook::new(Event::Stop, "t")
                .tool("SubagentHandback")
                .left_out_by(gemini)
        );
        assert!(
            !Hook::new(Event::PreTool, "t")
                .tools(ToolKind::Shell)
                .left_out_by(gemini)
        );
        assert!(!Hook::new(Event::PreTool, "t").left_out_by(gemini));
    }

    // sokf-tests: KIT-11_AC-11
    // sokf-tests: KIT-11_AC-13
    #[test]
    fn a_harness_without_the_kind_leaves_a_background_hook_out() {
        let hook = Hook::new(Event::Stop, "t hook {harness} {event}");
        assert_eq!(hook.background_value(), None);
        assert!(!hook.left_out_by(&crate::cursor::Cursor));
        let run = hook.clone().background(Background::Run);
        let wake = hook.background(Background::Wake);
        assert_eq!(run.background_value(), Some(Background::Run));
        assert_eq!(wake.background_value(), Some(Background::Wake));
        for (harness, has_run, has_wake) in [
            (&crate::claude::Claude as &dyn Harness, true, true),
            (&crate::codex::Codex, true, false),
            (&crate::qwen::Qwen, true, false),
            (&crate::cursor::Cursor, false, false),
        ] {
            assert_eq!(!run.left_out_by(harness), has_run, "{}", harness.id());
            assert_eq!(!wake.left_out_by(harness), has_wake, "{}", harness.id());
        }
        // The note about a dispatch hook gives the entry's command.
        assert_eq!(run.noted_command("codex"), "t hook codex stop");
        assert_eq!(run.for_entry("wait.sh").noted_command("codex"), "wait.sh");
    }

    // sokf-tests: KIT-11_AC-2
    #[test]
    fn hook_commands_fill_placeholders_anywhere() {
        let h = Hook::new(Event::Stop, "mytool hook {harness} {event}");
        assert_eq!(h.command("codex"), "mytool hook codex stop");
        assert_eq!(h.prefixes()[0], "mytool hook ");
        let h = Hook::new(Event::PreTool, "guard --event={event} --agent={harness}");
        assert_eq!(h.command("cursor"), "guard --event=pre-tool --agent=cursor");
        assert_eq!(h.prefixes()[0], "guard --event=");
        let h = Hook::new(Event::Stop, "mytool-stop");
        assert_eq!(h.command("pi"), "mytool-stop");
        assert_eq!(h.prefixes()[0], "mytool-stop");
        let h = Hook::new(Event::Stop, "sh -c 'x {{a}} {y}' {event}");
        assert_eq!(h.command("claude"), "sh -c 'x {a} {y}' stop");
        assert_eq!(h.prefixes()[0], "sh -c 'x {a} {y}' ");
        let h = Hook::new(Event::Stop, "{harness}-hook")
            .tools(ToolKind::Shell)
            .timeout(Duration::from_secs(5))
            .owned(EntryMatch::Contains("-hook".into()));
        assert_eq!(h.prefixes()[0], "");
        assert_eq!(h.command("gemini"), "gemini-hook");
        assert_eq!(h.template(), "{harness}-hook");
        assert_eq!(h.tool_kind(), Some(ToolKind::Shell));
        assert_eq!(h.timeout_value(), Some(Duration::from_secs(5)));
        assert_eq!(h.owned_by(), Some(&EntryMatch::Contains("-hook".into())));
        assert_eq!(h.event(), Event::Stop);
        assert_eq!(fill("é{event}", "c", "stop"), "éstop");
    }
}
