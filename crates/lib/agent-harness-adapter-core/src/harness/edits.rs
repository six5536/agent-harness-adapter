//! `edits`: how each edited part differs from the tool's content, as the
//! text that `install` would write and the text found, for a caller to
//! show as a patch.

use serde::Serialize;
use serde_json::Value;

use crate::{
    Result,
    fs::read_text,
    harness::{
        Bounds, InstallOptions, Scope, State, Tool,
        examine::Examined,
        install::{Run, run},
        leftover::{Fate, For, leftovers},
        meaning,
        merge::entries_forced,
        state::{Found, Observed, expected, observe},
    },
};

// sokf:begin edit
/// One file of an edited part: the text that `install` would write, and the
/// text found.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Edit {
    /// The harness's id.
    pub harness: String,
    /// The part's name.
    pub part: String,
    /// The file's path, relative to the root and `/`-separated, or the
    /// location of an external part. The path is a whole path when a
    /// variable moved the harness's folder out of the root.
    pub path: String,
    /// The text that `install` would write, or an empty text for a part
    /// that the tool no longer declares.
    pub expected: String,
    /// The text found, or an empty text when the file is missing.
    pub found: String,
}
// sokf:end edit

/// The edits of the parts of `harnesses` at `scope` whose state is edited:
/// one edit for each file whose meaning differs from the tool's, in the
/// order in which `status` reports the parts. Writes nothing.
// sokf-implements: KIT-25_AC-1
pub fn edits<T: Tool + ?Sized, I: IntoIterator<Item = S>, S: AsRef<str>>(
    tool: &T,
    harnesses: I,
    scope: Scope,
) -> Result<Vec<Edit>> {
    edits_within(tool, harnesses, scope, None)
}

/// [`edits`] of a setup with the limit `bounds`. Returns an error instead of
/// the text of a file outside the limit.
pub(crate) fn edits_within<T: Tool + ?Sized, I: IntoIterator<Item = S>, S: AsRef<str>>(
    tool: &T,
    harnesses: I,
    scope: Scope,
    bounds: Option<Bounds>,
) -> Result<Vec<Edit>> {
    let named = harnesses.into_iter().map(|s| s.as_ref().to_string());
    let options = InstallOptions {
        bounds,
        ..InstallOptions::new(named, scope)
    };
    let mut run = run(tool, &options)?;
    let shared = run.share()?;
    let examined = run.examine(&shared)?;
    let left = leftovers(&run, &shared, &examined, For::Install, |_, _, _| false);
    let mut out = Vec::new();
    for (i, m) in run.members.iter().enumerate().filter(|(_, m)| m.named) {
        let id = m.harness.id();
        for e in examined
            .iter()
            .filter(|e| e.member == i && e.state == State::Edited)
        {
            let found = match observe(&run.cx, &e.observed_part(), &e.path, &run.markers)? {
                Observed::Present(f) => Some(f),
                Observed::Absent => None,
            };
            let (want, found) = match rule_entries(&run, e)? {
                Some((want, found)) => (want, Some(found)),
                None => (expected(e.part), found),
            };
            for text in texts(&e.path, want, found) {
                if !text.same {
                    run.check_shown(e, &text.path)?;
                    out.push(Edit {
                        harness: id.to_string(),
                        part: e.part.name().to_string(),
                        path: text.path,
                        expected: text.expected,
                        found: text.found,
                    });
                }
            }
        }
        // A forced install removes a part that the tool no longer declares,
        // so the expected text of such a part is empty.
        for part in left.report_dropped(i, For::Install, false).0 {
            if part.state != State::Edited {
                continue;
            }
            for l in left.of(i, &part.part) {
                let mut texts: Vec<(String, String)> = Vec::new();
                for p in l.pieces.iter().filter(|p| p.fate == Fate::Changed) {
                    let path = l.file(p);
                    // The changed entries of one file are one edit.
                    match texts.iter_mut().find(|(file, _)| *file == path) {
                        Some((_, found)) => found.push_str(&p.found),
                        None => texts.push((path, p.found.clone())),
                    }
                }
                out.extend(texts.into_iter().map(|(path, found)| Edit {
                    harness: id.to_string(),
                    part: part.part.clone(),
                    path,
                    expected: String::new(),
                    found,
                }));
            }
        }
    }
    Ok(out)
}

/// The entries that a forced install would leave for `e`, and those that the
/// file has now, for a merge part with ordered rules, whose effects in the file
/// can be the user's. `None` for another part, or for a file that is absent.
fn rule_entries(run: &Run, e: &Examined<'_>) -> Result<Option<(Found, Found)>> {
    if !e.merged.has_rules() {
        return Ok(None);
    }
    let Some(text) = read_text(&run.cx.path(&e.path))? else {
        return Ok(None);
    };
    let (want, found) = entries_forced(&e.path, &text, &e.merged.write)?;
    Ok(Some((Found::Entries(want), Found::Entries(found))))
}

