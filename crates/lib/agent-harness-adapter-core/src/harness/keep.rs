//! `keep_instructions`: a tool's text written as the project's own, after
//! the tool's block, in each file of the instructions of an installed
//! harness. The text goes right after the block, not to the end of the file,
//! where it would come after the blocks of other tools.

use std::{path::PathBuf, sync::Arc};

use crate::{
    Error, Result, fs,
    harness::{
        Context, DeclinedStore, FilePermissions, Folders, Harness, InstallOptions, Markers, Scope,
        Tool,
        folder::reads,
        install::{self, Covered, Member},
        part::Kind,
        write,
    },
    integration::{Integration, Item},
    jsonc::without_mark,
};

/// What [`keep_instructions`] did, as a report that the tool prints
/// unchanged ([`Kept::to_text`]). The report lists the files only for a
/// person to read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Kept {
    /// Each file written, relative to the root, in harness order.
    files: Vec<String>,
}

impl Kept {
    /// The report: one `kept    <file>` line for each file written, or
    /// `kept    nothing new` when the call wrote no file. Each line is escaped
    /// as [`fs::one_line`] says.
    pub fn to_text(&self) -> String {
        if self.files.is_empty() {
            return "kept    nothing new\n".to_string();
        }
        self.files.iter().fold(String::new(), |mut out, f| {
            fs::push_line(&mut out, &format!("kept    {f}"));
            out
        })
    }

    /// Whether the call wrote a file.
    pub fn wrote(&self) -> bool {
        !self.files.is_empty()
    }
}

/// `tool` with only its instructions ([`Integration::instructions_only`]).
/// With `empty`, the tool has an empty block when it has no instructions,
/// such as after its last pack left, so that each harness still renders
/// the part that shows where its block is. With `raw`, the tool keeps its
/// raw `instructions` parts.
struct Instructions<'a, T: ?Sized> {
    tool: &'a T,
    empty: bool,
    raw: bool,
}

impl<T: Tool + ?Sized> Tool for Instructions<'_, T> {
    fn name(&self) -> &str {
        self.tool.name()
    }

    fn harnesses(&self) -> Vec<Arc<dyn Harness>> {
        self.tool.harnesses()
    }

    fn integration(&self, scope: Scope) -> Integration {
        self.tool
            .integration(scope)
            .instructions_only(self.empty, self.raw)
    }

    fn root(&self, scope: Scope) -> Result<PathBuf> {
        self.tool.root(scope)
    }

    fn record_path(&self, scope: Scope) -> Result<PathBuf> {
        self.tool.record_path(scope)
    }

    fn declined_store(&self, scope: Scope) -> Result<Box<dyn DeclinedStore + '_>> {
        self.tool.declined_store(scope)
    }

    fn record_header(&self) -> String {
        self.tool.record_header()
    }
}

/// The file that contains the block of instructions of `m`, a member of `run`,
/// with the file's text: the location `covered` that covers its shared part, or
/// else the location of the part itself. The second is necessary because the
/// choice of shared locations says where an install would write the block now,
/// and an earlier install of other harnesses can have written it elsewhere.
/// `None` when neither file contains the block, or when the instructions part
/// is absent or declined.
fn block_file(
    run: &install::Run,
    m: &Member,
    covered: Option<&Covered>,
) -> Result<Option<(String, String)>> {
    let name = Item::Instructions.as_str();
    let Some(part) = m.profile.part(name) else {
        return Ok(None);
    };
    if m.declined.iter().any(|d| d == name) {
        return Ok(None);
    }
    let own = matches!(part.kind, Kind::Region { .. }).then(|| part.location());
    for path in covered.map(|c| c.location.clone()).into_iter().chain(own) {
        let found = fs::read_text(&run.cx.path(&path))?;
        if let Some(text) = found.filter(|t| run.markers.find(t).is_some()) {
            return Ok(Some((path, text)));
        }
    }
    Ok(None)
}

/// Writes `text` as plain text, as the project's own, right after the
/// tool's block in each file that contains the block and the instructions
/// of a harness installed at `scope`, and writes each file once. If the
/// instructions are read from a source, it writes the text only at the end
/// of the source. If no file contains the block, it writes the text to
/// `AGENTS.md` at the project scope. It doesn't write a file that already
/// contains the text, and it leaves the record and the declined store as
/// it found them.
///
/// # Errors
///
/// The refusals of [`status`](crate::harness::status) while it renders,
/// before any write. [`Error::OpenFence`] for a text that leaves a code
/// fence open. [`Error::MarkedText`] for a text that contains a
/// block's marker. [`Error::NoBlock`] when no file contains the block, at a
/// scope other than the project scope.
pub fn keep_instructions<T: Tool + ?Sized>(tool: &T, text: &str, scope: Scope) -> Result<Kept> {
    keep(tool, text, scope, true, None).map(|k| k.unwrap_or(Kept { files: Vec::new() }))
}

/// Does what [`keep_instructions`] does, but only beside the tool's block
/// in the files of the harnesses in `only`. Returns `None` when no such file
/// contains the block. It writes nothing to a file with no block, or to a file
/// of a harness that leaves, because `follow` would then count the file as a
/// sign of a used harness.
///
/// Only [`follow`](crate::follow::follow) calls this function, and it always
/// gives the instructions as text. For instructions from a source, this
/// function would write the text to the end of the source, whatever `only`
/// lists.
pub(crate) fn keep_beside<T: Tool + ?Sized>(
    tool: &T,
    text: &str,
    scope: Scope,
    only: &[String],
) -> Result<Option<Kept>> {
    keep(tool, text, scope, false, Some(only))
}

