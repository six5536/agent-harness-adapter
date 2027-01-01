//! The declined parts: a store behind a trait, and a TOML implementation
//! that reads and changes `[harness.<name>] without = [...]` in the tool's
//! configuration file. Also the warnings about a declined name that is no part.
//!
//! The user can write the file too, so a change edits only the place of the
//! list in the text. `toml_edit` gives the places, but doesn't write the text,
//! because its writer changes CRLF line endings, the spaces in a header, and the
//! end of the file.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use toml_edit::{Item, TableLike};

use crate::{
    Error, Result, eol,
    fs::{one_line, read_text, resolve_parents, write_atomic},
    harness::{Part, Scope, Tool, install::Run},
    integration,
    manifest::list,
    parse,
    toml_array::Array,
};

/// The key of the list in the table of a harness.
const KEY: &str = "without";

/// Where the parts declined by a user are kept. An install only reads the store,
/// so the trait has no method that changes it.
pub trait DeclinedStore {
    /// The declined parts of `harness`, or a refusal when the store can't
    /// be read. `install` calls this method before any write.
    fn declined(&self, harness: &str) -> Result<Vec<String>>;
    /// Where the user declines parts, such as `.tool/config.toml`. The
    /// refusal of a forced part declined by the user gives this location.
    fn location(&self) -> String {
        "the tool's configuration".to_string()
    }
}

/// A [`DeclinedStore`] in a TOML file: `[harness.<name>] without = [...]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TomlDeclined {
    path: PathBuf,
    display: String,
}

impl TomlDeclined {
    /// The store in the file `path`, such as `.tool/config.toml`, shown as
    /// `display` in refusals.
    pub fn new(path: impl Into<PathBuf>, display: impl Into<String>) -> Self {
        TomlDeclined {
            path: resolve_parents(&path.into()),
            display: display.into(),
        }
    }

    fn refuse(&self, m: &str) -> Error {
        Error::file(&self.display, m)
    }

    /// The path of the file.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Adds each of `parts` that the list of `harness` doesn't have to the list,
    /// so that the next install removes these parts from the harness's files.
    /// Creates the file, the table, and the list where there are none, and keeps
    /// the rest of the file as it is. Returns whether the file changed.
    ///
    /// The method doesn't check that the parts exist.
    /// [`part_names`](crate::harness::part_names) gives the names. When the file
    /// is a link, the method changes the file to which the link leads.
    ///
    /// # Errors
    ///
    /// When the file can't be read or written, doesn't parse, or has something
    /// else at the place of the list. The file then stays as it is.
    pub fn add<S: AsRef<str>>(&self, harness: &str, parts: &[S]) -> Result<bool> {
        let parts = parts.iter().map(AsRef::as_ref);
        let declined = list::with(self.declined(harness)?, parts);
        self.set(&[(harness.to_string(), declined)])
    }

    /// Removes `parts` from the list of `harness`, so that the next install
    /// writes these parts again. Keeps an empty list, and the rest of the file
    /// with its comments. Returns whether the file changed.
    ///
    /// # Errors
    ///
    /// As for [`add`](TomlDeclined::add).
    pub fn remove<S: AsRef<str>>(&self, harness: &str, parts: &[S]) -> Result<bool> {
        let mut declined = self.declined(harness)?;
        declined.retain(|d| !parts.iter().any(|p| p.as_ref() == d));
        self.set(&[(harness.to_string(), declined)])
    }

    /// Makes each list of `lists` the list of its harness, in one write.
    /// Returns whether the file changed.
    pub(crate) fn set(&self, lists: &[(String, Vec<String>)]) -> Result<bool> {
        let old = read_text(&self.path)?.unwrap_or_default();
        let mut text = old.clone();
        for (harness, parts) in lists {
            if self.declined_in(&text, harness)? != *parts {
                text = self.changed(&text, harness, parts)?;
            }
        }
        let has_changed = text != old;
        if has_changed {
            write_atomic(&self.path, &text)?;
        }
        Ok(has_changed)
    }

