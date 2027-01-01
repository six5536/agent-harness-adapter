//! JSON with comments and trailing commas, the form in which several
//! harnesses read their settings files.
//!
//! The module replaces each comment and each trailing comma with spaces of
//! the same length and parses the result as strict JSON. Every other
//! departure from JSON is therefore an error, and an error gives the line and
//! the column of the text as the user wrote it.
//!
//! The parser also skips a byte order mark, with which some Windows programs
//! start a file. An editor doesn't show the mark, so no column counts it.

use serde_json::Value;

/// One comment, by its span in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Comment {
    pub(crate) start: usize,
    /// The end of the comment, which for a `//` comment is before the line
    /// break.
    pub(crate) end: usize,
    /// Whether the comment starts with `//`, and so ends with its line.
    pub(crate) line: bool,
}

/// The byte order mark, which `serde_json` rejects.
const MARK: &str = "\u{feff}";

/// The byte order mark at the start of `text`, or an empty string, and then the
/// rest of `text`.
pub(crate) fn split_mark(text: &str) -> (&'static str, &str) {
    match text.strip_prefix(MARK) {
        Some(rest) => (MARK, rest),
        None => ("", text),
    }
}

/// `text` without the byte order mark at its start, if any, for a parser of
/// strict JSON.
pub fn without_mark(text: &str) -> &str {
    split_mark(text).1
}

/// A text without its comments and trailing commas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plain {
    /// The text, with a space for each byte of a comment, other than a line
    /// break, and for each trailing comma.
    pub(crate) text: String,
    /// The comments, in order.
    pub(crate) comments: Vec<Comment>,
}

/// `text` without its comments and trailing commas. A comment that doesn't
/// end, and a comma that doesn't follow an entry, stay, so that the JSON
/// parser refuses them.
pub(crate) fn plain(text: &str) -> Plain {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut comments = Vec::new();
    // `entry` is whether the token before can end an entry. `comma` is the
    // place of a comma just after such a token. It's a trailing comma when a
    // closing bracket comes next.
    let (mut entry, mut comma) = (false, None);
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        let start = i;
        i += 1;
        match (byte, bytes.get(i)) {
            (b' ' | b'\t' | b'\n' | b'\r', _) => {}
            (b'/', Some(b'/' | b'*')) => {
                let line = bytes[i] == b'/';
                let Some(end) = comment_end(bytes, i + 1, line) else {
                    break;
                };
                for b in &mut out[start..end] {
                    if !matches!(b, b'\n' | b'\r') {
                        *b = b' ';
                    }
                }
                comments.push(Comment { start, end, line });
                i = end;
            }
            (b',', _) => {
                comma = entry.then_some(start);
                entry = false;
            }
            (b']' | b'}', _) => {
                if let Some(at) = comma.take() {
                    out[at] = b' ';
                }
                entry = true;
            }
            (b'[' | b'{' | b':', _) => (entry, comma) = (false, None),
            _ => {
                if byte == b'"' {
                    i = string_end(bytes, i);
                }
                (entry, comma) = (true, None);
            }
        }
    }
    Plain {
        text: String::from_utf8(out).expect("only whole comments and commas change"),
        comments,
    }
}

/// The end of a comment whose text starts at `from`. A `line` comment ends
/// before the next line break, or at the end of the bytes. Any other comment
/// ends after the next `*/`, and the result is `None` when there's none.
fn comment_end(bytes: &[u8], from: usize, line: bool) -> Option<usize> {
    let rest = &bytes[from..];
    if line {
        let len = rest.iter().position(|b| matches!(b, b'\n' | b'\r'));
        Some(len.map_or(bytes.len(), |n| from + n))
    } else {
        let len = rest.windows(2).position(|w| w == b"*/")?;
        Some(from + len + 2)
    }
}

/// The end of a string whose opening quote is before `from`, or the end of
/// the bytes when the string has no closing quote.
fn string_end(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    while let Some(&b) = bytes.get(i) {
        i += 1;
        match b {
            b'"' => return i,
            b'\\' => i += 1,
            _ => {}
        }
    }
    bytes.len()
}

