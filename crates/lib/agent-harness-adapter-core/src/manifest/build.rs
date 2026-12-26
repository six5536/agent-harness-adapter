//! The building of an [`Integration`] from a manifest's items, which reads
//! the files of their text values.

use std::{fmt, path::Path, time::Duration};

use crate::{
    Error, Result,
    fs::{is_executable, read_text},
    harness::{EntryMatch, MergeOp, Part},
    integration::{
        Agent, Background, Command, Copies, Given, Hook, Integration, Item, McpServer, Skill,
        TextFile, TextOf,
    },
    manifest::file::{HookFile, Items, Many, Match, McpFile, OpFile, PartFile, SkillFile, Text},
};

/// The context in which the items are read: the directory against which
/// their paths resolve, the manifest as errors give it, the tool's name,
/// the command run by bridged hooks and dispatch hooks, and the tool's
/// harnesses.
pub(crate) struct Ctx<'a> {
    /// The directory against which the manifest's paths resolve.
    pub dir: &'a Path,
    /// The manifest, as errors give it.
    pub display: &'a str,
    /// The manifest's file, if the manifest comes from a file.
    pub file: Option<&'a Path>,
    /// The tool's name.
    pub name: &'a str,
    /// The command that runs `agent-harness-adapter`.
    pub adapter: &'a str,
    /// The harness ids that a part or a harness's own hook command can
    /// give.
    pub harnesses: &'a [String],
}

