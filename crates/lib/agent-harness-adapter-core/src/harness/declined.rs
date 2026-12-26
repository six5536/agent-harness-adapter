//! The declined parts: a store behind a trait, and a TOML implementation
//! that reads `[harness.<name>] without = [...]` from the tool's
//! configuration file. The user writes the file, and the library only
//! reads it.

use std::path::PathBuf;

use toml_edit::{DocumentMut, Item, TableLike};

use crate::{
    Error, Result,
    fs::{read_text, resolve_parents},
    harness::parse_toml,
};

// sokf:begin declined-store
/// Where the parts declined by a user are kept.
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
// sokf:end declined-store

/// A [`DeclinedStore`] in a TOML file: `[harness.<name>] without = [...]`.
// sokf-implements: KIT-8_AC-3
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TomlDeclined {
    path: PathBuf,
    display: String,
}

impl TomlDeclined {
    /// The store in the file `path`, such as `.tool/config.toml`, shown as
    /// `display` in refusals.
    // sokf-implements: KIT-15_AC-9
    pub fn new(path: impl Into<PathBuf>, display: impl Into<String>) -> Self {
        TomlDeclined {
            path: resolve_parents(&path.into()),
            display: display.into(),
        }
    }

    fn refuse(&self, m: &str) -> Error {
        Error::file(&self.display, m)
    }

    fn parse(&self, text: &str) -> Result<DocumentMut> {
        parse_toml(&self.display, text)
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
        let doc = self.parse(&text)?;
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
        let Some(without) = t.get("without") else {
            return Ok(Vec::new());
        };
        let not_list = || {
            self.refuse(&format!(
                "`harness.{harness}.without` isn't a list of part names"
            ))
        };
        without
            .as_array()
            .ok_or_else(not_list)?
            .iter()
            .map(|v| v.as_str().map(str::to_string).ok_or_else(not_list))
            .collect()
    }

    fn location(&self) -> String {
        self.display.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::temp_dir;

    // sokf-tests: KIT-8_AC-3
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
}
