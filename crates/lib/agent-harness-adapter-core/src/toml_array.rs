//! A change of a TOML array of strings, such as the list of harnesses in a
//! config, that keeps the layout and the comments of the array. The module
//! edits the text at the places given by the parser, because the writer of
//! `toml_edit` changes CRLF line endings and a header's spaces.

use std::ops::Range;

/// The text of a TOML array of strings, in the pieces that a change keeps. Its
/// line breaks are LF.
#[derive(Debug, Default)]
pub(crate) struct Array {
    items: Vec<Item>,
    /// Whether a comma follows the last id.
    comma: bool,
    /// The text after the last id's line, up to the closing bracket.
    tail: String,
}

/// One id of an [`Array`].
#[derive(Debug)]
struct Item {
    id: String,
    /// The text before the id: the space, and the comments on the lines
    /// above it.
    lead: String,
    /// The id as the file has it, with its quotes.
    raw: String,
    /// The text between the id and its comma.
    post: String,
    /// The rest of the id's line after the comma, such as a comment.
    note: String,
}

/// `text` before and after its first comma outside a comment, or `None` when
/// it has no such comma.
fn split_comma(text: &str) -> Option<(&str, &str)> {
    let mut comment = false;
    for (i, c) in text.char_indices() {
        match c {
            '#' => comment = true,
            '\n' => comment = false,
            ',' if !comment => return Some((&text[..i], &text[i + 1..])),
            _ => {}
        }
    }
    None
}

/// `text` before and from its first line break. A text without one has only
/// the second part.
fn split_line(text: &str) -> (String, String) {
    let (note, rest) = text.split_at(text.find('\n').unwrap_or(0));
    (note.to_string(), rest.to_string())
}

/// `text` without its last line, which is the indent of what follows.
fn above(text: &str) -> &str {
    &text[..text.rfind('\n').unwrap_or(0)]
}

/// `text` after the comments `left`, from which a line break separates it.
fn below(left: &str, text: &str) -> String {
    let eol = if left.is_empty() || text.starts_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("{left}{eol}{text}")
}

impl Array {
    /// The array `array` of `text` at `span`, or `None` when it has a value that
    /// isn't a string, or the parser gave no place for a value.
    pub(crate) fn read(text: &str, span: &Range<usize>, array: &toml_edit::Array) -> Option<Self> {
        let ids = array.iter();
        let ids = ids.map(|v| Some((v.as_str()?.to_string(), v.span()?)));
        let ids: Vec<(String, Range<usize>)> = ids.collect::<Option<_>>()?;
        let lf = |range: Range<usize>| text[range].replace("\r\n", "\n");
        let mut out = Array::default();
        let mut from = span.start + 1;
        for (id, at) in &ids {
            let gap = lf(from..at.start);
            let lead = match out.items.last_mut() {
                None => gap,
                Some(last) => {
                    let (post, rest) = split_comma(&gap).unwrap_or(("", &gap));
                    last.post = post.to_string();
                    let (note, lead) = split_line(rest);
                    last.note = note;
                    lead
                }
            };
            out.items.push(Item {
                id: id.clone(),
                lead,
                raw: lf(at.clone()),
                post: String::new(),
                note: String::new(),
            });
            from = at.end;
        }
        let end = lf(from..span.end - 1);
        let Some(last) = out.items.last_mut() else {
            out.tail = end;
            return Some(out);
        };
        let rest = match split_comma(&end) {
            Some((post, rest)) => {
                last.post = post.to_string();
                out.comma = true;
                rest
            }
            None => &end,
        };
        (last.note, out.tail) = split_line(rest);
        Some(out)
    }

    /// Whether the array has neither an id nor a comment.
    fn is_blank(&self) -> bool {
        self.items.is_empty() && self.tail.trim().is_empty()
    }

    /// The array with each id that [`with`](Array::with) adds on a separate
    /// line, if the array has no layout yet.
    pub(crate) fn in_lines(mut self) -> Self {
        if self.is_blank() {
            self.tail = "\n".to_string();
            self.comma = true;
        }
        self
    }