    /// The list of `harness` in `text`, the text of the file.
    fn declined_in(&self, text: &str, harness: &str) -> Result<Vec<String>> {
        let doc = parse::toml_document(text).map_err(|e| self.refuse(&e))?;
        let Some(h) =
            table(doc.get("harness")).ok_or_else(|| self.refuse("`harness` isn't a table"))?
        else {
            return Ok(Vec::new());
        };
        let Some(t) = table(h.get(harness))
            .ok_or_else(|| self.refuse(&format!("`harness.{harness}` isn't a table")))?
        else {
            return Ok(Vec::new());
        };
        let Some(without) = t.get(KEY) else {
            return Ok(Vec::new());
        };
        let not_list = || {
            self.refuse(&format!(
                "`harness.{harness}.{KEY}` isn't a list of part names"
            ))
        };
        without
            .as_array()
            .ok_or_else(not_list)?
            .iter()
            .map(|v| v.as_str().map(str::to_string).ok_or_else(not_list))
            .collect()
    }

    /// `text` with `parts` as the list of `harness`, which
    /// [`declined_in`](TomlDeclined::declined_in) has already read from it.
    fn changed(&self, text: &str, harness: &str, parts: &[String]) -> Result<String> {
        let doc = parse::toml_document(text).map_err(|e| self.refuse(&e))?;
        let unplaced = || {
            let place = format!("{}: no place for `harness.{harness}.{KEY}`", self.display);
            Error::Internal(place)
        };
        let parts = list::with(Vec::new(), parts);
        let harnesses = doc.get("harness");
        let own = harnesses.and_then(|h| h.get(harness));
        let mut out = text.to_string();
        if let Some(item) = own.and_then(|t| t.get(KEY)) {
            let span = item.span().ok_or_else(unplaced)?;
            let array = item.as_array().ok_or_else(unplaced)?;
            let array = Array::read(text, &span, array).ok_or_else(unplaced)?;
            out.replace_range(span, &array.with(&parts).to_text(eol::of(text)));
        } else {
            let array = Array::default().with(&parts).to_text("\n");
            let new = new_list(text, harness, harnesses, own, &format!("{KEY} = {array}"));
            let (at, new) = new.ok_or_else(unplaced)?;
            out.insert_str(at, &new);
        }
        // A form of the tables that `new_list` doesn't know must not break the
        // user's file.
        match self.declined_in(&out, harness) {
            Ok(list) if list::with(Vec::new(), &list) == parts => Ok(out),
            _ => Err(unplaced()),
        }
    }
}

/// The place in `text` for `line`, the first list of the harness `harness`, and
/// the text to insert there. `harnesses` is the item `harness` of the file, and
/// `own` is the harness's item in it.
fn new_list(
    text: &str,
    harness: &str,
    harnesses: Option<&Item>,
    own: Option<&Item>,
    line: &str,
) -> Option<(usize, String)> {
    let eol = eol::of(text);
    // The place after the opening brace of an inline table. A dotted key in an
    // inline table also gives such a table, but one without braces.
    let braces = |item: &Item| {
        let table = item.as_inline_table().filter(|t| !t.is_dotted())?;
        Some(table.span()?.start + 1)
    };
    let inside = |at: usize, line: &str| {
        let is_empty = text[at..].trim_start().starts_with('}');
        let end = match (is_empty, text[at..].starts_with('}')) {
            (true, true) => " ",
            (true, false) => "",
            (false, _) => ",",
        };
        (at, format!(" {line}{end}"))
    };
    let key = toml_edit::Key::new(harness).to_string();
    if let Some(at) = own.and_then(braces) {
        return Some(inside(at, line));
    }
    if let Some(at) = harnesses.and_then(braces) {
        return Some(match own {
            Some(_) => inside(at, &format!("{key}.{line}")),
            None => inside(at, &format!("{key} = {{ {line} }}")),
        });
    }
    match own.and_then(Item::as_table) {
        // The keys of the harness are dotted, as in `claude.x = 1`, and TOML
        // allows no header for such a table.
        Some(own) if own.is_dotted() => {
            let is_header = |item: &Item| item.as_table().is_some_and(|t| !t.is_dotted());
            let keys = own.iter().filter(|(_, item)| !is_header(item));
            let keys = keys.filter_map(|(k, _)| Some(own.key(k)?.span()?.start));
            let first = keys.min()?;
            let start = text[..first].rfind('\n').map_or(top(text), |n| n + 1);
            Some((start, format!("{}{line}{eol}", &text[start..first])))
        }
        Some(own) if !own.is_implicit() => {
            let at = eol::line_end(text, own.span()?.end);
            Some((at, format!("{}{line}{eol}", ended(&text[..at], eol))))
        }
        _ => {
            let blank = if text[top(text)..].trim().is_empty() || text.ends_with(&eol.repeat(2)) {
                ""
            } else {
                eol
            };
            let end = ended(text, eol);
            let table = format!("{end}{blank}[harness.{key}]{eol}{line}{eol}");
            Some((text.len(), table))
        }
    }
}

