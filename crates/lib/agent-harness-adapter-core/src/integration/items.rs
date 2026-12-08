//! The items of an integration, and the standard renderings shared by
//! several harnesses.

use std::{fmt::Write as _, time::Duration};

use serde_json::{Map, Value, json};

use crate::{
    harness::{self, EntryMatch},
    hook::{Event, ToolKind},
};

/// `text` in double quotes, with JSON's escapes, and with escapes for the
/// characters that a YAML 1.1 reader reads as a line break inside quotes:
/// NEL and the line and paragraph separators.
fn quote(text: &str) -> String {
    Value::String(text.to_string())
        .to_string()
        .replace('\u{85}', "\\u0085")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// `text` as a frontmatter value: as it is when a YAML 1.2 reader and a
/// YAML 1.1 reader both read the plain value back as the same text, else in
/// double quotes, as JSON, which YAML reads.
// sokf-implements: KIT-17_AC-11
pub(super) fn yaml_scalar(text: &str) -> String {
    let plain = !text.is_empty()
        && !text.starts_with(|c: char| "-?:,[]{}#&*!|>'\"%@` ".contains(c))
        && !text.ends_with(' ')
        && !text.contains(": ")
        && !text.contains(" #")
        && !text.contains('\n');
    let quoted = quote(text);
    if plain && harness::reads_as_text(text, &quoted) {
        text.to_string()
    } else {
        quoted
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

    /// Whether `harness` leaves the hook out of its files: at pre tool and
    /// post tool, when the hook is limited to a named tool ([`Hook::tool`])
    /// for which
    /// [`Harness::tool_matcher`](crate::harness::Harness::tool_matcher)
    /// gives no matcher. A harness's `render` leaves out each such hook, and
    /// an install's note says so.
    // sokf-implements: KIT-11_AC-10
    pub fn left_out_by(&self, harness: &dyn harness::Harness) -> bool {
        self.lacks_matcher(|name| harness.tool_matcher(name).is_some())
    }

    /// Whether a harness leaves the hook out, by the rule of
    /// [`Hook::left_out_by`], where `has` is true for exactly the named
    /// tools that the harness has a matcher for.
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

/// How a harness connects to an MCP server.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Transport {
    /// A local process, connected through its standard input and output.
    Stdio {
        /// The program.
        command: String,
        /// The program's arguments.
        args: Vec<String>,
        /// The process's environment variables.
        env: Vec<(String, String)>,
    },
    /// A remote server, connected over HTTP.
    Http {
        /// The URL.
        url: String,
        /// The HTTP headers.
        headers: Vec<(String, String)>,
    },
}

/// An MCP server provided by the tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    name: String,
    transport: Transport,
}

impl McpServer {
    /// A server named `name` that runs `command` with `args`.
    pub fn stdio<I: IntoIterator<Item = S>, S: Into<String>>(
        name: impl Into<String>,
        command: impl Into<String>,
        args: I,
    ) -> Self {
        McpServer {
            name: name.into(),
            transport: Transport::Stdio {
                command: command.into(),
                args: args.into_iter().map(Into::into).collect(),
                env: Vec::new(),
            },
        }
    }

    /// A server named `name` at `url`.
    pub fn http(name: impl Into<String>, url: impl Into<String>) -> Self {
        McpServer {
            name: name.into(),
            transport: Transport::Http {
                url: url.into(),
                headers: Vec::new(),
            },
        }
    }

    /// The server with an environment variable, for a server on standard
    /// input and output. An HTTP server ignores it.
    #[must_use]
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        if let Transport::Stdio { env, .. } = &mut self.transport {
            env.push((key.into(), value.into()));
        }
        self
    }

    /// The server with an HTTP header, for an HTTP server. A server on
    /// standard input and output ignores it.
    #[must_use]
    pub fn header(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        if let Transport::Http { headers, .. } = &mut self.transport {
            headers.push((key.into(), value.into()));
        }
        self
    }

    /// The server's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How a harness connects to the server.
    pub fn transport(&self) -> &Transport {
        &self.transport
    }

    /// The server's entry in the common `mcpServers` object,
    /// `{command, args, env?}` or `{url, headers?}`, without an empty `env`
    /// or `headers`.
    pub fn to_json(&self) -> Value {
        match &self.transport {
            Transport::Stdio { command, args, env } => {
                let mut v = json!({ "command": command, "args": args });
                if !env.is_empty() {
                    v["env"] = pairs(env);
                }
                v
            }
            Transport::Http { url, headers } => {
                let mut v = json!({ "url": url });
                if !headers.is_empty() {
                    v["headers"] = pairs(headers);
                }
                v
            }
        }
    }
}

/// Key-value pairs as a JSON object, in order.
fn pairs(kv: &[(String, String)]) -> Value {
    Value::Object(
        kv.iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect::<Map<_, _>>(),
    )
}

/// A subagent: its name, its description, and its system prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    name: String,
    description: String,
    prompt: String,
    /// The Markdown file from which the agent was read, kept as written
    /// (`KIT-17_AC-10`).
    source_md: Option<String>,
}

