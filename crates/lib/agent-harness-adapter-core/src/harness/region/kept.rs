//! A text kept beside the tool's region as the project's own: where it goes,
//! and whether the file already contains it.

use std::collections::BTreeMap;

use super::{
    Markers, closing,
    fence::{fence_step, fenced, open_at_end},
    opening, plain, tools,
};
use crate::{harness::meaning, jsonc::split_mark};

impl Markers {
    /// The file with `text` kept as plain text right after the region, or at
    /// the end of the file when it has no region, or `text` alone when the
    /// file is absent or empty. When a fence is open at that place, `text` goes
    /// before the fence instead, because the agent would read it as code there.
    /// `None` when the file already contains the text outside every block and
    /// fenced code, by its lines or by its meaning, or when the text is only
    /// whitespace.
    pub(in crate::harness) fn keep(
        &self,
        name: &str,
        existing: Option<&str>,
        text: &str,
    ) -> Option<String> {
        let (mark, existing) = existing.map(split_mark).unzip();
        let out = self.keep_after_mark(name, existing, text)?;
        Some(format!("{}{out}", mark.unwrap_or_default()))
    }

    /// Does what [`keep`](Markers::keep) does, for a file without a byte order
    /// mark.
    fn keep_after_mark(&self, name: &str, existing: Option<&str>, text: &str) -> Option<String> {
        let text = plain(text);
        let kept = kept_lines(&text);
        if kept.is_empty() {
            return None;
        }
        let Some(existing) = existing.filter(|e| !e.is_empty()) else {
            return Some(format!("{}\n", kept.join("\n")));
        };
        // `raw` has each line as found, with its ending, so that a file of
        // mixed line endings keeps them. `lines` has the same lines without
        // the `\r`.
        let raw: Vec<&str> = existing.split('\n').collect();
        let lines: Vec<&str> = raw
            .iter()
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();
        let region = self.locate(&lines);
        let blank = |i: usize| lines.get(i).is_none_or(|l| l.trim().is_empty());
        // The file already contains the text when the text's lines are in a
        // row outside every block and fenced code, so that a retry writes
        // nothing, whatever was kept, moved, or reflowed around the text
        // since.
        let blocks = self.blocks(&lines);
        let inside: Vec<bool> = (0..lines.len())
            .map(|k| {
                region.is_some_and(|(o, c)| o <= k && k <= c)
                    || blocks.iter().any(|b| b.open <= k && k <= b.close)
            })
            .collect();
        if held(name, &lines, &inside, &kept) {
            return None;
        }
        // The ending of line `i`: its own, or, for a last line without one,
        // the file's.
        let eol = |i: usize| {
            if raw[i].ends_with('\r') || (i + 1 == raw.len() && existing.contains("\r\n")) {
                "\r"
            } else {
                ""
            }
        };
        let (last, goes_at_end) = match region {
            Some((_, close)) => (close, false),
            None => match lines.iter().rposition(|l| !l.trim().is_empty()) {
                Some(last) => (last, true),
                None => return Some(format!("{}\n", kept.join("\n"))),
            },
        };
        if let Some(at) = before_open_fence(&lines, last + 1) {
            return Some(put_before(&raw, at, eol(at), &kept));
        }
        let at = last;
        let ending = eol(at);
        let mut out: Vec<String> = raw[..=at]
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        // Before more lines follow, a last line without an ending gets the
        // file's.
        if !out[at].ends_with(ending) {
            out[at].push_str(ending);
        }
        out.push(ending.to_string());
        out.extend(kept.iter().map(|l| format!("{l}{ending}")));
        let after = &raw[at + 1..];
        // At the end of the file, the blank lines that were there go.
        if goes_at_end {
            out.push(String::new());
            return Some(out.join("\n")).filter(|o| o != existing);
        }
        // One blank line goes before the line that follows the region.
        if !blank(at + 1) {
            out.push(ending.to_string());
        }
        if after.is_empty() {
            out.push(String::new());
        }
        out.extend(after.iter().map(std::string::ToString::to_string));
        let out = out.join("\n");
        (out != existing).then_some(out)
    }

    /// Whether the file `name` with the text `existing` contains `text`
    /// outside fenced code and the lines that a tool could remove
    /// ([`removable`]), by the comparison of [`keep`](Markers::keep).
    pub(in crate::harness) fn holds(name: &str, existing: &str, text: &str) -> bool {
        let (existing, text) = (plain(existing), plain(text));
        let lines: Vec<&str> = existing.split('\n').collect();
        let kept = kept_lines(&text);
        !kept.is_empty() && held(name, &lines, &removable(&lines), &kept)
    }

