//! `keep_instructions`: a tool's text written as the project's own, after
//! the tool's block, in each file of the instructions of an installed
//! harness.

use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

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
    // sokf-implements: KIT-27_AC-5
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

/// The file of the instructions of `m`, the member `i` of its run: the
/// location of its region, the location that covers its shared part, or
/// the source loaded by a part in place or pointed at by a reference.
/// The flag is `true` when the text goes at the end of the file. `None`
/// when the member's instructions part is absent, declined, a reference
/// with no source, or a part of another kind.
fn instructions_file(
    m: &Member,
    i: usize,
    shared: &BTreeMap<(usize, String), Covered>,
    source: Option<&str>,
) -> Option<(String, bool)> {
    let name = Item::Instructions.as_str();
    let part = m.profile.part(name)?;
    if m.declined.iter().any(|d| d == name) {
        return None;
    }
    if part.is_reference() {
        return source.map(|s| (s.to_string(), true));
    }
    match shared.get(&(i, name.to_string())) {
        Some(c) => Some((c.location.clone(), c.by.is_none())),
        None if matches!(part.kind, Kind::Region { .. }) => Some((part.location(), false)),
        None => None,
    }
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
// sokf-implements: KIT-27_AC-1
// sokf-implements: KIT-27_AC-2
// sokf-implements: KIT-27_AC-3
// sokf-implements: KIT-27_AC-5
// sokf-implements: KIT-27_AC-6
// sokf-implements: KIT-27_AC-7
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
/// can't read, and a file that it can't read.
// sokf-implements: KIT-28_AC-18
// sokf-implements: KIT-28_AC-21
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
#[expect(
    clippy::too_many_lines,
    reason = "one plan of every file, whose steps share the files found and the refusals"
)]
fn keep<T: Tool + ?Sized>(
    tool: &T,
    text: &str,
    scope: Scope,
    fallback: bool,
    only: Option<&[String]>,
) -> Result<Option<Kept>> {
    Markers::check_text(text, super::TextKind::Kept)?;
    if text.trim().is_empty() {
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
    // A harness with a raw `instructions` part renders the instructions
    // through that part. When the integration has no instructions, every
    // other harness renders an empty block, so that each shows where its
    // block is.
    let integration = tool.integration(scope);
    let has_item = integration.items().contains(&Item::Instructions);
    let raw_ids: Vec<String> = tool
        .harnesses()
        .iter()
        .map(|h| h.id().to_string())
        .filter(|id| {
            integration
                .parts_for(id)
                .any(|p| p.name() == Item::Instructions.as_str())
        })
        .collect();
    // Whether each run renders the raw parts. A run without them renders an
    // empty block instead.
    let runs = if has_item || raw_ids.is_empty() {
        vec![has_item]
    } else {
        vec![true, false]
    };
    let order: Vec<String> = tool
        .harnesses()
        .iter()
        .map(|h| h.id().to_string())
        .collect();
    let mut found: Vec<(usize, String, bool)> = Vec::new();
    let mut cx = None;
    let mut source = None;
    for raw in runs {
        let mut run = install::run(
            &Instructions {
                tool,
                empty: !raw,
                raw,
            },
            &InstallOptions::new(named.clone(), scope),
        )?;
        let shared = run.share()?;
        source = source.or_else(|| run.sources.get(&Item::Instructions).cloned());
        for (i, m) in run.members.iter().enumerate() {
            // When the integration has no instructions, the two runs split
            // the harnesses: those with a raw part, and those without one.
            if !has_item && raw_ids.iter().any(|id| id == m.harness.id()) != raw {
                continue;
            }
            if only.is_some_and(|o| !o.iter().any(|id| id == m.harness.id())) {
                continue;
            }
            if let Some((path, in_place)) = instructions_file(m, i, &shared, source.as_deref()) {
                let at = order
                    .iter()
                    .position(|id| id == m.harness.id())
                    .unwrap_or(usize::MAX);
                found.push((at, path, in_place));
            }
        }
        cx.get_or_insert(run.cx);
    }
    found.sort_by_key(|f| f.0);
    let mut candidates: Vec<(String, bool)> = Vec::new();
    for (_, path, in_place) in found {
        if !candidates.iter().any(|(p, _)| *p == path) {
            candidates.push((path, in_place));
        }
    }
    // Every harness reads instructions that come from a source: directly,
    // through a reference, or through a copy refreshed by install from the
    // source. The text therefore goes only to the source. After a copy's
    // block, the text would come back inside the block at the next install.
    if let Some(src) = &source {
        candidates = vec![(src.clone(), true)];
    }
    let cx = cx.expect("a run");
    let markers = Markers::new(tool.name()).order(integration.block_order_value());
    let mut holding: Vec<(String, Option<String>)> = Vec::new();
    for (path, in_place) in candidates {
        let found = fs::read_text(&cx.path(&path))?;
        if in_place || found.as_deref().is_some_and(|t| markers.find(t).is_some()) {
            holding.push((path, found));
        }
    }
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
        holding.push(("AGENTS.md".to_string(), found));
    }
    let mut plan = write::Plan::default();
    let mut files = Vec::new();
    for (path, found) in holding {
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

    // sokf-tests: KIT-27_AC-5
    #[test]
    fn the_report_has_one_escaped_line_for_each_file() {
        let files = vec!["AGENTS.md".to_string(), "a\nb\u{1b}[2J.md".to_string()];
        assert_eq!(
            Kept { files }.to_text(),
            "kept    AGENTS.md\nkept    a\\nb\\u{1b}[2J.md\n"
        );
    }
}
