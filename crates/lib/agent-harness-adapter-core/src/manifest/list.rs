//! The list of the harnesses that a project uses: the key `harnesses` of its
//! config. The module reads the list, finds the first
//! one of a project without a list, and writes a changed list into the
//! config's text.

use std::path::Path;

use serde_json::Value;

use crate::{
    Error, Result, eol,
    harness::{self, Context, Folders, MergeOp, Scope, render_merge},
    parse,
    toml_array::Array,
};

/// The config's key that contains the list.
const KEY: &str = "harnesses";

/// The value of the key that means every harness, and so is no list.
const ALL: &str = "all";

/// The list in `config`, the config's content: `None` when the key is absent,
/// is `null` in JSON, or is or contains `"all"`, which doesn't say which
/// harnesses the project uses. The list can contain ids that the library
/// doesn't know.
///
/// # Errors
///
/// [`Error::File`] about `display` when the value is neither `"all"` nor a
/// list of ids.
pub(crate) fn listed(config: &Value, display: &str) -> Result<Option<Vec<String>>> {
    let ids = match config.get(KEY) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(all)) if all == ALL => return Ok(None),
        Some(Value::Array(ids)) => ids
            .iter()
            .map(|id| id.as_str().map(str::to_string))
            .collect::<Option<Vec<String>>>(),
        Some(_) => None,
    };
    ids.map(chosen).ok_or_else(|| {
        Error::file(
            display,
            format!("`{KEY}` is neither `{ALL}` nor a list of ids"),
        )
    })
}

/// The list that the ids of the key give: `None` when `all` is among them,
/// because `all` means every harness in a list too, as after `--harness`, and
/// isn't an unknown id for a run to skip.
pub(crate) fn chosen(ids: Vec<String>) -> Option<Vec<String>> {
    (!ids.iter().any(|id| id == ALL)).then_some(ids)
}

/// Whether the library knows the harness `id`.
pub(crate) fn is_known(id: &str) -> bool {
    harness::find(id).is_some()
}

/// The harness's id in the name of `table`, a table of a record, whose name
/// can also give a folder.
pub(crate) fn id_of(table: &str) -> &str {
    table.split_once('@').map_or(table, |(id, _)| id)
}

/// The first list of a project without one: the harnesses of `tables`, the
/// tables of the config's record, or, when the record has none, those that
/// the files under `root` show in use. Both are in the library's order, and
/// an id of the record that the library doesn't know comes last.
pub(crate) fn first(tables: &[String], root: &Path, home: Option<&Path>) -> Vec<String> {
    if tables.is_empty() {
        return in_use(Scope::Project, root, home);
    }
    let known = harness::builtin()
        .iter()
        .map(|h| h.id().to_string())
        .filter(|id| tables.iter().any(|t| id_of(t) == id))
        .collect();
    with(known, tables.iter().map(|t| id_of(t)))
}

/// The harnesses that the files show in use at `scope`, whose root is
/// `root`, in the library's order. A harness whose folder can't be found,
/// because a variable gives a relative path, isn't among them.
pub(crate) fn in_use(scope: Scope, root: &Path, home: Option<&Path>) -> Vec<String> {
    let cx = Context::new("agents", scope, root.to_path_buf(), home.map(Into::into));
    harness::builtin()
        .iter()
        .filter(|h| h.scopes().contains(&scope))
        .filter(|h| Folders::of(h.as_ref(), scope, home).is_ok_and(|f| h.used(&cx.with_folders(f))))
        .map(|h| h.id().to_string())
        .collect()
}

/// `list` with each of `ids` that it doesn't contain added to its end.
pub(crate) fn with<I: IntoIterator<Item = S>, S: Into<String>>(
    mut list: Vec<String>,
    ids: I,
) -> Vec<String> {
    for id in ids {
        let id = id.into();
        if !list.contains(&id) {
            list.push(id);
        }
    }
    list
}

