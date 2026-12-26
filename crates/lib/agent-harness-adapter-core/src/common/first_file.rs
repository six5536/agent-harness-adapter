//! The notes for an agent that loads only the first of several instructions
//! files, such as OpenCode, Kilo Code, and Pi.

use std::path::Path;

use crate::{
    common::lost_note,
    fs::place,
    harness::{Context, Markers, Scope},
    manifest::OwnSetup,
};

/// An agent that loads only the first of its instructions files.
pub(crate) struct FirstFile<'a> {
    /// The harness's id.
    pub harness: &'a str,
    /// The agent's name, for a message.
    pub agent: &'a str,
    /// The files, in the order in which the agent looks for them.
    pub files: &'a [String],
}

/// The notes for a run at the project scope that creates one of the files of
/// `agent`, which the agent then loads instead of a later one. The notes are
/// about what the agent loaded before the run but no longer loads: one about
/// the project's instructions, one about the user's own text in a file that
/// isn't the source of these instructions, and one about each other tool with
/// a block. `before` and `after` are those of
/// [`Harness::lost_blocks`](crate::harness::Harness::lost_blocks).
// sokf-implements: HAR-14_AC-16
// sokf-implements: HAR-14_AC-17
// sokf-implements: HAR-14_AC-20
pub(crate) fn lost(
    cx: &Context,
    agent: &FirstFile,
    before: &dyn Fn(&str) -> Option<String>,
    after: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    if cx.scope != Scope::Project {
        return Vec::new();
    }
    let first = |text: &dyn Fn(&str) -> Option<String>| {
        let mut files = agent.files.iter().enumerate();
        files.find_map(|(i, file)| Some((i, file, text(file)?)))
    };
    let (Some((old, file, had)), Some((new, now, has))) = (first(before), first(after)) else {
        return Vec::new();
    };
    if new >= old {
        return Vec::new();
    }
    let still = Markers::tools_with_blocks(&has);
    let mut lost: Vec<String> = Vec::new();
    for tool in Markers::tools_with_blocks(&had) {
        let is_known = tool == cx.tool || still.contains(&tool) || lost.contains(&tool);
        if !is_known && !is_reference(&tool, &had) {
            lost.push(tool);
        }
    }
    let mut notes = Vec::new();
    let own = cx.own_setup.clone().unwrap_or_default();
    let block = lost.contains(&own.name);
    lost.retain(|tool| *tool != own.name);
    let source = is_source(&own, &cx.path(file));
    let text = source && Markers::own_text(&had);
    if own.name != cx.tool
        && !still.contains(&own.name)
        && (block || text)
        && own.uses(agent.harness)
    {
        notes.push(format!(
            "{} no longer loads the project's instructions in {file}: run `agent-harness-adapter install`",
            agent.agent
        ));
    }
    if !source && loses_own_text(&had, &has) {
        notes.push(format!(
            "{} no longer loads your own text in {file}, because it now loads {now} instead: move the text to {now}, and put the line @{now} in its place for Claude Code",
            agent.agent
        ));
    }
    notes.extend(lost.iter().map(|tool| lost_note(agent.agent, tool, file)));
    notes
}

/// Whether the block of `tool` in `text` is only a reference to a file, such as
/// the one that Claude Code gets. No agent of this module loads a file through
/// such a reference.
fn is_reference(tool: &str, text: &str) -> bool {
    let block = Markers::new(tool).find(text).unwrap_or_default();
    let block = block.trim();
    block.starts_with('@') && !block.contains('\n')
}

/// Whether `had` contains the user's own text, outside every tool's block, and
/// `has` doesn't contain the same lines one after the other. Blank lines don't
/// count, and neither does a line that is only a reference to a file, because
/// no agent of this module follows it. In `has`, the lines can also be in a
/// tool's block, such as a copy of the source.
// sokf-implements: HAR-14_AC-20
fn loses_own_text(had: &str, has: &str) -> bool {
    let is_text = |l: &&str| {
        let is_reference = l.starts_with('@') && !l.contains(char::is_whitespace);
        !l.is_empty() && !is_reference
    };
    let had = Markers::without_blocks(had);
    let own: Vec<&str> = had.lines().map(str::trim).filter(is_text).collect();
    let now: Vec<&str> = has.lines().map(str::trim).filter(is_text).collect();
    !own.is_empty() && !now.windows(own.len()).any(|lines| lines == own)
}

/// Whether `path` is the source of the project's instructions, or leads to it
/// through a link.
fn is_source(own: &OwnSetup, path: &Path) -> bool {
    let source = own.source.as_deref().and_then(place);
    source.is_some() && source == place(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The block of `tool`.
    fn block(tool: &str) -> String {
        format!("<!-- {tool}:harness -->\nx\n<!-- /{tool}:harness -->\n")
    }

    /// The notes for a run of `tool` that finds `CLAUDE.md` with `had`, and
    /// writes `AGENTS.md` with `has`.
    fn notes(tool: &str, had: &str, has: &str) -> Vec<String> {
        let mut cx = Context::new(tool, Scope::Project, "/none", None);
        cx.own_setup = Some(OwnSetup {
            name: "agents".into(),
            source: Some("/none/CLAUDE.md".into()),
            list: None,
        });
        let agent = FirstFile {
            harness: "a",
            agent: "A",
            files: &["AGENTS.md".into(), "CLAUDE.md".into()],
        };
        let before = |rel: &str| (rel == "CLAUDE.md").then(|| had.to_string());
        let after = |rel: &str| Some(if rel == "CLAUDE.md" { had } else { has }.to_string());
        let undone = lost(&cx, &agent, &after, &before);
        assert_eq!(undone, [""; 0], "the run deletes `AGENTS.md`");
        lost(&cx, &agent, &before, &after)
    }

    // An agent loses only what the new file doesn't have.
    // sokf-tests: HAR-14_AC-16
    // sokf-tests: HAR-14_AC-17
    #[test]
    fn a_block_in_the_new_file_is_not_lost() {
        let had = format!("Mine.\n{0}{0}{1}", block("pakf"), block("t"));
        let project = "A no longer loads the project's instructions in CLAUDE.md: run `agent-harness-adapter install`";
        let pakf = "A no longer loads pakf's instructions in CLAUDE.md: run pakf's install again";
        assert_eq!(notes("t", &had, "New.\n"), [project, pakf]);
        assert_eq!(notes("t", &had, &block("agents")), [pakf]);
        assert_eq!(notes("t", &had, &block("pakf")), [project]);
        // The project's own setup can write the file as a raw part.
        assert_eq!(notes("agents", "Mine.\n", "New.\n"), [""; 0]);
    }

    // sokf-tests: HAR-14_AC-20
    #[test]
    fn only_text_that_the_new_file_lacks_is_lost() {
        let own = format!("# A\r\n\r\n{}@AGENTS.md\r\n@you be kind\r\n", block("t"));
        assert!(loses_own_text(&own, "New.\n"));
        assert!(loses_own_text(&own, "# A\nNew.\n@you be kind\n"));
        assert!(!loses_own_text(&own, "New.\n\n# A\n@you be kind\n"));
        for none in ["", " \n", "@AGENTS.md\n", &block("t")] {
            assert!(!loses_own_text(none, "New.\n"), "{none}");
        }
    }
}
