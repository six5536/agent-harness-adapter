//! The items of an integration, and the standard renderings shared by
//! several harnesses.

use std::fmt::Write as _;

use serde_json::{Map, Value, json};

use crate::{harness, jsonc::without_mark};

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
    /// The Markdown file from which the agent was read, kept as written.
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
            prompt: without_mark(&prompt.into()).to_string(),
            source_md: None,
        }
    }

    /// Whether `text`, the text of a Markdown file among the agents, is a
    /// document, such as a `README.md`, and not an agent: its first line isn't
    /// `---`. A byte order mark before the `---` doesn't count. A text with spaces
    /// after the `---` isn't a document, although
    /// [`from_markdown`](Agent::from_markdown) refuses the text.
    // The reading of a source, the check before a migration, and the migration
    // must all use this rule. Otherwise, a migration could move a file that the
    // install after it refuses.
    pub fn is_document(text: &str) -> bool {
        let first = text.lines().next().unwrap_or_default();
        first.trim_start_matches('\u{feff}').trim_end() != "---"
    }

    /// The agent in the Markdown agent `text`, read from the file `path`,
    /// which error messages give. The agent's name is the frontmatter's
    /// `name`, else the file's stem. Its description is the frontmatter's
    /// `description`, and its prompt is the body. The agent keeps `text` as
    /// written, except for a byte order mark at its start, so that a copy has
    /// none, as with a skill.
    ///
    /// # Errors
    ///
    /// [`Error::File`](crate::Error::File) when `text` has no frontmatter, or
    /// when its frontmatter has no `name` and the file's name isn't valid UTF-8.
    pub fn from_markdown(text: &str, path: &std::path::Path) -> crate::Result<Self> {
        let text = without_mark(text);
        let (front, body) = super::skill::split_frontmatter(text).ok_or_else(|| {
            crate::Error::file(
                path.display().to_string(),
                "no frontmatter between `---` lines at the top",
            )
        })?;
        let name = if let Some(name) = super::skill::field(front, "name") {
            name
        } else {
            let stem = path.file_stem().unwrap_or_default();
            let stem = stem.to_str().ok_or_else(|| {
                crate::Error::file(
                    path.display().to_string(),
                    "the frontmatter has no `name`, and the file's name is not UTF-8: rename the file",
                )
            })?;
            stem.to_string()
        };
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

    /// The Markdown file from which the agent was read, without a byte order
    /// mark, if it was read from one.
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
    /// end of the frontmatter.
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
            prompt: without_mark(&prompt.into()).to_string(),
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

    #[test]
    fn the_first_line_makes_a_file_a_document() {
        for text in [
            "",
            "# Agents\n",
            "\n---\nname: a\n---\n",
            "----\n",
            " ---\n",
        ] {
            assert!(Agent::is_document(text), "{text:?}");
        }
        for text in ["---", "---\n", "---\r\nname: a", "--- \n", "\u{feff}---\n"] {
            assert!(!Agent::is_document(text), "{text:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_name_that_is_no_text_gives_no_agent_a_name() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _, path::Path};
        let path = Path::new(OsStr::from_bytes(b"x/a\xff.md"));
        let e = Agent::from_markdown("---\ndescription: A.\n---\n", path).unwrap_err();
        assert_eq!(
            e.to_string(),
            "x/a\u{fffd}.md: the frontmatter has no `name`, and the file's name is not UTF-8: rename the file"
        );
        let named = Agent::from_markdown("---\nname: b\n---\n", path).unwrap();
        assert_eq!(named.name(), "b");
    }

    #[test]
    fn yaml_scalars_are_plain_when_safe() {
        assert_eq!(yaml_scalar("Checks things."), "Checks things.");
        for quoted in ["", "a: b", "- x", "x #y", "two\nlines", "'q'", " x", "x "] {
            assert!(yaml_scalar(quoted).starts_with('"'), "{quoted}");
        }
    }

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