impl Ctx<'_> {
    fn err(&self, key: &str, message: impl fmt::Display) -> Error {
        Error::file(self.display, format!("`{key}`: {message}"))
    }

    /// The manifest's own file as the file of a text, with `of` and `copies`,
    /// which say where the text goes. A clone can link its config to another
    /// one, such as the user's own, whose MCP servers can contain a token.
    // sokf-implements: KIT-32_AC-11
    fn own(&self, of: TextOf, copies: Copies) -> Option<TextFile> {
        let file = self.file?.to_path_buf();
        Some(TextFile::new(file, of, copies, Given::Inline))
    }

    /// The text of `text`, the value of `key`. Adds the file that contains the
    /// text, which is the file given by the value or, unless the text is empty,
    /// the manifest's own, to `files`, with `of` and `copies`.
    // sokf-implements: AHA-1_AC-5
    // sokf-implements: KIT-32_AC-11
    fn text(
        &self,
        key: &str,
        text: &Text,
        (of, copies): (TextOf, Copies),
        files: &mut Vec<TextFile>,
    ) -> Result<String> {
        match text {
            Text::Inline(s) => {
                files.extend(self.own(of, copies).filter(|_| !s.is_empty()));
                Ok(s.clone())
            }
            Text::File(f) => {
                let path = self.dir.join(&f.file);
                match read_text(&path) {
                    Ok(Some(s)) => {
                        let given = Given::File(f.file.clone());
                        files.push(TextFile::new(path, of, copies, given).with_text(&s));
                        Ok(s)
                    }
                    Ok(None) => Err(self.err(key, format!("no file `{}`", f.file))),
                    Err(e) => Err(self.err(key, e)),
                }
            }
            Text::From(_) => Err(self.err(
                key,
                "`from` is only for the source of an item: give the text, or { file = \"<path>\" }",
            )),
        }
    }

    /// Whether `text` is the contents of an executable file.
    fn is_executable(&self, text: &Text) -> bool {
        matches!(text, Text::File(f) if is_executable(&self.dir.join(&f.file)))
    }

    /// `i` with `many`'s items added through `one`, or with the items of
    /// `many`'s source added through `from`.
    fn many<T>(
        &self,
        key: &str,
        many: Option<&Many<T>>,
        i: Integration,
        from: fn(Integration, std::path::PathBuf) -> Result<Integration>,
        mut one: impl FnMut(Integration, String, &T) -> Result<Integration>,
    ) -> Result<Integration> {
        match many {
            None => Ok(i),
            Some(Many::From(f)) => from(i, self.dir.join(&f.from)).map_err(|e| self.err(key, e)),
            Some(Many::List(items)) => items
                .iter()
                .enumerate()
                .try_fold(i, |i, (n, x)| one(i, format!("{key}[{n}]"), x)),
        }
    }

    fn harness(&self, key: &str, id: &str) -> Result<()> {
        if self.harnesses.iter().any(|h| h == id) {
            Ok(())
        } else {
            Err(self.err(
                key,
                format!("no harness `{id}` among the manifest's harnesses"),
            ))
        }
    }

    /// The integration of `items`.
    // sokf-implements: AHA-1_AC-4
    pub fn integration(&self, items: Items<'_>) -> Result<Integration> {
        let mut i = Integration::new().adapter(self.adapter);
        let mut files = Vec::new();
        // sokf-implements: AHA-1_AC-11
        match items.instructions {
            Some(Text::From(f)) => {
                i = i
                    .instructions_from(self.dir.join(&f.from))
                    .map_err(|e| self.err("instructions", e))?;
            }
            Some(t) => {
                let at = (TextOf::Item(Item::Instructions), Copies::All);
                i = i.instructions(self.text("instructions", t, at, &mut files)?);
            }
            None => {}
        }
        if let Some(m) = items.hook_match {
            i = i.hook_match(entry_match(m));
        }
        if let Some(o) = items.block_order {
            i = i.block_order(*o);
        }
        i = self.many(
            "skills",
            items.skills,
            i,
            Integration::skills_from,
            |i, k, s| Ok(i.skill(self.skill(&k, s, &mut files)?)),
        )?;
        i = self.many(
            "hooks",
            items.hooks,
            i,
            Integration::hooks_from,
            |i, k, h| {
                files.extend(self.own(TextOf::Item(Item::Hooks), Copies::All));
                Ok(i.hook(self.hook(&k, h)?))
            },
        )?;
        i = self.many(
            "mcp_servers",
            items.mcp_servers,
            i,
            Integration::mcp_servers_from,
            |i, k, m| {
                files.extend(self.own(TextOf::Item(Item::Mcp), Copies::All));
                Ok(i.mcp_server(self.mcp(&k, m)?))
            },
        )?;
        let commands = items.allow_commands.into_iter().chain(items.deny_commands);
        if commands.flatten().next().is_some()
            || items.allow_mcp_tools.is_some_and(|t| !t.is_empty())
        {
            files.extend(self.own(TextOf::Item(Item::Permissions), Copies::All));
        }
        for c in items.allow_commands.into_iter().flatten() {
            i = i.allow_command(c);
        }
        for t in items.allow_mcp_tools.into_iter().flatten() {
            i = i.allow_mcp_tool(&t.server, &t.tool);
        }
        for c in items.deny_commands.into_iter().flatten() {
            i = i.deny_command(c);
        }
        i = self.many(
            "agents",
            items.agents,
            i,
            Integration::agents_from,
            |i, k, a| {
                let at = (TextOf::Item(Item::Agents), Copies::Named(a.name.clone()));
                files.extend(self.own(at.0.clone(), at.1.clone()));
                let prompt = self.text(&format!("{k}.prompt"), &a.prompt, at, &mut files)?;
                Ok(i.agent(Agent::new(&a.name, &a.description, prompt)))
            },
        )?;
        for (n, c) in items.commands.into_iter().flatten().enumerate() {
            let at = (TextOf::Item(Item::Commands), Copies::Named(c.name.clone()));
            files.extend(self.own(at.0.clone(), at.1.clone()));
            let key = format!("commands[{n}].prompt");
            let prompt = self.text(&key, &c.prompt, at, &mut files)?;
            i = i.command(Command::new(&c.name, &c.description, prompt));
        }
        for (n, p) in items.parts.into_iter().flatten().enumerate() {
            let (harness, part) = self.part(&format!("parts[{n}]"), p, &mut files)?;
            i = i.part(harness, part);
        }
        Ok(i.with_text_files(files))
    }

    // sokf-implements: AHA-1_AC-10
    fn skill(&self, key: &str, s: &SkillFile, read: &mut Vec<TextFile>) -> Result<Skill> {
        match (&s.dir, &s.name, &s.description, &s.body) {
            (Some(dir), None, None, None) if s.files.is_none() => {
                let dir = self.dir.join(dir);
                let skill = Skill::from_dir(&dir).map_err(|e| self.err(key, e))?;
                read.extend(TextFile::of_skill(&dir, &skill, &Given::Skill(dir.clone())));
                Ok(skill)
            }
            (None, Some(name), Some(description), Some(body)) => {
                let at = |rel: &str| {
                    let copies = Copies::At(format!("{name}/{rel}"));
                    (TextOf::Item(Item::Skills), copies)
                };
                let (of, copies) = at("SKILL.md");
                read.extend(self.own(of, copies));
                let body = self.text(&format!("{key}.body"), body, at("SKILL.md"), read)?;
                let mut skill = Skill::new(name, description, body);
                for (path, t) in s.files.iter().flat_map(|f| &f.0) {
                    let text = self.text(&format!("{key}.files.{path}"), t, at(path), read)?;
                    skill = skill.file(path, text);
                    if self.is_executable(t) {
                        skill = skill.with_executable(path);
                    }
                }
                Ok(skill)
            }
            _ => Err(self.err(
                key,
                "give either `dir`, or `name`, `description`, and `body`, with any `files`",
            )),
        }
    }

    // sokf-implements: AHA-1_AC-8
    // sokf-implements: AHA-1_AC-13
    // sokf-implements: AHA-1_AC-14
    fn hook(&self, key: &str, h: &HookFile) -> Result<Hook> {
        let background = if h.async_rewake == Some(true) {
            Some(Background::Wake)
        } else {
            (h.run_async == Some(true)).then_some(Background::Run)
        };
        let template = match (&h.command, &h.run) {
            (Some(c), None) => c.clone(),
            (None, Some(run)) => format!(
                "{} hook --tool {}{} {{harness}} {{event}}{} -- {}",
                escape(self.adapter),
                escape(self.name),
                h.tools
                    .map(|k| format!(" --tools {}", k.as_str()))
                    .unwrap_or_default(),
                // The bridge has one option for both kinds of background hook,
                // because the harness, not the bridge, wakes the agent.
                background.map_or("", |_| " --background"),
                escape(run)
            ),
            _ => return Err(self.err(key, "give `command` or `run`, not both")),
        };
        let mut hook = Hook::new(h.event, template);
        match (h.tools, &h.tool_name) {
            (Some(k), None) => hook = hook.tools(k),
            (None, Some(name)) if name.is_empty() => {
                // sokf-implements: AHA-1_AC-7
                return Err(self.err(&format!("{key}.tool_name"), "give the tool's name"));
            }
            (None, Some(name)) => hook = hook.tool(name),
            (None, None) => {}
            (Some(_), Some(_)) => {
                return Err(self.err(key, "give `tools` or `tool_name`, not both"));
            }
        }
        if let Some(s) = h.timeout {
            hook = hook.timeout(Duration::from_secs(s));
        }
        if let Some(b) = background {
            hook = hook.background(b);
        }
        if let Some(m) = &h.owned {
            hook = hook.owned(entry_match(m));
        }
        for (harness, t) in h.commands.iter().flat_map(|c| &c.0) {
            self.harness(&format!("{key}.commands.{harness}"), harness)?;
            hook = hook.command_for(harness, t);
        }
        Ok(hook)
    }

    fn mcp(&self, key: &str, m: &McpFile) -> Result<McpServer> {
        let pairs = |p: &Option<crate::manifest::file::Ordered<String>>| {
            p.iter().flat_map(|p| p.0.clone()).collect::<Vec<_>>()
        };
        match (&m.command, &m.url) {
            (Some(command), None) if m.headers.is_none() => {
                let args = m.args.clone().unwrap_or_default();
                let mut s = McpServer::stdio(&m.name, command, args);
                for (k, v) in pairs(&m.env) {
                    s = s.env(k, v);
                }
                Ok(s)
            }
            (None, Some(url)) if m.args.is_none() && m.env.is_none() => {
                let mut s = McpServer::http(&m.name, url);
                for (k, v) in pairs(&m.headers) {
                    s = s.header(k, v);
                }
                Ok(s)
            }
            _ => Err(self.err(
                key,
                "give either `command`, with any `args` and `env`, or `url`, with any `headers`",
            )),
        }
    }

    fn part(&self, key: &str, p: &PartFile, read: &mut Vec<TextFile>) -> Result<(String, Part)> {
        let of = |harness: &String, name: &String| TextOf::Part {
            harness: harness.clone(),
            name: name.clone(),
        };
        Ok(match p {
            PartFile::File {
                harness,
                name,
                dir,
                files,
            } => {
                self.harness(&format!("{key}.harness"), harness)?;
                let mut out = Vec::new();
                for (path, t) in &files.0 {
                    let at = (of(harness, name), Copies::At(path.clone()));
                    let text = self.text(&format!("{key}.files.{path}"), t, at, read)?;
                    out.push((path.clone(), text));
                }
                let executable = files.0.iter().filter(|(_, t)| self.is_executable(t));
                let executable = executable.map(|(path, _)| path.clone()).collect();
                let part = Part::files(name, dir, out).with_executable(executable);
                (harness.clone(), part)
            }
            PartFile::Region {
                harness,
                name,
                file,
                block,
            } => {
                self.harness(&format!("{key}.harness"), harness)?;
                let at = (of(harness, name), Copies::All);
                let block = self.text(&format!("{key}.block"), block, at, read)?;
                (harness.clone(), Part::region(name, file, block))
            }
            PartFile::Merge {
                harness,
                name,
                file,
                ops,
            } => {
                self.harness(&format!("{key}.harness"), harness)?;
                read.extend(self.own(of(harness, name), Copies::All));
                (
                    harness.clone(),
                    Part::merge(name, file, ops.iter().map(merge_op).collect()),
                )
            }
        })
    }
}

fn entry_match(m: &Match) -> EntryMatch {
    match m {
        Match::Prefix(p) => EntryMatch::Prefix(p.clone()),
        Match::Contains(c) => EntryMatch::Contains(c.clone()),
        Match::Any(all) => EntryMatch::Any(all.iter().map(entry_match).collect()),
    }
}

fn merge_op(op: &OpFile) -> MergeOp {
    match op {
        OpFile::ArrayEntry { path, value } => MergeOp::array_entry(path, value.clone()),
        OpFile::ObjectMember { path, key, value } => {
            MergeOp::object_member(path, key, value.clone())
        }
        OpFile::OwnedEntries {
            path,
            field,
            owned,
            entries,
        } => MergeOp::owned_entries(path, field, entry_match(owned), entries.clone()),
        OpFile::GroupEntries {
            path,
            entries,
            field,
            owned,
            groups,
        } => MergeOp::group_entries(path, entries, field, entry_match(owned), groups.clone()),
    }
}

/// `text` with its braces doubled, so that a hook template keeps the text
/// as written.
fn escape(text: &str) -> String {
    text.replace('{', "{{").replace('}', "}}")
}
