//! The trait implemented by every harness, the context in which a harness
//! renders and reads, and the built-in harnesses.

use std::{
    collections::BTreeSet,
    fmt::Debug,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    Result,
    fs::{read_text, without_parents},
    harness::{FolderVariable, Folders, Part, PartResult, Remarks, Scope},
    hook::{Answer, Event, HookInput, Output, ToolCall, claude_names},
    integration::{Background, Integration, Item},
    manifest::OwnSetup,
};

// sokf:begin harness
/// An agent harness: where it reads each item of a tool's integration, and
/// the form of the input that it sends a hook and of the answer that it
/// reads back. The library's harnesses are in [`builtin`]. A tool can add
/// another harness, and [`install`](crate::harness::install),
/// [`status`](crate::harness::status), and the hook functions work with it
/// unchanged.
// sokf-implements: KIT-18_AC-1
// sokf-implements: KIT-18_AC-3
pub trait Harness: Debug + Send + Sync {
    /// The harness's id, such as `claude`: the name that users give the
    /// harness, and the value of `{harness}` in a hook command.
    fn id(&self) -> &str;

    /// The scopes at which the harness has files.
    fn scopes(&self) -> &[Scope];

    /// The parts for the items of `integration` at `cx`: at most one part
    /// for each item, with the item's name ([`Item::as_str`]). An item that
    /// the harness doesn't support at the scope has no part.
    // sokf-implements: KIT-18_AC-4
    fn render(&self, integration: &Integration, cx: &Context) -> Result<Vec<Part>>;

    /// The locations from which the harness loads `item` at `cx`: those
    /// that it always loads, which must include the location where it
    /// renders the item, and those that it might load.
    fn reads(&self, item: Item, cx: &Context) -> Result<Reads>;

    /// The hook events for which the harness runs commands. By default,
    /// every [`Event`] but a sub-agent's start and stop, which a harness
    /// that runs them lists itself.
    fn hook_events(&self) -> &[Event] {
        &crate::common::MAIN_EVENTS
    }

    /// The harness's matcher for a hook before or after the tool that
    /// Claude Code names `name`, such as `SubagentHandback`, or `None` when
    /// the harness has no matcher for the tool. `render` must leave out
    /// each hook for which [`Hook::left_out_by`](crate::integration::Hook::left_out_by)
    /// is true for this harness, because an install's note says that the
    /// harness leaves the hook out. By default, `None`.
    // sokf-implements: KIT-11_AC-10
    fn tool_matcher(&self, name: &str) -> Option<String> {
        let _ = name;
        None
    }

    /// The kinds of background hook that the harness has at `event`. An install
    /// leaves out each background hook of any other kind before the harness
    /// renders the integration, because the harness would run the hook as an
    /// ordinary one, which the agent waits for. By default, none.
    // sokf-implements: KIT-18_AC-5
    fn background_hooks(&self, _event: Event) -> &[Background] {
        &[]
    }

    /// Whether `render` writes the integration's denied commands
    /// ([`Integration::denied_commands`]) as deny rules in the harness's
    /// permissions part. If this is false, an install notes that the
    /// harness's files leave the denied commands out. By default, `false`.
    // sokf-implements: KIT-20_AC-4
    fn takes_denied_commands(&self) -> bool {
        false
    }

    /// `text`, the input sent by the harness to a hook for `event`, as a
    /// [`HookInput`].
    fn parse_hook(&self, event: Event, text: &str) -> serde_json::Result<HookInput>;

    /// `answer` to `event`, in the harness's form, or
    /// [`Error::Unsupported`](crate::Error::Unsupported) when the harness
    /// can't express the answer.
    fn answer(&self, event: Event, answer: &Answer) -> Result<Output>;

    /// What the user still has to do after an install, such as trust the
    /// folder, found from the results of the harness's parts.
    // sokf-implements: KIT-20_AC-1
    fn notes(&self, cx: &Context, parts: &[PartResult]) -> Vec<String> {
        let _ = (cx, parts);
        Vec::new()
    }