/// Parses `text`, JSON that can contain comments, `// …` and `/* … */`, and a
/// comma after the last entry of an object or an array. A byte order mark at the
/// start is left out. Any other departure from JSON is an error, with its line
/// and column in `text`, without the mark.
///
/// ```
/// use agent_harness_adapter_core::jsonc;
///
/// let value = jsonc::parse("{\n  // The theme.\n  \"theme\": \"dark\",\n}").unwrap();
/// assert_eq!(value["theme"], "dark");
/// assert!(jsonc::parse("{ theme: 'dark' }").is_err());
/// ```
pub fn parse(text: &str) -> serde_json::Result<Value> {
    serde_json::from_str(&plain(without_mark(text)).text)
}

/// Whether `text`, JSON that can contain comments, has one. A program that
/// writes a parsed value back over the file would lose it.
pub fn has_comments(text: &str) -> bool {
    !plain(text).comments.is_empty()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    #[test]
    fn comments_and_trailing_commas_are_read() {
        for (text, value) in [
            ("// a\n{}", json!({})),
            ("{}// a", json!({})),
            ("{} /* a */ // b\r\n", json!({})),
            ("[1, 2,]", json!([1, 2])),
            ("[1, /* , ] */ 2 /**/ , // ]\n ]", json!([1, 2])),
            ("{\"a\": {\"b\": [],},}", json!({"a": {"b": []}})),
            (
                "{\"a\" /* a */ : /* \" */ \"//\" // é\n}",
                json!({"a": "//"}),
            ),
            (
                "{\"a\\\"/*\": \"https://x/*\", \"b\": \"*/ \\\\\"}",
                json!({"a\"/*": "https://x/*", "b": "*/ \\"}),
            ),
            ("[1 // a\r, 2]", json!([1, 2])),
        ] {
            assert_eq!(parse(text).unwrap(), value, "{text}");
        }
    }

    #[test]
    fn every_other_departure_is_refused_at_its_place() {
        for text in [
            "",
            "// a",
            "[,]",
            "{,}",
            "[1,,]",
            "[1,,2]",
            "[1 2]",
            "[1 /* a */ 2]",
            "{\"a\":,}",
            "{\"a\",}",
            "[1],",
            "1 /* a",
            "1 /*/",
            "1 / 2",
            "tr/**/ue",
            "# a\n1",
            "{a: 1}",
            "['a']",
            "[\"a\tb\"]",
            "[\"a]",
            "[\"a\\",
            "[1,\u{a0}2]",
            "[+1]",
            "[1e999]",
            "[0x10]",
            "[NaN]",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
        let e = parse("{\n  /* é */ // b\n  \"a\": 1, /* é */ b\n}").unwrap_err();
        assert_eq!((e.line(), e.column()), (3, 20), "{e}");
    }

    #[test]
    fn a_byte_order_mark_at_the_start_is_left_out() {
        for text in ["{\"a\": 1} // b", "{\"a\": nope}", "{\n\"a\" 1}", ""] {
            let marked = format!("{MARK}{text}");
            let result = |text: &str| parse(text).map_err(|e| e.to_string());
            assert_eq!(result(&marked), result(text), "{text}");
            assert_eq!(has_comments(&marked), has_comments(text), "{text}");
        }
        // Only one mark, and only at the start.
        for text in ["\u{feff}\u{feff}{}", " \u{feff}{}", "{\u{feff}}"] {
            assert!(parse(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn a_comment_is_told_from_a_string() {
        for text in ["// a\n1", "[1 /**/]", "{} //", "[1] /* a\n */"] {
            assert!(has_comments(text), "{text}");
        }
        for text in ["", "{}", "[\"//\", \"/* a */\", \"\\\"// a\"]", "[1,]"] {
            assert!(!has_comments(text), "{text}");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        // Text without a comment or a trailing comma gives the same value, or
        // the same error at the same place, as serde_json gives.
        #[test]
        fn other_text_is_left_alone(text in "[\\[\\]{}:,\"\\\\ \n0-9a-z*]{0,24}") {
            let strict: serde_json::Result<Value> = serde_json::from_str(&text);
            match (strict, parse(&text)) {
                (Ok(a), Ok(b)) => prop_assert_eq!(a, b),
                (Err(a), Err(b)) if plain(&text).text == text => prop_assert_eq!(a.to_string(), b.to_string()),
                (Err(_), _) => {}
                (Ok(_), Err(e)) => return Err(TestCaseError::fail(e.to_string())),
            }
            prop_assert_eq!(plain(&text).text.len(), text.len());
        }
    }
}
