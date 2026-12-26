//! The parsing of a file whose text can be private. The error of a parser can
//! quote a line, a value, or an unknown key of the text. The config and the
//! links of a clone can lead the library to a private file, and other people can
//! read the log of a run, so the messages of this module give only a position
//! and what the library expects.

use std::ops::Range;

use serde::de::DeserializeOwned;
use serde_json::{Value, error::Category};
use toml_edit::Document;

/// `text`, parsed as JSON of the type `T`, or a message about what is wrong.
// sokf-implements: KIT-16_AC-2
pub(crate) fn json<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    serde_json::from_str(text).map_err(|e| json_message(&e))
}

/// The value `value` of the JSON text `text` as the type `T`, or a message about
/// what is wrong.
// sokf-implements: KIT-16_AC-2
pub(crate) fn json_value<T: DeserializeOwned>(value: Value, text: &str) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| {
        // The error of a value has no position, but that of the text has one.
        let of_text = serde_json::from_str::<T>(text).err();
        json_message(&of_text.unwrap_or(e))
    })
}

/// `text`, parsed as TOML of the type `T`, or a message about what is wrong.
// sokf-implements: KIT-16_AC-2
pub(crate) fn toml<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    toml_edit::de::from_document(toml_document(text)?)
        .map_err(|e| toml_message(text, e.span(), &without_text(e.message())))
}

/// `text`, parsed as TOML, or a message about what is wrong.
// sokf-implements: KIT-16_AC-2
pub(crate) fn toml_document(text: &str) -> Result<Document<String>, String> {
    // The parser's own messages are fixed texts.
    Document::parse(text.to_string()).map_err(|e| toml_message(text, e.span(), e.message()))
}

fn json_message(e: &serde_json::Error) -> String {
    if e.classify() != Category::Data {
        // The parser's own messages are fixed texts.
        return e.to_string();
    }
    let what = without_text(&e.to_string());
    match e.line() {
        0 => what,
        line => format!("{what} at line {line} column {}", e.column()),
    }
}

/// The message `what` about the place `span` of the TOML text `text`.
pub(crate) fn toml_message(text: &str, span: Option<Range<usize>>, what: &str) -> String {
    let before = span.and_then(|s| text.get(..s.start));
    let Some(before) = before else {
        return format!("TOML parse error: {what}");
    };
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    let column = before[start..].chars().count() + 1;
    format!("TOML parse error at line {line}, column {column}: {what}")
}

/// `message`, from serde, without the values and the unknown keys that it
/// quotes from the text.
fn without_text(message: &str) -> String {
    // The names in these messages are those of the library's own types.
    if message.starts_with("missing field `") || message.starts_with("duplicate field `") {
        return without_position(message).to_string();
    }
    let kinds = [
        "invalid type",
        "invalid value",
        "invalid length",
        "unknown field",
        "unknown variant",
    ];
    let kind = kinds.iter().find(|k| message.starts_with(**k));
    let kind = kind.copied().unwrap_or("not in the expected form");
    // What serde expected comes last, and is a fixed text. A quoted value can
    // contain the same words, but only before it.
    match message.rsplit_once(", expected ") {
        Some((_, expected)) => format!("{kind}, expected {}", without_position(expected)),
        None => kind.to_string(),
    }
}

/// `message` without the position that `serde_json` adds to its end.
fn without_position(message: &str) -> &str {
    message.rsplit_once(" at line ").map_or(message, |(m, _)| m)
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[expect(dead_code, reason = "the tests read only the errors")]
    struct Shape {
        list: Vec<String>,
        kind: Option<Kind>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Kind {
        One,
        Two,
    }

    const SECRET: &str = "s3cret, expected y at line 9";

    // sokf-tests: KIT-16_AC-2
    #[test]
    fn a_json_error_gives_a_position_and_no_text() {
        let list = "invalid type, expected a sequence";
        for (text, says) in [
            (format!(r#"{{"list": "{SECRET}"}}"#), list),
            (
                format!(r#"{{"{SECRET}": 1}}"#),
                "unknown field, expected `list` or `kind`",
            ),
            (
                format!(r#"{{"list": [], "kind": "{SECRET}"}}"#),
                "unknown variant, expected `one` or `two`",
            ),
            (r#"{"kind": "one"}"#.into(), "missing field `list`"),
            (
                r#"{"list": [], "list": []}"#.into(),
                "duplicate field `list`",
            ),
            (format!("{SECRET} {{"), "expected value"),
            (format!(r#"{{"list": ["{SECRET}""#), "EOF while parsing"),
        ] {
            let e = json::<Shape>(&text).unwrap_err();
            assert!(e.starts_with(says), "{text}: {e}");
            assert!(e.contains(" at line 1 column "), "{text}: {e}");
            assert!(!e.contains("s3cret") && !e.contains("line 9"), "{e}");
        }
        let text = format!("{{\n\"list\": \"{SECRET}\"}}");
        let value = serde_json::from_str(&text).unwrap();
        let e = json_value::<Shape>(value, &text).unwrap_err();
        assert!(e.starts_with(&format!("{list} at line 2 column ")), "{e}");
        // A value can be wrong where the text isn't.
        let e = json_value::<Shape>(Value::from(SECRET), r#"{"list": []}"#).unwrap_err();
        assert_eq!(e, "invalid type, expected struct Shape");
    }

    // sokf-tests: KIT-16_AC-2
    #[test]
    fn a_toml_error_gives_a_position_and_no_text() {
        for (text, says) in [
            (
                format!("# é\nlist = '{SECRET}'\n"),
                "at line 2, column 8: invalid type, expected a sequence",
            ),
            (
                format!("list = []\n'{SECRET}' = 1\n"),
                "at line 2, column 1: unknown field, expected `list` or `kind`",
            ),
            ("list = []\né = = s3cret\n".into(), "at line 2, column 5: "),
            ("list = s3cret\n".into(), "at line 1, column 8: "),
            ("s3cret = 1\ns3cret = 2\n".into(), "at line 2, column 1: "),
        ] {
            let e = toml::<Shape>(&text).unwrap_err();
            assert!(
                e.starts_with(&format!("TOML parse error {says}")),
                "{text}: {e}"
            );
            assert!(!e.contains("s3cret") && !e.contains("line 9"), "{e}");
        }
    }

    #[test]
    fn a_message_of_another_form_gives_no_text() {
        assert_eq!(without_text("no s3cret here"), "not in the expected form");
    }
}