    /// What to tell the user about the harness's files after an install at
    /// `cx`, such as a rule in them that undoes a denied command of
    /// `integration`. `parts` are the results of the harness's parts. `after`
    /// takes the path of a file relative to the root, and returns the file's
    /// text as the install leaves it, or `None` when the file is absent. A
    /// status calls this method too, with the files as they are, and gives only
    /// the [`Remarks::status_warnings`]. By default, there are no remarks.
    // sokf-implements: KIT-20_AC-6
    fn remarks(
        &self,
        cx: &Context,
        integration: &Integration,
        parts: &[PartResult],
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Remarks {
        let _ = (cx, integration, parts, after);
        Remarks::default()
    }

    /// The files needed by the harness to load `parts`, which an install at
    /// `cx` creates if they are absent. `parts` are the parts of the
    /// harness's profile not declined by the user. For example, Claude
    /// Code needs a `CLAUDE.md` that imports `AGENTS.md` to load the
    /// instructions in `AGENTS.md`. No record lists
    /// these files, so no tool owns them, and an uninstall leaves them.
    /// In this call, `cx.rendered` is empty, because each part already gives
    /// the location where the harness renders its item. By default, none.
    // sokf-implements: HAR-1_AC-9
    fn companions(&self, cx: &Context, parts: &[Part]) -> Vec<Companion> {
        let _ = (cx, parts);
        Vec::new()
    }

    /// The companion files kept at `cx` by an uninstall, or by an install that
    /// removes content, so that the harness still loads what the run leaves
    /// for other tools. For example, Claude Code needs a `CLAUDE.md` that
    /// imports `AGENTS.md` when `AGENTS.md` still contains another tool's
    /// block. Given a path relative to the root, `before` returns the file's
    /// text before the run, and `after` the file's text as the run leaves it.
    /// Each returns `None` when the file is absent at that point. By default,
    /// none.
    // sokf-implements: HAR-1_AC-10
    fn kept_companions(
        &self,
        cx: &Context,
        before: &dyn Fn(&str) -> Option<String>,
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<Companion> {
        let _ = (cx, before, after);
        Vec::new()
    }

    /// A note for each other tool whose block the harness loaded before an
    /// install or an uninstall at `cx`, but loads from no file after the run,
    /// so that the user knows which tool to install again. An install can also
    /// give a note about the project's own instructions, or about the user's
    /// own text. `before` and `after` return the same texts as for
    /// [`Harness::kept_companions`], except that the texts of `after` include
    /// the companion files kept by the run, and the changes made by the later
    /// plans of an install. By default, none.
    // sokf-implements: HAR-14_AC-11
    fn lost_blocks(
        &self,
        cx: &Context,
        before: &dyn Fn(&str) -> Option<String>,
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<String> {
        let _ = (cx, before, after);
        Vec::new()
    }

    /// The program that runs the harness, such as `claude`, or `None` when
    /// the harness has no program. The library looks for the program on
    /// `PATH` to tell whether the user has the harness.
    // sokf-implements: KIT-18_AC-1
    fn program(&self) -> Option<&str> {
        None
    }

    /// `call`, one of the harness's tool calls, with the name and the input
    /// that Claude Code would give it (`KIT-11_AC-9`). By default, the call is
    /// named after its kind.
    fn claude_tool(&self, call: &ToolCall) -> ToolCall {
        claude_names::by_kind(call)
    }

    /// The harness's default folder at the user scope, relative to the home
    /// directory, such as `.claude`. A tool gets the folder in use from
    /// [`user_folder`](crate::harness::user_folder). By default, `None`.
    // sokf-implements: KIT-29_AC-12
    fn default_user_folder(&self) -> Option<&str> {
        None
    }

    /// The variables of the environment with which a user moves the
    /// harness's folders at the user scope, such as `CLAUDE_CONFIG_DIR` for
    /// `.claude`. The harness's other methods give only default locations,
    /// and the library replaces them with those in the moved folders. When
    /// several variables move the same folder, only the first one that is
    /// set and not empty counts. The first variable moves the harness's main
    /// folder. The name of the harness's table in the record contains that
    /// folder when it is moved. By default, none.
    // sokf-implements: KIT-29_AC-1
    fn folder_variables(&self) -> &[FolderVariable] {
        &[]
    }

    /// The files among which the harness chooses one for its block of `item`
    /// at `scope`, in the order in which it looks for them. The record of a
    /// version up to 0.7.1 doesn't give the place of a block, so the library
    /// looks for the block in these files. By default, none, and the library
    /// looks only where the harness has the part now.
    // sokf-implements: KIT-30_AC-11
    fn earlier_locations(&self, item: Item, scope: Scope) -> Vec<String> {
        let _ = (item, scope);
        Vec::new()
    }

    /// Whether the files under the root of `cx`, such as the harness's own
    /// directory or instructions file, show that the project uses the
    /// harness, so that `follow` includes it (`HAR-16`, `KIT-28`). By
    /// default, `false`.
    // sokf-implements: HAR-16_AC-1
    fn used(&self, cx: &Context) -> bool {
        let _ = cx;
        false
    }
}
// sokf:end harness

// sokf:begin context
/// What a harness renders for and reads from: the tool, the scope and its
/// root, and the user's home directory.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Context {
    /// The tool's name.
    pub tool: String,
    /// The scope.
    pub scope: Scope,
    /// The scope's root: the project's directory, or the home directory.
    pub root: PathBuf,
    /// The home directory, when known. A setting of a project can be in a
    /// file there.
    pub user_root: Option<PathBuf>,
    /// The locations where the other harnesses of the run render their parts
    /// that the user didn't decline, as they render them at a context with
    /// this set empty. A location is relative to the root, or a whole path
    /// when a variable moved the harness's folder out of the root. These are
    /// the locations that an install can create besides the harness's own
    /// parts. A location that a harness chooses because of this set isn't
    /// in it. Empty outside a run.
    pub rendered: BTreeSet<String>,
    /// The harness's folders moved by a variable. Empty outside a run.
    pub(crate) folders: Folders,
    /// The location of a settings file, and the text that a harness reads
    /// instead of the file's own. For the choice of the shared locations, this
    /// is the file's text without the tool's entries. For the choice of the
    /// context file names to keep, it is the file's text as the run leaves it.
    /// `None` outside these choices.
    pub(crate) replaced: Option<(String, String)>,
    /// Whether the run is an install that still gives the harness the tool's
    /// instructions, in any form. Always false outside
    /// [`Harness::kept_companions`].
    pub(crate) still_instructed: bool,
    /// The project's own setup, when the run created a file at the project
    /// scope and the library can read the project's config. Always `None`
    /// outside [`Harness::lost_blocks`].
    pub(crate) own_setup: Option<OwnSetup>,
}
// sokf:end context

impl Context {
    /// A context with no rendered locations.
    pub fn new(
        tool: impl Into<String>,
        scope: Scope,
        root: impl Into<PathBuf>,
        user_root: Option<PathBuf>,
    ) -> Self {
        Context {
            tool: tool.into(),
            scope,
            root: root.into(),
            user_root,
            rendered: BTreeSet::new(),
            folders: Folders::default(),
            replaced: None,
            still_instructed: false,
            own_setup: None,
        }
    }

    /// The context for a harness whose moved folders are `folders`.
    pub(crate) fn with_folders(&self, folders: Folders) -> Self {
        Context {
            folders,
            ..self.clone()
        }
    }

    /// The path of `rel`, a `/`-separated path relative to the root: under
    /// the root, or, at the user scope, in the moved folder when a variable
    /// moves the folder of `rel`. The function removes each `..` of `rel`,
    /// because the operating system finds nothing at `none/../a` when no `none`
    /// exists, but a write goes to `a`.
    // sokf-implements: KIT-15_AC-11
    pub fn path(&self, rel: &str) -> PathBuf {
        without_parents(&self.given_path(rel))
    }

    /// The path that [`Context::path`] gives for `rel`, but with each `..` of
    /// `rel` kept.
    pub(crate) fn given_path(&self, rel: &str) -> PathBuf {
        let moved = match self.scope {
            Scope::User => self.folders.path(&self.root, rel),
            _ => None,
        };
        moved.unwrap_or_else(|| self.root.join(rel))
    }

    /// The location in use for `rel`, a location that a harness gives: `rel`
    /// itself, or, at the user scope, the location in the moved folder when
    /// a variable moves the folder of `rel`.
    // sokf-implements: KIT-29_AC-4
    pub(crate) fn location(&self, rel: &str) -> String {
        match self.scope {
            Scope::User => self.folders.location(&self.root, rel),
            _ => rel.to_string(),
        }
    }

    /// The text of the settings file at the path that [`Context::path`] gives
    /// for `rel`, or the text that `replaced` gives for that file. `None` when
    /// the file doesn't exist, or when the text in `replaced` is empty.
    pub(crate) fn settings(&self, rel: &str) -> Result<Option<String>> {
        match &self.replaced {
            Some((at, text)) if *at == self.location(rel) => {
                Ok(Some(text.clone()).filter(|t| !t.is_empty()))
            }
            _ => read_text(&self.path(rel)),
        }
    }

    /// `path` relative to the root and `/`-separated, when the path is
    /// under the root and isn't the root itself.
    pub fn relative(&self, path: &Path) -> Option<String> {
        crate::fs::relative(&self.root, path)
    }

    /// Whether the path that [`Context::path`] gives for `rel` is a file.
    pub fn is_file(&self, rel: &str) -> bool {
        self.path(rel).is_file()
    }

    /// Whether `rel` is a file ([`Context::is_file`]), or a location where
    /// another harness of the run renders a part, and so a file after the
    /// run installs.
    // sokf-implements: KIT-19_AC-9
    pub fn is_file_or_rendered(&self, rel: &str) -> bool {
        self.is_file(rel) || self.rendered.contains(&self.location(rel))
    }

    /// The instructions file that a harness uses. `names` are the files that
    /// the harness looks for, in that order. The result is the first of them
    /// that exists, or the first one before it that another harness of the
    /// run renders. When none exists, the result is `default`, whatever the
    /// other harnesses render, because the install then creates `default`,
    /// and the harness loads that file.
    // sokf-implements: KIT-19_AC-9
    pub(crate) fn first_file(&self, names: &[String], default: &str) -> String {
        let present = names.iter().position(|n| self.is_file(n));
        present
            .and_then(|i| names[..=i].iter().find(|n| self.is_file_or_rendered(n)))
            .map_or_else(|| default.to_string(), Clone::clone)
    }

    /// The path of `rel`, a path relative to the home directory: under the
    /// home directory, or in the moved folder when a variable moves the
    /// folder of `rel`. `None` when the home directory isn't known, or when
    /// the variable's value isn't an absolute path.
    // sokf-implements: KIT-29_AC-6
    pub fn user_path(&self, rel: &str) -> Option<PathBuf> {
        self.folders.path(self.user_root.as_deref()?, rel)
    }
}

// sokf:begin reads
/// The locations from which a harness loads an item, relative to the root.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reads {
    /// The locations loaded whenever they exist.
    pub always: Vec<String>,
    /// The locations loaded only in some setups, such as with a setting or
    /// in one of the harness's front ends.
    pub maybe: Vec<String>,
}
// sokf:end reads

impl Reads {
    /// A `Reads` with `locations` in `always`, and nothing in `maybe`.
    pub fn always<I: IntoIterator<Item = S>, S: Into<String>>(locations: I) -> Self {
        Reads {
            always: locations.into_iter().map(Into::into).collect(),
            maybe: Vec::new(),
        }
    }