impl Agent {
    /// An agent with the given name, description, and system prompt.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        prompt: impl Into<String>,
    ) -> Self {
        Agent {
            name: name.into(),
            description: description.into(),
            prompt: prompt.into(),
            source_md: None,
        }
    }

    /// The agent in the Markdown agent `text`, read from the file `path`,
    /// which error messages give. The agent's name is the frontmatter's
    /// `name`, else the file's stem. Its description is the frontmatter's
    /// `description`, and its prompt is the body. The agent keeps `text` as
    /// written.
    ///
    /// # Errors
    ///
    /// [`Error::File`](crate::Error::File) when `text` has no frontmatter.
    // sokf-implements: KIT-17_AC-10
    pub fn from_markdown(text: &str, path: &std::path::Path) -> crate::Result<Self> {
        let (front, body) = super::skill::split_frontmatter(text).ok_or_else(|| {
            crate::Error::file(
                path.display().to_string(),
                "no frontmatter between `---` lines at the top",
            )
        })?;
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        let name = super::skill::field(front, "name")
            .or(stem)
            .unwrap_or_default();
        let body = body
            .strip_prefix("\r\n")
            .or_else(|| body.strip_prefix('\n'))
            .unwrap_or(body);
        Ok(Agent {
            name,
            description: super::skill::field(front, "description").unwrap_or_default(),
            prompt: body.to_string(),
            source_md: Some(text.to_string()),
        })
    }

    /// The Markdown file from which the agent was read, if it was read from
    /// one.
    pub fn source_markdown(&self) -> Option<&str> {
        self.source_md.as_deref()
    }

    /// The agent's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The agent's description.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// The agent's system prompt.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// The agent as the common Markdown agent: the frontmatter keys `name`
    /// and `description`, then the `extra` pairs of key and value, then the
    /// prompt as the body. For an agent read from a file, the result is that
    /// file, with each `extra` key that its frontmatter lacks added at the
    /// end of the frontmatter (`HAR-14_AC-5`).
    // sokf-implements: HAR-14_AC-5
    pub fn to_markdown(&self, extra: &[(&str, &str)]) -> String {
        let source = self.source_md.as_deref();
        if let Some((text, (front, _))) =
            source.and_then(|t| super::skill::split_frontmatter(t).map(|f| (t, f)))
        {
            // `front` is a slice of `text`, so the frontmatter ends in `text`
            // where `front` ends.
            let end = front.as_ptr() as usize - text.as_ptr() as usize + front.len();
            let mut out = text[..end].to_string();
            if !out.ends_with('\n') {
                out.push('\n');
            }
            for (k, v) in extra {
                if super::skill::field(front, k).is_none() {
                    let _ = writeln!(out, "{k}: {}", yaml_scalar(v));
                }
            }
            out.push_str(&text[end..]);
            return out;
        }
        let mut out = format!(
            "---\nname: {}\ndescription: {}\n",
            yaml_scalar(&self.name),
            yaml_scalar(&self.description)
        );
        for (k, v) in extra {
            let _ = writeln!(out, "{k}: {}", yaml_scalar(v));
        }
        out.push_str("---\n\n");
        out.push_str(&self.prompt);
        out
    }
}

/// A slash command: its name, its description, and its prompt, in which
/// `$ARGUMENTS` means the text typed by the user after the command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    name: String,
    description: String,
    prompt: String,
}