/// Whether a file from which one of `tool`'s harnesses always loads
/// instructions at `scope` contains `text` outside fenced code and the lines
/// that a tool could remove. The function skips a harness whose settings it
/// can't read, and a file that it can't read: a tool deletes its own copy of the
/// text when the answer is `true`, so a wrong `true` would lose the text, and a
/// wrong `false` leaves only a spare copy.
pub(crate) fn is_kept<T: Tool + ?Sized>(tool: &T, text: &str, scope: Scope) -> bool {
    let Ok(root) = tool.root(scope) else {
        return false;
    };
    let home = tool.root(Scope::User).ok();
    let cx = Context::new(tool.name(), scope, root, home.clone());
    let holds = |path: &String| {
        let found = fs::read_text(&cx.path(path)).ok().flatten();
        found.is_some_and(|t| Markers::holds(path, &t, text))
    };
    tool.harnesses()
        .iter()
        .filter(|h| h.scopes().contains(&scope))
        .filter_map(|h| {
            let folders = Folders::of(h.as_ref(), scope, home.as_deref()).ok()?;
            reads(h.as_ref(), Item::Instructions, &cx.with_folders(folders)).ok()
        })
        .any(|r| r.always.iter().any(holds))
}

/// Keeps `text`. When no file contains the block, with `fallback`, writes
/// the text to `AGENTS.md` at the project scope and refuses at another
/// scope, and without `fallback`, returns `None`.
fn keep<T: Tool + ?Sized>(
    tool: &T,
    text: &str,
    scope: Scope,
    fallback: bool,
    only: Option<&[String]>,
) -> Result<Option<Kept>> {
    Markers::check_text(text, super::TextKind::Kept)?;
    if without_mark(text).trim().is_empty() {
        return Ok(Some(Kept { files: Vec::new() }));
    }
    let named: Vec<String> = super::installed(tool, scope)?
        .into_iter()
        .filter(|id| {
            tool.harnesses()
                .iter()
                .any(|h| h.id() == id && h.scopes().contains(&scope))
        })
        .collect();
    // A harness can have a raw `instructions` part only when it renders no
    // instructions itself. When the integration has no instructions, one run
    // therefore renders the raw parts, and another one an empty block for every
    // harness, so that each shows where its block is.
    let integration = tool.integration(scope);
    let has_item = integration.items().contains(&Item::Instructions);
    let runs: &[bool] = if has_item { &[true] } else { &[true, false] };
    let markers = Markers::new(tool.name()).order(integration.block_order_value());
    let harnesses = tool.harnesses();
    let mut cx = None;
    // Each file that gets the text, with the place of its harness in the
    // tool's order, and the file's text.
    let mut holding: Vec<(Option<usize>, String, Option<String>)> = Vec::new();
    for &raw in runs {
        let instructions = Instructions {
            tool,
            empty: !raw,
            raw,
        };
        let mut run = install::run(&instructions, &InstallOptions::new(named.clone(), scope))?;
        // Every harness reads instructions that come from a source: directly,
        // through a reference, or through a copy refreshed by install from the
        // source. The text therefore goes only to the source. After a copy's
        // block, the text would come back inside the block at the next install.
        if let Some(src) = run.sources.get(&Item::Instructions) {
            let found = fs::read_text(&run.cx.path(src))?;
            holding = vec![(None, src.clone(), found)];
            cx = Some(run.cx);
            break;
        }
        let shared = run.share()?;
        for (i, m) in run.members.iter().enumerate() {
            let id = m.harness.id();
            if only.is_some_and(|o| !o.iter().any(|o| o == id)) {
                continue;
            }
            let covered = shared.get(&(i, Item::Instructions.to_string()));
            if let Some((path, text)) = block_file(&run, m, covered)? {
                let at = harnesses.iter().position(|h| h.id() == id);
                holding.push((at, path, Some(text)));
            }
        }
        cx = Some(run.cx);
    }
    let cx = cx.expect("a run");
    holding.sort_by_key(|(at, ..)| *at);
    if holding.is_empty() {
        if !fallback {
            return Ok(None);
        }
        if scope != Scope::Project {
            return Err(Error::NoBlock {
                tool: tool.name().to_string(),
                scope,
            });
        }
        let found = fs::read_text(&cx.path("AGENTS.md"))?;
        holding.push((None, "AGENTS.md".to_string(), found));
    }
    let mut plan = write::Plan::default();
    let mut files = Vec::new();
    for (_, path, found) in holding {
        if files.contains(&path) {
            continue;
        }
        if let Some(out) = markers.keep(&path, found.as_deref(), text) {
            plan.set(cx.path(&path), out);
            files.push(path);
        }
    }
    write::apply_plan(&plan, &FilePermissions::new())?;
    Ok(Some(Kept { files }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_has_one_escaped_line_for_each_file() {
        let files = vec!["AGENTS.md".to_string(), "a\nb\u{1b}[2J.md".to_string()];
        assert_eq!(
            Kept { files }.to_text(),
            "kept    AGENTS.md\nkept    a\\nb\\u{1b}[2J.md\n"
        );
    }
}