    /// The array with exactly the ids of `list`: without each other id,
    /// whose comments stay, and with each missing id at its end. An array that
    /// has no layout yet gets its ids on one line.
    pub(crate) fn with(mut self, list: &[String]) -> Self {
        if self.is_blank() && !self.tail.contains('\n') {
            self.tail.clear();
        }
        let lines = self.tail.contains('\n') || self.items.iter().any(|i| i.lead.contains('\n'));
        let indent = self
            .items
            .iter()
            .rev()
            .find_map(|i| Some(i.lead[i.lead.rfind('\n')? + 1..].to_string()))
            .unwrap_or_else(|| "  ".to_string());
        let first = self.items.first().map(|i| i.lead.clone());
        // The comments of the removed ids, each on a separate line.
        let mut left = String::new();
        let mut items = Vec::new();
        for mut item in std::mem::take(&mut self.items) {
            if list.contains(&item.id) {
                item.lead = below(&std::mem::take(&mut left), &item.lead);
                items.push(item);
                continue;
            }
            left.push_str(above(&item.lead));
            for line in item.post.lines().chain([item.note.as_str()]) {
                if !line.trim().is_empty() {
                    left.push('\n');
                    left.push_str(&indent);
                    left.push_str(line.trim());
                }
            }
        }
        self.tail = below(&left, &self.tail);
        if let (Some(item), Some(first)) = (items.first_mut(), first)
            && !item.lead.contains('\n')
            && !first.contains('\n')
        {
            item.lead = first;
        }
        for id in list {
            if items.iter().any(|i| i.id == *id) {
                continue;
            }
            let lead = if lines {
                // The new id goes below the comments at the array's end.
                let end = self.tail.rfind('\n').unwrap_or(0);
                let above: String = self.tail.drain(..end).collect();
                format!("{above}\n{indent}")
            } else if items.is_empty() {
                String::new()
            } else {
                " ".to_string()
            };
            items.push(Item {
                id: id.clone(),
                lead,
                raw: toml_edit::Value::from(id.as_str()).to_string(),
                post: String::new(),
                note: String::new(),
            });
        }
        // Only a first list, which replaces `all`, can order the ids that
        // stay in another way. Each id moves with its comments, and in an
        // array on one line, the spaces stay where they are. An id that the
        // array has twice stays in both places.
        let place = |i: &Item| list.iter().position(|id| *id == i.id);
        let mut order: Vec<&String> = Vec::new();
        for item in &items {
            if !order.contains(&&item.id) {
                order.push(&item.id);
            }
        }
        if !order.into_iter().eq(list) {
            let leads: Vec<String> = items.iter().map(|i| i.lead.clone()).collect();
            items.sort_by_key(place);
            if !lines {
                for (item, lead) in items.iter_mut().zip(leads) {
                    item.lead = lead;
                }
            }
        }
        // The text after a comment starts on a new line, because the change
        // can have removed the id that followed, with its line break.
        for n in 0..items.len() {
            if !items[n].note.contains('#') {
                continue;
            }
            let (next, indent) = match items.get_mut(n + 1) {
                Some(item) => (&mut item.lead, indent.as_str()),
                None => (&mut self.tail, ""),
            };
            if !next.starts_with('\n') {
                *next = format!("\n{indent}{}", next.trim_start());
            }
        }
        self.items = items;
        self
    }

    /// The array's text, with the line ending `eol`.
    pub(crate) fn to_text(&self, eol: &str) -> String {
        if self.items.is_empty() {
            let tail = if self.tail.trim().is_empty() {
                ""
            } else {
                self.tail.as_str()
            };
            return format!("[{tail}]").replace('\n', eol);
        }
        let mut out = "[".to_string();
        for (n, i) in self.items.iter().enumerate() {
            let comma = if n + 1 < self.items.len() || self.comma {
                ","
            } else {
                ""
            };
            out.extend([i.lead.as_str(), &i.raw, &i.post, comma, &i.note]);
        }
        (out + &self.tail + "]").replace('\n', eol)
    }
}