impl Command {
    /// A command with the given name, description, and prompt.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        prompt: impl Into<String>,
    ) -> Self {
        Command {
            name: name.into(),
            description: description.into(),
            prompt: prompt.into(),
        }
    }

    /// The command's name, as typed after `/`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The command's description.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// The command's prompt.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// The command as the common Markdown command: the frontmatter key
    /// `description`, then the prompt as the body.
    pub fn to_markdown(&self) -> String {
        format!(
            "---\ndescription: {}\n---\n\n{}",
            yaml_scalar(&self.description),
            self.prompt
        )
    }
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

    // sokf-tests: KIT-17_AC-11
    #[test]
    fn yaml_scalars_are_plain_when_safe() {
        assert_eq!(yaml_scalar("Checks things."), "Checks things.");
        for quoted in ["", "a: b", "- x", "x #y", "two\nlines", "'q'", " x", "x "] {
            assert!(yaml_scalar(quoted).starts_with('"'), "{quoted}");
        }
    }

    // sokf-tests: KIT-17_AC-11
    #[test]
    fn a_value_that_a_yaml_reader_takes_as_no_text_is_quoted() {
        for misread in [
            "no",
            "No",
            "on",
            "OFF",
            "yes",
            "y",
            "n",
            "~",
            "null",
            "true",
            "010",
            "1:20",
            "12",
            "0x1F",
            "1.5",
            "2026-11-24",
            ".inf",
        ] {
            assert_eq!(yaml_scalar(misread), format!("\"{misread}\""), "{misread}");
        }
        for text in [
            "Use on Mondays",
            "no way",
            "Checks things.",
            "v1.2",
            "yes, then no",
            "2026-11-24 or later",
        ] {
            assert_eq!(yaml_scalar(text), text, "{text}");
        }
        // A line break of YAML 1.1 inside quotes is escaped.
        assert_eq!(yaml_scalar("a\u{2028}b"), "\"a\\u2028b\"");
        assert_eq!(yaml_scalar("a\u{85}b"), "\"a\\u0085b\"");
        // A name is quoted too.
        let agent = Agent::new("no", "Reviews.", "Review.");
        assert!(
            agent.to_markdown(&[]).starts_with("---\nname: \"no\"\n"),
            "{}",
            agent.to_markdown(&[])
        );
        let skill = crate::integration::Skill::new("on", "Checks.", "# On\n");
        assert!(skill.dir_files()[0].1.starts_with("---\nname: \"on\"\n"));
    }

    fn arb_text() -> impl proptest::strategy::Strategy<Value = String> {
        use proptest::prelude::*;
        let words = prop::sample::select(vec![
            "no",
            "Yes",
            "on",
            "off",
            "y",
            "N",
            "~",
            "null",
            "true",
            "False",
            "010",
            "0o17",
            "1:20",
            "1e3",
            "1.5",
            "-2",
            "+3",
            ".nan",
            "2026-11-24",
            "2026-11-24T10:00:00Z",
            "<<",
            "=",
            "Use",
            "the",
            "tool",
            "\t",
            "\r",
            "\u{85}",
            "\u{2028}",
            "\u{2029}",
            "é",
            "#",
            ":",
            "-",
            "a: b",
            "'",
            "\"",
            "\\",
        ]);
        prop_oneof![
            words.clone().prop_map(str::to_string),
            prop::collection::vec(words, 1..4).prop_map(|w| w.join(" ")),
            "[ -~]{0,16}",
        ]
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(512))]

        // The frontmatter written by the library reads back as the text
        // under YAML 1.2, and compares as `Same` with the text in quotes,
        // with no named thing, not even `yaml11-value`.
        // sokf-tests: KIT-17_AC-11
        #[test]
        fn a_value_of_front_matter_reads_back_as_its_text(text in arb_text()) {
            use same_same::{Comparer, Detail, Format, Input, Method, Verdict};
            let comparer = Comparer::builder()
                .formats([Format::Markdown, Format::Yaml])
                .build()
                .unwrap();
            let written = yaml_scalar(&text);
            // A quoted value contains no character that a YAML 1.1 reader
            // reads as a line break.
            proptest::prop_assert!(
                written == text || !written.contains(['\u{85}', '\u{2028}', '\u{2029}']),
                "{written:?}"
            );
            proptest::prop_assert!(written == text || written.starts_with('"'), "{written}");
            let skill = |value: &str| format!("---\nname: x\ndescription: {value}\n---\n\n# X\n");
            let ours = skill(&written);
            let quoted = skill(&quote(&text));
            let answer = comparer.compare(
                &Input::bytes(ours.as_bytes(), "SKILL.md"),
                &Input::bytes(quoted.as_bytes(), "SKILL.md"),
                Detail::Verdict,
            );
            proptest::prop_assert_eq!(answer.verdict, Verdict::Same, "{}", ours);
            // The comparer compares equal texts by their bytes, and any other
            // pair by their meaning.
            proptest::prop_assert!(ours == quoted || matches!(answer.method, Method::Meaning { .. }), "{:?}", answer.method);
        }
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

    #[test]
    fn mcp_servers_render_the_common_entry() {
        let s = McpServer::stdio("tool", "tool", ["mcp"])
            .env("A", "1")
            .header("ignored", "x");
        assert_eq!(
            s.to_json(),
            json!({"command": "tool", "args": ["mcp"], "env": {"A": "1"}})
        );
        assert_eq!(s.name(), "tool");
        let h = McpServer::http("web", "https://x/mcp")
            .header("Authorization", "Bearer t")
            .env("ignored", "x");
        assert_eq!(
            h.to_json(),
            json!({"url": "https://x/mcp", "headers": {"Authorization": "Bearer t"}})
        );
        assert!(matches!(h.transport(), Transport::Http { .. }));
        assert_eq!(
            McpServer::stdio("t", "t", Vec::<String>::new()).to_json(),
            json!({"command": "t", "args": []})
        );
    }

    #[test]
    fn agents_and_commands_render_markdown() {
        let a = Agent::new("reviewer", "Reviews code.", "You review.\n");
        assert_eq!(
            a.to_markdown(&[("model", "inherit")]),
            "---\nname: reviewer\ndescription: Reviews code.\nmodel: inherit\n---\n\nYou review.\n"
        );
        assert_eq!(
            (a.name(), a.description(), a.prompt()),
            ("reviewer", "Reviews code.", "You review.\n")
        );
        let c = Command::new("check", "Run the check.", "Check $ARGUMENTS.\n");
        assert_eq!(
            c.to_markdown(),
            "---\ndescription: Run the check.\n---\n\nCheck $ARGUMENTS.\n"
        );
        assert_eq!(
            (c.name(), c.description(), c.prompt()),
            ("check", "Run the check.", "Check $ARGUMENTS.\n")
        );
    }
}