/// The start of the first line of `text`, after a byte order mark.
fn top(text: &str) -> usize {
    text.len() - text.trim_start_matches('\u{feff}').len()
}

/// The line break that `text` needs at its end before another line.
fn ended<'a>(text: &str, eol: &'a str) -> &'a str {
    if text[top(text)..].is_empty() || text.ends_with('\n') {
        ""
    } else {
        eol
    }
}

/// `Some(None)` for no item, `Some(Some(table))` for a table, `None` for
/// an item of another type.
#[expect(
    clippy::option_option,
    reason = "the three states are no item, a table, and an item of another type"
)]
fn table(item: Option<&Item>) -> Option<Option<&dyn TableLike>> {
    match item {
        None => Some(None),
        Some(i) => i.as_table_like().map(Some),
    }
}

impl DeclinedStore for TomlDeclined {
    fn declined(&self, harness: &str) -> Result<Vec<String>> {
        let Some(text) = read_text(&self.path)? else {
            return Ok(Vec::new());
        };
        self.declined_in(&text, harness)
    }

    fn location(&self) -> String {
        self.display.clone()
    }
}

/// The warnings about the names that the user declined for a named harness of
/// `run` and that are no part of `tool`, such as a misspelt one. A part of
/// another harness or of another scope isn't such a name, because a tool can
/// read one list for several. Neither is the name of an item, because the tool
/// can declare the item in a later run, nor a part that the record still has.
/// `location` is where the user declines parts.
pub(super) fn unknown_warnings<T: Tool + ?Sized>(
    tool: &T,
    run: &Run,
    location: &str,
) -> Vec<String> {
    let recorded = &run.record.harnesses;
    let mut unknown: Vec<(&str, &str)> = Vec::new();
    for m in run.members.iter().filter(|m| m.named) {
        for name in &m.refused {
            let is_known = name.parse::<integration::Item>().is_ok()
                || recorded.values().any(|parts| parts.contains_key(name))
                || run.members.iter().any(|m| m.profile.part(name).is_some());
            if !is_known && !unknown.contains(&(m.harness.id(), name)) {
                unknown.push((m.harness.id(), name));
            }
        }
    }
    if unknown.is_empty() {
        return Vec::new();
    }
    let harnesses = tool.harnesses();
    let mut raw = BTreeSet::new();
    for scope in [Scope::Project, Scope::User, Scope::Local] {
        let integration = tool.integration(scope);
        for h in &harnesses {
            let parts = integration.parts_for(h.id()).map(Part::name);
            raw.extend(parts.map(str::to_string));
        }
    }
    unknown.retain(|(_, name)| !raw.contains(*name));
    let warning = |(id, name): (&str, &str)| {
        format!(
            "{id}: {} declines `{}`, but the tool has no part of that name; correct the name, or delete it",
            one_line(location),
            one_line(name)
        )
    };
    unknown.into_iter().map(warning).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::temp_dir;

    #[test]
    fn the_toml_store_reads() {
        let dir = temp_dir("declined-store");
        let store = TomlDeclined::new(dir.join("sub/config.toml"), "sub/config.toml");
        assert_eq!(store.location(), "sub/config.toml");
        assert_eq!(store.declined("claude").unwrap(), Vec::<String>::new());
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let text = "# mine\n[harness.claude] # kept\nwithout = [\"hooks\"]\n";
        std::fs::write(&store.path, text).unwrap();
        assert_eq!(store.declined("claude").unwrap(), vec!["hooks".to_string()]);
        assert_eq!(store.declined("other").unwrap(), Vec::<String>::new());
        assert_eq!(std::fs::read_to_string(&store.path).unwrap(), text);
        std::fs::write(
            &store.path,
            "harness = { claude = { without = [\"skills\"] } }\n",
        )
        .unwrap();
        assert_eq!(
            store.declined("claude").unwrap(),
            vec!["skills".to_string()]
        );
        for (text, empty) in [("[machines]\n", true), ("[harness.claude]\nx = 1\n", true)] {
            std::fs::write(&store.path, text).unwrap();
            assert_eq!(store.declined("claude").unwrap().is_empty(), empty);
        }
        for (text, why) in [
            ("harness = 1\n", "`harness` isn't a table"),
            ("[harness]\nclaude = 1\n", "`harness.claude` isn't a table"),
            (
                "[harness.claude]\nwithout = 1\n",
                "isn't a list of part names",
            ),
            (
                "[harness.claude]\nwithout = [1]\n",
                "isn't a list of part names",
            ),
            ("[harness\n", "sub/config.toml: "),
        ] {
            std::fs::write(&store.path, text).unwrap();
            let e = store.declined("claude").unwrap_err();
            assert!(e.to_string().contains(why), "{e}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
    /// The file `text` after the store makes `parts` the list of `harness`.
    fn after(text: &str, harness: &str, parts: &[&str]) -> Result<String> {
        let store = TomlDeclined::new("none/config.toml", "config.toml");
        let parts: Vec<String> = parts.iter().map(ToString::to_string).collect();
        store.changed(text, harness, &parts)
    }

    #[test]
    fn a_first_list_goes_where_the_file_has_its_harnesses() {
        for (text, new) in [
            ("", "[harness.claude]\nwithout = [\"a\"]\n"),
            (
                "x = 1 # kept",
                "x = 1 # kept\n\n[harness.claude]\nwithout = [\"a\"]\n",
            ),
            (
                "\u{feff}x  =  1\r\n\r\n",
                "\u{feff}x  =  1\r\n\r\n[harness.claude]\r\nwithout = [\"a\"]\r\n",
            ),
            (
                "[ harness . \"claude\" ] # kept\r\n# c\r\nx=1\r\n[y]\r\n",
                "[ harness . \"claude\" ] # kept\r\nwithout = [\"a\"]\r\n# c\r\nx=1\r\n[y]\r\n",
            ),
            ("[harness.claude]", "[harness.claude]\nwithout = [\"a\"]\n"),
            (
                "[harness.claude.sub]\nx = 1\n",
                "[harness.claude.sub]\nx = 1\n\n[harness.claude]\nwithout = [\"a\"]\n",
            ),
            (
                "harness.codex.without = []\n",
                "harness.codex.without = []\n\n[harness.claude]\nwithout = [\"a\"]\n",
            ),
            (
                "[harness]\n  claude . x.y = 1\n[harness.claude.z]\n",
                "[harness]\n  claude . without = [\"a\"]\n  claude . x.y = 1\n[harness.claude.z]\n",
            ),
            (
                "\u{feff}harness.claude.x = 1\n",
                "\u{feff}harness.claude.without = [\"a\"]\nharness.claude.x = 1\n",
            ),
            (
                "[harness]\nclaude = {}\n",
                "[harness]\nclaude = { without = [\"a\"] }\n",
            ),
            (
                "harness = { claude = { } }\n",
                "harness = { claude = { without = [\"a\"] } }\n",
            ),
            (
                "harness = { claude = { x = 1 } }\n",
                "harness = { claude = { without = [\"a\"], x = 1 } }\n",
            ),
            (
                "harness = { claude.x = 1 }\n",
                "harness = { claude.without = [\"a\"], claude.x = 1 }\n",
            ),
            (
                "harness = { codex = {} }\n",
                "harness = { claude = { without = [\"a\"] }, codex = {} }\n",
            ),
        ] {
            assert_eq!(after(text, "claude", &["a"]).unwrap(), new, "{text:?}");
        }
        // A tool can give its own harness an id that TOML needs in quotes.
        assert_eq!(
            after("", "my agent", &["a\"b"]).unwrap(),
            "[harness.\"my agent\"]\nwithout = ['a\"b']\n"
        );
    }

    #[test]
    fn a_change_of_a_list_keeps_its_layout_and_comments() {
        for (text, parts, new) in [
            (
                "[harness.claude]\r\nwithout = [\r\n  'a', # why\r\n  # next\r\n  'b'\r\n]\r\nx  = 1",
                &["b", "c"][..],
                "[harness.claude]\r\nwithout = [\r\n  # why\r\n  # next\r\n  'b',\r\n  \"c\"\r\n]\r\nx  = 1",
            ),
            (
                "harness={claude={without=[ 'a' ],x=1}}",
                &["a", "b"],
                "harness={claude={without=[ 'a', \"b\" ],x=1}}",
            ),
            (
                "harness.claude.without = [ ] # none\n",
                &["a"],
                "harness.claude.without = [\"a\"] # none\n",
            ),
            (
                "harness.claude.without = ['b', 'a', 'b'] # both\n",
                &["b", "a", "c"],
                "harness.claude.without = ['b', 'a', 'b', \"c\"] # both\n",
            ),
            (
                "harness.claude.without = ['b', 'a', 'b'] # both\n",
                &[],
                "harness.claude.without = [] # both\n",
            ),
        ] {
            assert_eq!(after(text, "claude", parts).unwrap(), new, "{text:?}");
        }
    }

    #[test]
    fn the_store_adds_and_removes_names() {
        let dir = temp_dir("declined-write");
        let store = TomlDeclined::new(dir.join("sub/config.toml"), "sub/config.toml");
        let text = || std::fs::read_to_string(&store.path).unwrap();
        assert!(!store.remove("claude", &["hooks"]).unwrap());
        assert!(!store.add::<&str>("claude", &[]).unwrap());
        assert!(!store.path.exists());
        assert!(store.add("claude", &["hooks", "mcp", "hooks"]).unwrap());
        assert_eq!(text(), "[harness.claude]\nwithout = [\"hooks\", \"mcp\"]\n");
        assert!(!store.add("claude", &["mcp"]).unwrap());
        assert!(store.remove("claude", &["hooks", "x"]).unwrap());
        assert_eq!(store.declined("claude").unwrap(), ["mcp"]);
        assert!(store.add("codex", &["hooks"]).unwrap());
        assert!(store.remove("claude", &["mcp"]).unwrap());
        assert_eq!(
            text(),
            "[harness.claude]\nwithout = []\n\n[harness.codex]\nwithout = [\"hooks\"]\n"
        );
        for wrong in ["harness = 1\n", "[harness.claude]\nwithout = 1\n", "[x\n"] {
            std::fs::write(&store.path, wrong).unwrap();
            assert!(store.add("claude", &["hooks"]).is_err(), "{wrong}");
            assert_eq!(text(), wrong);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