    /// Whether `lines` contain, outside the lines marked in `inside`, a
    /// sequence of runs that means the same as the `kept` lines, with both
    /// read as [`meaning::block`] reads a region's block. A run is a group of
    /// lines between blank lines outside fenced code. No line marked in
    /// `inside` is between two runs of a sequence. A sequence has at most as
    /// many runs as `kept` has lines that aren't blank, because a formatter
    /// that adds blank lines between Markdown blocks adds no lines of text.
    fn held_by_meaning(name: &str, lines: &[&str], inside: &[bool], kept: &[&str]) -> bool {
        let fenced = fenced(lines);
        // Each run's first line, its last line, and the number of the
        // stretch of lines not marked in `inside` that contains it.
        let mut runs: Vec<(usize, usize, usize)> = Vec::new();
        let mut stretch = 0;
        let mut open: Option<usize> = None;
        for k in 0..=lines.len() {
            let separator =
                k == lines.len() || inside[k] || (lines[k].trim().is_empty() && !fenced[k]);
            match (open, separator) {
                (Some(start), true) => {
                    runs.push((start, k - 1, stretch));
                    open = None;
                }
                (None, false) => open = Some(k),
                _ => {}
            }
            if k < lines.len() && inside[k] {
                stretch += 1;
            }
        }
        let want = meaning::block(name, &format!("{}\n", kept.join("\n")));
        let most = kept.iter().filter(|l| !l.trim().is_empty()).count().max(1);
        // A change of layout changes no letter, so the search compares a
        // sequence of runs only when it has as many letters as the text, and
        // stops when the sequence has more.
        let letters = |l: &[&str]| -> usize {
            l.iter()
                .map(|l| l.chars().filter(|c| c.is_alphabetic()).count())
                .sum()
        };
        let need = letters(kept);
        for i in 0..runs.len() {
            let mut have = 0;
            for j in i..runs.len().min(i + most) {
                if runs[j].2 != runs[i].2 {
                    break;
                }
                have += letters(&lines[runs[j].0..=runs[j].1]);
                if have > need {
                    break;
                }
                if have == need {
                    let found = format!("{}\n", lines[runs[i].0..=runs[j].1].join("\n"));
                    if meaning::same(&want, &meaning::block(name, &found)) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// The place for a text that would go before the line `at` of `lines`, when a
/// fence is open there: the index of the line that opens the fence, or of the
/// opening marker of the block that contains that line, because the block's
/// tool would overwrite a text inside the block. `None` when no fence is open
/// there.
fn before_open_fence(lines: &[&str], at: usize) -> Option<usize> {
    let blocks: Vec<(usize, usize)> = tools(lines)
        .into_iter()
        .flat_map(|name| Markers::new(name).regions(lines))
        .collect();
    let mut place = None;
    // A block's opening marker can itself be in the code of an earlier fence.
    while let Some((fence, _)) = open_at_end(&lines[..place.unwrap_or(at)]) {
        let around = blocks.iter().filter(|(o, c)| *o < fence && fence <= *c);
        place = Some(around.map(|(o, _)| *o).min().unwrap_or(fence));
    }
    place
}

/// The lines `raw` with the `kept` lines before the line `at`, each with the
/// ending `ending`, and with one blank line on each side.
fn put_before(raw: &[&str], at: usize, ending: &str, kept: &[&str]) -> String {
    let (before, after) = raw.split_at(at);
    let mut out: Vec<String> = before.iter().map(ToString::to_string).collect();
    if before.last().is_some_and(|l| !l.trim().is_empty()) {
        out.push(ending.to_string());
    }
    out.extend(kept.iter().map(|l| format!("{l}{ending}")));
    out.push(ending.to_string());
    out.extend(after.iter().map(ToString::to_string));
    out.join("\n")
}

/// The lines of the LF `text` to keep, without the blank lines before and
/// after it. Empty for a text of only whitespace.
fn kept_lines(text: &str) -> Vec<&str> {
    let text = text.trim_end();
    text.split('\n')
        .skip_while(|l| l.trim().is_empty())
        .collect()
}

/// Whether `lines` of the file `name` contain the `kept` lines outside
/// fenced code and the lines marked in `inside`: in a row, or as Markdown
/// blocks that mean the same.
fn held(name: &str, lines: &[&str], inside: &[bool], kept: &[&str]) -> bool {
    let fenced = fenced(lines);
    let outside = |k: usize| !inside[k] && (!fenced[k] || lines[k].is_empty());
    let in_a_row = |(i, row): (usize, &[&str])| {
        (i..i + row.len()).all(outside)
            && row
                .iter()
                .zip(kept)
                .all(|(a, b)| a.trim_end() == b.trim_end())
    };
    lines.windows(kept.len()).enumerate().any(in_a_row)
        || Markers::held_by_meaning(name, lines, inside, kept)
}

/// For each of `lines`, whether a tool could remove it: whether it is from
/// the first opening marker of a tool to its last closing marker, in fenced
/// code or not. A removal cuts the lines from an opening marker to a closing
/// marker of one tool, so no series of removals takes out a line that this
/// function doesn't mark, whatever stray markers the file has. When fenced
/// code contains a marked line, the function marks all of the code, because
/// the marked lines would otherwise cut the code in two, and the rest of the
/// code would look like text.
fn removable(lines: &[&str]) -> Vec<bool> {
    let mut inside = vec![false; lines.len()];
    let mut first: BTreeMap<&str, usize> = BTreeMap::new();
    for (k, line) in lines.iter().map(|l| l.trim_end()).enumerate() {
        if let Some((name, _)) = opening(line) {
            first.entry(name).or_insert(k);
        } else if let Some(o) = closing(line).and_then(|n| first.get(n)) {
            inside[*o..=k].fill(true);
        }
    }
    let (mut fence, mut start) = (None, 0);
    for (k, line) in lines.iter().enumerate() {
        let was = fence;
        fence = fence_step(fence, line).0;
        if was.is_none() {
            start = k;
        }
        let ends = fence.is_none() || k + 1 == lines.len();
        if (was.is_some() || fence.is_some()) && ends && inside[start..=k].contains(&true) {
            inside[start..=k].fill(true);
        }
    }
    inside
}