/// One file's path, its expected text, its found text, and whether the two
/// texts mean the same.
#[derive(Debug, PartialEq, Eq)]
struct Text {
    path: String,
    expected: String,
    found: String,
    same: bool,
}

/// The texts of each file of a part at `path`, compared in the way that the
/// states compare them.
// sokf-implements: KIT-25_AC-2
fn texts(path: &str, want: Found, have: Option<Found>) -> Vec<Text> {
    match (want, have) {
        (Found::Files(want), have) => {
            let have = match have {
                Some(Found::Files(f)) => f,
                _ => Vec::new(),
            };
            want.into_iter()
                .map(|(rel, expected)| {
                    let found = have.iter().find(|(r, _)| *r == rel).map(|(_, t)| t);
                    let same = found.is_some_and(|found| {
                        meaning::same(&meaning::file(&rel, &expected), &meaning::file(&rel, found))
                    });
                    Text {
                        path: format!("{path}/{rel}"),
                        expected,
                        found: found.cloned().unwrap_or_default(),
                        same,
                    }
                })
                .collect()
        }
        (Found::Block { file, text }, have) => {
            let found = match have {
                Some(Found::Block { text, .. }) => Some(text),
                _ => None,
            };
            let same = found.as_ref().is_some_and(|found| {
                meaning::same(&meaning::block(&file, &text), &meaning::block(&file, found))
            });
            vec![Text {
                path: path.to_string(),
                expected: text,
                found: found.unwrap_or_default(),
                same,
            }]
        }
        (Found::Text(want), have) => {
            let found = match have {
                Some(Found::Text(t)) => Some(t),
                _ => None,
            };
            let same = found
                .as_ref()
                .is_some_and(|found| meaning::same(&meaning::text(&want), &meaning::text(found)));
            vec![Text {
                path: path.to_string(),
                expected: want,
                found: found.unwrap_or_default(),
                same,
            }]
        }
        (Found::Entries(want), have) => {
            let have = match have {
                Some(Found::Entries(e)) => e,
                _ => Vec::new(),
            };
            let same = want == have;
            vec![Text {
                path: path.to_string(),
                expected: pretty(want),
                found: pretty(have),
                same,
            }]
        }
    }
}

/// `entries` as a pretty JSON array, with a final newline.
fn pretty(entries: Vec<Value>) -> String {
    let mut text = serde_json::to_string_pretty(&Value::Array(entries)).unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn text(path: &str, expected: &str, found: &str, same: bool) -> Text {
        Text {
            path: path.into(),
            expected: expected.into(),
            found: found.into(),
            same,
        }
    }

    // sokf-tests: KIT-25_AC-2
    #[test]
    fn each_kind_gives_its_texts() {
        let files = texts(
            ".claude/skills",
            Found::Files(vec![
                ("t/SKILL.md".into(), "new\n".into()),
                ("t/a.md".into(), "*a*\n".into()),
            ]),
            Some(Found::Files(vec![
                ("t/SKILL.md".into(), "mine\n".into()),
                ("t/a.md".into(), "_a_\n".into()),
            ])),
        );
        assert_eq!(
            files,
            [
                text(".claude/skills/t/SKILL.md", "new\n", "mine\n", false),
                text(".claude/skills/t/a.md", "*a*\n", "_a_\n", true),
            ]
        );
        let missing = texts(
            "d",
            Found::Files(vec![("a".into(), "a\n".into())]),
            Some(Found::Files(vec![])),
        );
        assert_eq!(missing, [text("d/a", "a\n", "", false)]);
        let block = |t: &str| Found::Block {
            file: "AGENTS.md".into(),
            text: t.into(),
        };
        assert_eq!(
            texts("AGENTS.md", block("ours"), Some(block("mine"))),
            [text("AGENTS.md", "ours", "mine", false)]
        );
        assert!(texts("AGENTS.md", block("*ours*"), Some(block("_ours_")))[0].same);
        let merge = texts(
            ".claude/settings.json",
            Found::Entries(vec![json!("Bash(t:*)")]),
            Some(Found::Entries(vec![])),
        );
        assert_eq!(merge[0].expected, "[\n  \"Bash(t:*)\"\n]\n");
        assert_eq!(merge[0].found, "[]\n");
        assert!(!merge[0].same);
        let ext = texts("ext:x", Found::Text("a".into()), None);
        assert_eq!(ext, [text("ext:x", "a", "", false)]);
        assert!(
            texts(
                "ext:x",
                Found::Text("a\n".into()),
                Some(Found::Text("a\r\n".into()))
            )[0]
            .same
        );
    }
}
