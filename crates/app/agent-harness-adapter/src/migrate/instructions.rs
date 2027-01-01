//! The move of `CLAUDE.md`'s own text into the source of the instructions.

use std::path::{Path, PathBuf};

use agent_harness_adapter_core::{Item, fs as kit_fs, harness::Markers};

use super::{Move, Places, Plan, read};
use crate::error::Result;

/// Plans the move of `CLAUDE.md`'s own text (outside every tool's markers) into
/// the instructions source, under a heading when that has text already. The text
/// stays when both paths lead to one file, when [`Sources::target`] gives no
/// source, and when the text imports a file that Claude Code wouldn't find from
/// the source.
///
/// [`Sources::target`]: super::Sources::target
pub(super) fn instructions(p: &Places, root: &Path, plan: &mut Plan) -> Result<()> {
    let Some(text) = read(&p.claude_md)? else {
        return Ok(());
    };
    let from = kit_fs::shown(root, &p.claude_md);
    let source = p.sources.get(Item::Instructions);
    if let Some(source) = source
        && kit_fs::place(&p.claude_md) == kit_fs::place(source)
    {
        let to = kit_fs::shown(root, source);
        plan.left.push(if from == to {
            format!("{from} (already the config's source)")
        } else {
            format!("{from} (the same file as {to})")
        });
        return Ok(());
    }
    let (own, mut kept) = Markers::split(&text);
    let home = if p.in_project {
        kit_fs::home_dir()
    } else {
        Some(root.to_path_buf())
    };
    let dir = p.claude_md.parent().unwrap_or(root);
    let agents_md = p.in_project.then(|| root.join("AGENTS.md"));
    let mut moving = String::new();
    for line in own.lines() {
        let leads_to = |file: Option<&Path>| {
            file.is_some_and(|file| imports_file(line, file, dir, home.as_deref()))
        };
        let is_of_source = leads_to(source);
        // The install writes the import of the source again.
        if is_of_source && is_only_import(line) {
            continue;
        }
        // In the source, the line would import the file that contains it. Claude
        // Code loads another tool's block in `AGENTS.md` only through such a line,
        // and every other agent loads that file itself.
        let to = if is_of_source || leads_to(agents_md.as_deref()) {
            &mut kept
        } else {
            &mut moving
        };
        if !to.is_empty() && !to.ends_with('\n') {
            to.push('\n');
        }
        to.extend([line, "\n"]);
    }
    let own = moving.trim();
    if own.is_empty() {
        return Ok(());
    }
    let source = match p.sources.target(Item::Instructions) {
        Ok(source) => source,
        Err(why) => {
            plan.left.push(format!("{from} ({why})"));
            return Ok(());
        }
    };
    let to_dir = source.parent().unwrap_or(root);
    if let Some(import) = imports(own).find(|path| is_lost(path, dir, to_dir)) {
        plan.left.push(format!(
            "{from} (it imports `@{import}`, a path relative to its own folder; to give the text to every agent, move it to {} yourself, and correct the path)",
            kit_fs::shown(root, source)
        ));
        return Ok(());
    }
    let target = read(source)?.unwrap_or_default();
    let is_added = !target.contains(own);
    plan.keep_source(root, &p.claude_md, source, is_added);
    let merged = if target.trim().is_empty() {
        format!("{own}\n")
    } else if !is_added {
        target
    } else {
        format!("{}\n\n## From CLAUDE.md\n\n{own}\n", target.trim_end())
    };
    plan.add_move(
        Move {
            what: "instructions".into(),
            from: p.claude_md.clone(),
            to: source.to_path_buf(),
        },
        source,
    );
    plan.writes.push((source.to_path_buf(), Some(merged)));
    plan.writes.push((p.claude_md.clone(), Some(kept)));
    Ok(())
}

/// Whether `line`, in a file of the directory `dir`, imports `file`.
fn imports_file(line: &str, file: &Path, dir: &Path, home: Option<&Path>) -> bool {
    imports(line).any(|path| {
        let path = match (path.strip_prefix("~/"), home) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => dir.join(path),
        };
        let place = kit_fs::place(&path);
        place.is_some() && place == kit_fs::place(file)
    })
}

/// Whether `line` has nothing but one import.
fn is_only_import(line: &str) -> bool {
    let line = line.trim().replace("\\ ", "");
    line.starts_with('@') && !line.contains(char::is_whitespace)
}

/// The path of each import in `text`, as Claude Code finds them: an `@` after
/// white space or at the start, and then the path up to the next white space that
/// isn't escaped, or up to a `#`.
fn imports(text: &str) -> impl Iterator<Item = String> {
    let starts = text.match_indices('@').map(|(at, _)| at);
    let starts = starts.filter(|at| {
        text[..*at]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace)
    });
    starts.map(|at| {
        let mut path = String::new();
        let mut rest = text[at + 1..].chars().peekable();
        while let Some(c) = rest.next_if(|c| !c.is_whitespace() && *c != '#') {
            let space = (c == '\\').then(|| rest.next_if_eq(&' ')).flatten();
            path.push(space.unwrap_or(c));
        }
        path
    })
}

/// Whether the import of `path` finds a file from the directory `from`, and not
/// the same one from `to`. An import that finds no file has no effect, so a
/// name such as `@user` doesn't count.
fn is_lost(path: &str, from: &Path, to: &Path) -> bool {
    let file: PathBuf = from.join(path);
    !path.is_empty() && file.is_file() && kit_fs::place(&file) != kit_fs::place(&to.join(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_import_ends_at_a_space_that_is_not_escaped() {
        // `\u{9}` is a tab. After `\t`, the scan of the public files would take the
        // import for an email address.
        let text = "@a.md and @b/c\\ d.md\nmail x@example.com, `@z`\n\u{9}@e.md#part (@f)";
        let found: Vec<String> = imports(text).collect();
        assert_eq!(found, ["a.md", "b/c d.md", "e.md"]);
    }
}