    /// The `Reads` with `locations` added to `maybe`.
    #[must_use]
    pub fn maybe<I: IntoIterator<Item = S>, S: Into<String>>(mut self, locations: I) -> Self {
        self.maybe.extend(locations.into_iter().map(Into::into));
        self
    }

    /// Whether `location` is always loaded.
    pub fn loads(&self, location: &str) -> bool {
        self.always.iter().any(|l| l == location)
    }

    /// Whether `location` is always loaded or might be loaded.
    pub fn may_load(&self, location: &str) -> bool {
        self.loads(location) || self.maybe.iter().any(|l| l == location)
    }
}

/// A file needed by a harness in addition to its parts, which an install
/// creates if the file is absent ([`Harness::companions`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Companion {
    /// The file's path, relative to the root.
    pub path: String,
    /// The file's text.
    pub text: String,
    /// The note given by an install when it creates the file.
    pub note: String,
}

impl Companion {
    /// A companion file at `path` with `text`, whose creation an install
    /// reports with `note`.
    pub fn new(path: impl Into<String>, text: impl Into<String>, note: impl Into<String>) -> Self {
        Companion {
            path: path.into(),
            text: text.into(),
            note: note.into(),
        }
    }
}

/// Every built-in harness, in a stable order: the most specific first and
/// the generic `agents` last, so that a shared location is written by the
/// harness to which the location belongs.
// sokf-implements: KIT-18_AC-2
pub fn builtin() -> Vec<Arc<dyn Harness>> {
    vec![
        Arc::new(crate::claude::Claude),
        Arc::new(crate::codex::Codex),
        Arc::new(crate::factory::Factory),
        Arc::new(crate::gemini::Gemini),
        Arc::new(crate::copilot::Copilot),
        Arc::new(crate::cursor::Cursor),
        Arc::new(crate::pi::Pi),
        Arc::new(crate::opencode::OpenCode),
        Arc::new(crate::kilo::Kilo),
        Arc::new(crate::qwen::Qwen),
        Arc::new(crate::devin::Devin),
        Arc::new(crate::agents_md::AgentsMd),
    ]
}

