//! The writing of small TOML documents read by a harness as whole files,
//! such as Codex's agents and Gemini CLI's commands. The module writes them
//! with `toml_edit`, so that their strings are escaped.

use toml_edit::{DocumentMut, value};

/// A TOML document of `pairs`, each a key with a string value, in the order
/// of `pairs`.
pub(crate) fn strings(pairs: &[(&str, &str)]) -> String {
    let mut doc = DocumentMut::new();
    for (k, v) in pairs {
        doc[*k] = value(*v);
    }
    doc.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_are_escaped() {
        let text = strings(&[("name", "r"), ("prompt", "a \"b\"\nc\n")]);
        let doc: DocumentMut = text.parse().unwrap();
        assert_eq!(doc["name"].as_str(), Some("r"));
        assert_eq!(doc["prompt"].as_str(), Some("a \"b\"\nc\n"));
        assert!(text.starts_with("name = \"r\"\n"), "{text}");
    }
}