/// `text`, the config, with `list` as its list: JSON when `json` is true,
/// else TOML. Only the key `harnesses` changes. An array that is there keeps
/// its layout and its comments: the function removes its other ids, and adds
/// the missing ones to its end. A list that the config doesn't have yet has
/// one id on each line, so that Git shows and merges a change of one harness.
///
/// # Errors
///
/// [`Error::File`] about `display` when `text` doesn't parse.
pub(crate) fn write(text: &str, json: bool, display: &str, list: &[String]) -> Result<String> {
    if json {
        let ids = list.iter().cloned().map(Value::String).collect();
        let op = MergeOp::object_member(Vec::<String>::new(), KEY, Value::Array(ids));
        let written = render_merge(display, Some(text), &[op])?;
        return Ok(written.unwrap_or_else(|| text.to_string()));
    }
    let doc = parse::toml_document(text).map_err(|e| Error::file(display, e))?;
    let eol = eol::of(text);
    let table = doc.as_table();
    let mut out = text.to_string();
    let Some(item) = table.get(KEY) else {
        // The key goes below the name, above every table of the config.
        let at = ["name", "version"]
            .iter()
            .find_map(|key| table.get(key)?.span())
            .map_or(0, |value| eol::line_end(text, value.end));
        let before = if at == 0 || text[..at].ends_with('\n') {
            ""
        } else {
            eol
        };
        let array = Array::default().in_lines().with(list).to_text(eol);
        out.insert_str(at, &format!("{before}{KEY} = {array}{eol}"));
        return Ok(out);
    };
    let unplaced = || Error::Internal(format!("{display}: no place of `{KEY}` in the config"));
    let span = item.span().ok_or_else(unplaced)?;
    let array = match item.as_array() {
        None => Array::default(),
        Some(array) => Array::read(text, &span, array).ok_or_else(unplaced)?,
    };
    out.replace_range(span, &array.in_lines().with(list).to_text(eol));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    /// The TOML config `text` after [`write`] gives it the list `list`, which
    /// the function reads back to check it.
    fn toml(text: &str, list: &[&str]) -> String {
        let new = write(text, false, "c.toml", &ids(list)).unwrap();
        let value: Value = toml_edit::de::from_str(&new).unwrap();
        assert_eq!(
            listed(&value, "c.toml").unwrap().unwrap(),
            ids(list),
            "{new}"
        );
        new
    }

    #[test]
    fn the_list_is_read_from_the_config() {
        let read = |v: Value| listed(&v, "c");
        assert_eq!(read(serde_json::json!({})).unwrap(), None);
        assert_eq!(read(serde_json::json!({"harnesses": "all"})).unwrap(), None);
        assert_eq!(read(serde_json::json!({"harnesses": null})).unwrap(), None);
        assert_eq!(
            read(serde_json::json!({"harnesses": ["claude", "all"]})).unwrap(),
            None
        );
        assert_eq!(
            read(serde_json::json!({"harnesses": ["claude", "vim"]})).unwrap(),
            Some(ids(&["claude", "vim"]))
        );
        for bad in [
            serde_json::json!("claude"),
            serde_json::json!(3),
            serde_json::json!(["claude", 3]),
        ] {
            let e = read(serde_json::json!({ "harnesses": bad })).unwrap_err();
            assert_eq!(
                e.to_string(),
                "c: `harnesses` is neither `all` nor a list of ids"
            );
        }
    }

    #[test]
    fn the_first_list_comes_from_the_record_or_from_the_files() {
        let dir = crate::test_support::temp_dir("first-list");
        std::fs::write(dir.join("CLAUDE.md"), "Mine.\n").unwrap();
        std::fs::write(dir.join("GEMINI.md"), "Mine.\n").unwrap();
        assert_eq!(first(&[], &dir, None), ["claude", "gemini"]);
        assert_eq!(
            first(&ids(&["vim", "cursor", "codex@/x", "codex"]), &dir, None),
            ["codex", "cursor", "vim"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_list_goes_below_the_name() {
        assert_eq!(
            toml(
                "version = 1\nname = \"a\" # mine\n\nx = 1\n",
                &["claude", "pi"]
            ),
            "version = 1\nname = \"a\" # mine\nharnesses = [\n  \"claude\",\n  \"pi\",\n]\n\nx = 1\n"
        );
        assert_eq!(toml("name = \"a\"", &[]), "name = \"a\"\nharnesses = []\n");
        assert_eq!(toml("[t]\nx = 1\n", &[]), "harnesses = []\n[t]\nx = 1\n");
        // The value `all` is replaced, and CRLF stays.
        assert_eq!(
            toml("name = \"a\"\r\nharnesses = \"all\" # each\r\n", &["pi"]),
            "name = \"a\"\r\nharnesses = [\r\n  \"pi\",\r\n] # each\r\n"
        );
    }

    #[test]
    fn a_change_keeps_the_layout_and_the_comments() {
        let one = "harnesses = [\"claude\", 'codex']\n";
        assert_eq!(
            toml(one, &["claude", "codex", "pi"]),
            "harnesses = [\"claude\", 'codex', \"pi\"]\n"
        );
        assert_eq!(toml(one, &["codex"]), "harnesses = ['codex']\n");
        assert_eq!(toml(one, &["claude"]), "harnesses = [\"claude\"]\n");
        assert_eq!(toml(one, &[]), "harnesses = []\n");
        assert_eq!(
            toml("harnesses = [ \"a\", \"b\" ]\n", &["b"]),
            "harnesses = [ \"b\" ]\n"
        );
        assert_eq!(
            toml("harnesses = []\n", &["b"]),
            "harnesses = [\n  \"b\",\n]\n"
        );
        let many = "harnesses = [\n    # The team's, all of them.\n    \"claude\", # main\n    \"codex\", # try\n    # Later.\n]\n";
        assert_eq!(
            toml(many, &["claude", "codex", "pi"]),
            "harnesses = [\n    # The team's, all of them.\n    \"claude\", # main\n    \"codex\", # try\n    # Later.\n    \"pi\",\n]\n"
        );
        assert_eq!(
            toml(many, &["claude"]),
            "harnesses = [\n    # The team's, all of them.\n    \"claude\", # main\n    # try\n    # Later.\n]\n"
        );
        assert_eq!(
            toml(many, &["codex"]),
            "harnesses = [\n    # The team's, all of them.\n    # main\n    \"codex\", # try\n    # Later.\n]\n"
        );
        assert_eq!(
            toml(many, &[]),
            "harnesses = [\n    # The team's, all of them.\n    # main\n    # try\n    # Later.\n]\n"
        );
        // Without a comma after the last id, a comment there stays behind
        // the comma that a further id needs.
        assert_eq!(
            toml("harnesses = [\n  \"a\" # one\n]\n", &["a", "b"]),
            "harnesses = [\n  \"a\", # one\n  \"b\"\n]\n"
        );
        // Nothing moves into a comment of the line above.
        let shared = "harnesses = [\n  \"a\", # one\n  \"b\", \"c\",]\n";
        assert_eq!(
            toml(shared, &["a", "c"]),
            "harnesses = [\n  \"a\", # one\n  \"c\",]\n"
        );
        assert_eq!(toml(shared, &["a"]), "harnesses = [\n  \"a\", # one\n]\n");
        assert_eq!(
            toml("harnesses = [\r\n  \"a\",\r\n]\r\n", &["a", "b"]),
            "harnesses = [\r\n  \"a\",\r\n  \"b\",\r\n]\r\n"
        );
    }

    #[test]
    fn a_json_config_changes_only_its_list() {
        let json = |text: &str, list: &[&str]| write(text, true, "c.json", &ids(list)).unwrap();
        assert_eq!(
            json("{\n  \"name\": \"a\"\n}\n", &["claude"]),
            "{\n  \"name\": \"a\",\n  \"harnesses\": [\n    \"claude\"\n  ]\n}\n"
        );
        assert_eq!(
            json(
                "{\"harnesses\": [\"claude\", \"pi\"], \"x\": 1}",
                &["claude", "codex"]
            ),
            "{\"harnesses\": [\"claude\", \"codex\"], \"x\": 1}"
        );
        let same = "{\"harnesses\": [\"claude\"]}";
        assert_eq!(json(same, &["claude"]), same);
        assert!(write("{", true, "c.json", &[]).is_err());
        assert!(write("x = ", false, "c.toml", &[]).is_err());
    }

    fn arb_array() -> impl Strategy<Value = String> {
        let gap = "(| |\n|\n  # [a-z,\"]{0,5}\n )";
        let note = "( # [a-z,\"]{0,5}\n ?)?";
        let item =
            (note, "[a-d]", gap, gap).prop_map(|(note, id, a, b)| format!("{note}{a}\"{id}\"{b}"));
        (proptest::collection::vec(item, 0..7), any::<bool>(), gap).prop_map(
            |(items, comma, end)| {
                let comma = if comma && !items.is_empty() { "," } else { "" };
                format!("[{}{comma}{end}]", items.join(","))
            },
        )
    }

    proptest! {
        // Every change gives the list asked for, and keeps each comment and
        // the rest of the config.
        #[test]
        fn any_array_gets_the_list_and_keeps_its_comments(
            array in arb_array(),
            keep in proptest::collection::btree_set("[a-f]", 0..5),
            crlf in any::<bool>(),
            sorted in any::<bool>(),
        ) {
            let text = format!("version = 1\nharnesses = {array}\n[t]\nx = 1\n");
            let text = if crlf { text.replace('\n', "\r\n") } else { text };
            let old = listed(&toml_edit::de::from_str(&text).unwrap(), "c").unwrap().unwrap();
            let kept = with(vec![], old.into_iter().filter(|id| keep.contains(id)));
            // The array takes the list's order, whatever its own was.
            let list = if sorted { keep.into_iter().collect() } else { with(kept, keep) };
            let new = write(&text, false, "c", &list).unwrap();
            let read = listed(&toml_edit::de::from_str(&new).unwrap(), "c").unwrap().unwrap();
            prop_assert_eq!(with(vec![], read), list);
            prop_assert_eq!(new.matches('#').count(), text.matches('#').count());
            prop_assert_eq!(new.contains("\r\n"), crlf);
            prop_assert!(new.starts_with("version = 1"), "{}", new);
            prop_assert!(new.replace("\r\n", "\n").ends_with("]\n[t]\nx = 1\n"), "{}", new);
        }
    }
}