/// The built-in harness with id `id`.
pub fn find(id: &str) -> Option<Arc<dyn Harness>> {
    builtin().into_iter().find(|h| h.id() == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_context() {
        let r = Reads::always(["AGENTS.md"]).maybe(["CLAUDE.md"]);
        assert!(r.loads("AGENTS.md") && !r.loads("CLAUDE.md"));
        assert!(r.may_load("CLAUDE.md") && !r.may_load("X"));
        let cx = Context::new("t", Scope::Project, "/p", Some("/h".into()));
        assert_eq!(cx.path("a/b"), Path::new("/p/a/b"));
        assert_eq!(cx.user_path(".x"), Some(PathBuf::from("/h/.x")));
        assert!(!cx.is_file("nope"));
        let mut run = cx.clone();
        run.rendered.insert("AGENTS.md".into());
        assert!(run.is_file_or_rendered("AGENTS.md") && !cx.is_file_or_rendered("AGENTS.md"));
        assert_eq!(
            Context::new("t", Scope::User, "/h", None).user_path("x"),
            None
        );
    }

    // sokf-tests: KIT-18_AC-2
    #[test]
    fn built_in_harnesses_are_found_by_id() {
        let ids: Vec<_> = builtin().iter().map(|h| h.id().to_string()).collect();
        for id in &ids {
            assert_eq!(find(id).unwrap().id(), id);
        }
        assert!(find("nope").is_none());
    }

    // sokf-tests: KIT-11_AC-1
    #[test]
    fn each_harness_leaves_out_the_events_that_it_lacks() {
        use crate::integration::Hook;
        let dir = crate::test_support::temp_dir("har-lacks");
        let base = || Integration::new().hook(Hook::new(Event::Stop, "t hook {harness} {event}"));
        for scope in [Scope::Project, Scope::User] {
            let cx = Context::new("t", scope, &dir, Some(dir.clone()));
            for h in builtin() {
                if !h.scopes().contains(&scope) {
                    continue;
                }
                let want = h.render(&base(), &cx).unwrap();
                for e in Event::ALL
                    .into_iter()
                    .filter(|e| !h.hook_events().contains(e))
                {
                    let got = h
                        .render(&base().hook(Hook::new(e, "t hook {harness} {event}")), &cx)
                        .unwrap();
                    assert_eq!(got.len(), want.len(), "{} at {e}", h.id());
                    for (g, w) in got.iter().zip(&want) {
                        assert!(g.same_content(w), "{} writes a hook at {e}", h.id());
                    }
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
        // Only Claude Code and Codex run a sub-agent's hooks.
        for h in builtin() {
            let runs = h.hook_events().contains(&Event::SubagentStart);
            assert_eq!(runs, ["claude", "codex"].contains(&h.id()), "{}", h.id());
            assert_eq!(h.hook_events().contains(&Event::SubagentStop), runs);
        }
    }
}

#[cfg(test)]
mod properties {
    use proptest::prelude::*;
    use serde_json::Value;

    use super::*;
    use crate::{
        integration::{Agent, Command, Hook, McpServer, Skill},
        test_support::temp_dir,
    };

    fn arb_integration() -> impl Strategy<Value = Integration> {
        (
            prop::option::of("[a-z ]{1,12}"),
            prop::collection::vec("[a-z]{1,6}", 0..3),
            prop::collection::vec(0..Event::ALL.len(), 0..3),
            prop::bool::ANY,
            prop::bool::ANY,
        )
            .prop_map(|(block, skills, events, agent, command)| {
                let mut i = Integration::new();
                if let Some(b) = block {
                    i = i.instructions(format!("{b}\n"));
                }
                for s in skills {
                    i = i.skill(Skill::new(s.clone(), "d", format!("# {s}\n")));
                }
                for e in events {
                    i = i.hook(Hook::new(Event::ALL[e], "t hook {harness} {event}"));
                }
                if agent {
                    i = i.agent(Agent::new("a", "d", "p\n"));
                }
                if command {
                    i = i.command(Command::new("c", "d", "p $ARGUMENTS\n"));
                }
                i.mcp_server(McpServer::stdio("t", "t", ["mcp"]))
                    .allow_command("t")
            })
    }

    fn arb_answer() -> impl Strategy<Value = Answer> {
        prop_oneof![
            prop::option::of("[a-z]{0,5}").prop_map(|stderr| Answer::Allow { stderr }),
            "[a-z \"]{0,8}".prop_map(|reason| Answer::Deny { reason }),
            "[a-z \"]{0,8}".prop_map(|reason| Answer::Continue { reason }),
            "[a-z \"]{0,8}".prop_map(|text| Answer::Context { text }),
        ]
    }

    fn arb_object() -> impl Strategy<Value = Value> {
        let leaf = prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::from),
            (0i64..100).prop_map(Value::from),
            "[a-z_]{0,6}".prop_map(Value::from),
        ];
        let keys = prop::sample::select(vec![
            "session_id",
            "cwd",
            "tool_name",
            "tool_input",
            "toolName",
            "toolArgs",
            "stop_hook_active",
            "loop_count",
            "prompt",
            "workspace_roots",
            "cursor_version",
            "conversation_id",
            "event",
            "continuing",
            "agent_id",
            "agent_type",
            "x",
        ]);
        prop::collection::btree_map(keys, leaf, 0..6)
            .prop_map(|m| Value::Object(m.into_iter().map(|(k, v)| (k.to_string(), v)).collect()))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        // sokf-tests: HAR_P-1
        #[test]
        fn answers_are_well_formed(event in 0..Event::ALL.len(), answer in arb_answer()) {
            for h in builtin() {
                let event = Event::ALL[event];
                match h.answer(event, &answer) {
                    Ok(out) => {
                        prop_assert_eq!(out.exit, 0);
                        let v: Value = serde_json::from_str(&out.stdout).unwrap();
                        prop_assert!(v.is_object(), "{}: {}", h.id(), out.stdout);
                    }
                    Err(e) => prop_assert!(matches!(e, crate::Error::Unsupported { .. }), "{e}"),
                }
            }
        }

        // sokf-tests: HAR_P-3
        #[test]
        fn any_object_parses(event in 0..Event::ALL.len(), raw in arb_object()) {
            for h in builtin() {
                let input = h.parse_hook(Event::ALL[event], &raw.to_string()).unwrap();
                prop_assert_eq!(input.event, Some(Event::ALL[event]));
            }
        }

        // sokf-tests: HAR_P-2
        #[test]
        fn shared_locations_get_equal_parts(i in arb_integration(), user in any::<bool>()) {
            let dir = temp_dir("har-p2");
            let scope = if user { Scope::User } else { Scope::Project };
            let cx = Context::new("t", scope, &dir, Some(dir.clone()));
            let mut seen: Vec<(String, String, String, Part)> = Vec::new();
            for h in builtin() {
                for p in h.render(&i, &cx).unwrap() {
                    let at = p.location();
                    if let Some((_, _, other, q)) = seen.iter().find(|(n, l, _, _)| n == p.name() && *l == at) {
                        prop_assert!(p.same_content(q), "{} and {other} differ at {at}", h.id());
                    }
                    seen.push((p.name().to_string(), at, h.id().to_string(), p));
                }
            }
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }
}
