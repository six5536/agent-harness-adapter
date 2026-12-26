//! The `region` kind of part: the tool owns one block of the user's file,
//! between the tool's markers.

use std::collections::BTreeMap;

use crate::{eol::normalise, harness::meaning, integration::BlockOrder};

/// A tool's harness markers: `<!-- <tool>:harness -->` and
/// `<!-- /<tool>:harness -->`, each on a separate line. A tool whose block
/// comes last ([`BlockOrder::Last`]) writes the opening marker
/// `<!-- <tool>:harness last -->` instead. Either form of the opening marker
/// opens the tool's region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Markers {
    tool: String,
    order: BlockOrder,
    /// The opening marker that this tool writes, as [`Markers::order`] sets
    /// it.
    open: String,
    close: String,
}

/// One tool's block in a list of lines: the indexes of its opening and
/// closing lines, and whether it comes last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Block {
    open: usize,
    close: usize,
    last: bool,
}

/// The name of a tool, and whether the tool asks to come last, when `line`,
/// with its end trimmed, is the opening marker of any tool.
fn opening(line: &str) -> Option<(&str, bool)> {
    let inner = line.strip_prefix("<!-- ")?.strip_suffix(" -->")?;
    let (name, last) = match inner.strip_suffix(":harness last") {
        Some(name) => (name, true),
        None => (inner.strip_suffix(":harness")?, false),
    };
    (!name.is_empty() && !name.starts_with('/')).then_some((name, last))
}

/// The name of a tool when `line`, with its end trimmed, is the closing
/// marker of any tool.
fn closing(line: &str) -> Option<&str> {
    let name = line.strip_prefix("<!-- /")?.strip_suffix(":harness -->")?;
    (!name.is_empty()).then_some(name)
}

/// A code fence's character and length, when `line` opens or closes one:
/// up to three spaces, then three or more backticks or tildes.
fn fence(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return None;
    }
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    // The info string of a backtick fence contains no backtick, so a line
    // whose info string contains one is inline code.
    let info = &t[n..];
    (n >= 3 && !(c == '`' && info.contains('`'))).then_some((c, n))
}

/// Given `open`, the fence open before `line`: the fence open after `line`,
/// and whether `line` is fenced code or one of its fences, by the rules of
/// [`unfenced`].
fn fence_step(open: Option<(char, usize)>, line: &str) -> (Option<(char, usize)>, bool) {
    match (open, fence(line)) {
        (None, Some(f)) => (Some(f), true),
        (Some((c, n)), Some((d, m))) if c == d && m >= n && line.trim().chars().all(|x| x == c) => {
            (None, true)
        }
        (None, None) => (None, false),
        (o, _) => (o, true),
    }
}

/// For each of `lines`, whether it is fenced code or one of its fences, by
/// the rules of [`unfenced`].
fn fenced(lines: &[&str]) -> Vec<bool> {
    let mut open = None;
    lines
        .iter()
        .map(|l| {
            let (next, inside) = fence_step(open, l);
            open = next;
            inside
        })
        .collect()
}

/// `lines` with each line of fenced code and each fence made empty, so that
/// a marker shown in an example starts no block. A fence closes at a line
/// of the same character that is at least as long and has nothing after
/// it. A fence that never closes runs to the end, as in `CommonMark`.
fn unfenced<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines
        .iter()
        .zip(fenced(lines))
        .map(|(l, f)| if f { "" } else { *l })
        .collect()
}

/// A text handed over by a tool for the library to write: its instructions,
/// which go inside its block, or a text to keep, which goes outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextKind {
    /// The tool's instructions.
    Instructions,
    /// A text to keep ([`keep_instructions`](crate::harness::keep_instructions)).
    Kept,
}

impl TextKind {
    /// The text's name in a refusal.
    fn as_str(self) -> &'static str {
        match self {
            TextKind::Instructions => "the instructions",
            TextKind::Kept => "the text to keep",
        }
    }
}

impl Markers {
    /// The markers of the tool named `tool`, whose block stays where it was
    /// first written ([`BlockOrder::Installed`]).
    pub fn new(tool: &str) -> Self {
        Markers {
            tool: tool.to_string(),
            order: BlockOrder::Installed,
            open: format!("<!-- {tool}:harness -->"),
            close: format!("<!-- /{tool}:harness -->"),
        }
    }

    /// The markers of a tool whose block `order` places among the blocks of
    /// other tools (`KIT-26`).
    // sokf-implements: KIT-26_AC-1
    #[must_use]
    pub fn order(mut self, order: BlockOrder) -> Self {
        let tool = &self.tool;
        self.open = match order {
            BlockOrder::Last => format!("<!-- {tool}:harness last -->"),
            BlockOrder::Installed => format!("<!-- {tool}:harness -->"),
        };
        self.order = order;
        self
    }

    /// The opening marker that this tool writes.
    pub fn open(&self) -> &str {
        &self.open
    }

    /// The closing marker.
    pub fn close(&self) -> &str {
        &self.close
    }

    /// The indexes of the tool's marker lines in `lines` of LF text: the
    /// nearest opening marker, in either form, before the first closing
    /// marker that has one before it, and that closing marker. An opening
    /// marker whose closing marker was deleted is therefore the user's text.
    /// The region never includes the lines between that marker and a later
    /// region, so `--force` can't delete them.
    // sokf-implements: KIT-9_AC-1
    // sokf-implements: KIT-26_AC-1
    fn locate(&self, lines: &[&str]) -> Option<(usize, usize)> {
        let opens = |l: &str| opening(l).is_some_and(|(name, _)| name == self.tool);
        lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.trim_end() == self.close)
            .find_map(|(c, _)| {
                let o = lines[..c].iter().rposition(|l| opens(l.trim_end()))?;
                Some((o, c))
            })
    }

    /// The blocks in `lines`, in file order: the tool's region, which comes
    /// last when the tool's order is [`BlockOrder::Last`], and each other
    /// tool's block that meets
    /// no block kept before it. The rule of [`locate`](Markers::locate) finds
    /// another tool's block in the lines outside fenced code. A block inside
    /// another block is part of that block's text.
    fn blocks(&self, lines: &[&str]) -> Vec<Block> {
        let own = self.locate(lines).map(|(open, close)| Block {
            open,
            close,
            last: self.order == BlockOrder::Last,
        });
        let plain = unfenced(lines);
        let mut names: Vec<&str> = Vec::new();
        for (name, _) in plain.iter().filter_map(|l| opening(l.trim_end())) {
            if name != self.tool && !names.contains(&name) {
                names.push(name);
            }
        }
        let mut others: Vec<Block> = names
            .into_iter()
            .filter_map(|name| {
                let (open, close) = Markers::new(name).locate(&plain)?;
                let last = opening(plain[open].trim_end()).is_some_and(|(_, last)| last);
                Some(Block { open, close, last })
            })
            .collect();
        others.sort_by_key(|b| b.open);
        // When the region meets another tool's block, with one inside the
        // other or crossing it, the blocks keep their order, because a move
        // of either block would change the content of the other.
        let meets = |b: &Block, k: &Block| !(b.close < k.open || b.open > k.close);
        if own.is_some_and(|own| others.iter().any(|b| meets(b, &own))) {
            return Vec::new();
        }
        let mut all: Vec<Block> = own.into_iter().collect();
        for b in others {
            if !all.iter().any(|k| meets(&b, k)) {
                all.push(b);
            }
        }
        all.sort_by_key(|b| b.open);
        all
    }

    /// Whether a block that doesn't come last follows a block that does.
    fn unordered(&self, lines: &[&str]) -> bool {
        let blocks = self.blocks(lines);
        blocks.iter().skip_while(|b| !b.last).any(|b| !b.last)
    }

    /// `lines` with their blocks in order: each block that doesn't come last
    /// before each block that does, and the blocks of each kind in their
    /// order as found. Each block moves with its lines as found, and the
    /// lines between the blocks stay where they are.
    // sokf-implements: KIT-26_AC-2
    fn arrange<'a>(&self, lines: &[&'a str]) -> Vec<&'a str> {
        let blocks = self.blocks(lines);
        let mut order: Vec<Block> = blocks.clone();
        order.sort_by_key(|b| b.last);
        if order == blocks {
            return lines.to_vec();
        }
        let mut out: Vec<&str> = lines[..blocks[0].open].to_vec();
        for (k, slot) in blocks.iter().enumerate() {
            let b = order[k];
            out.extend(&lines[b.open..=b.close]);
            let end = blocks.get(k + 1).map_or(lines.len(), |next| next.open);
            out.extend(&lines[slot.close + 1..end]);
        }
        out
    }

    /// `block` between the markers, with LF line endings, and with a blank
    /// line after the opening marker when the block isn't empty, so that the
    /// file reads as Markdown.
    fn framed(&self, block: &str) -> String {
        let body = Markers::body(block);
        let gap = if body.is_empty() { "" } else { "\n" };
        format!("{}\n{gap}{body}{}\n", self.open, self.close)
    }

    /// `block` as the region contains it and as [`find`](Markers::find)
    /// returns it: with LF line endings, and with a final newline when it
    /// isn't empty.
    pub(crate) fn body(block: &str) -> String {
        let mut body = normalise(block);
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        body
    }

    /// The block between the markers in `text`, with LF line endings and its
    /// final newline, or `None` when the markers are absent. The one blank
    /// line after the opening marker belongs to the markers, not to the
    /// block, so that `find` returns a block exactly as
    /// [`render`](Markers::render) wrote it.
    // sokf-implements: KIT-9_AC-4
    pub fn find(&self, text: &str) -> Option<String> {
        let text = normalise(text);
        let lines: Vec<&str> = text.split('\n').collect();
        let (open, close) = self.locate(&lines)?;
        let mut inner = &lines[open + 1..close];
        if inner.first().is_some_and(|l| l.trim().is_empty()) {
            inner = &inner[1..];
        }
        if inner.is_empty() {
            return Some(String::new());
        }
        Some(format!("{}\n", inner.join("\n")))
    }

    /// The file to write: `existing` with `block` rewritten between the
    /// markers, or added when the markers are absent, or `block` alone when
    /// the file is absent; then with the blocks in their order (`KIT-26`).
    /// The file keeps its line endings, and nothing outside the region
    /// changes except the place of the blocks. `None` when nothing changes.
    // sokf-implements: KIT-9_AC-2
    // sokf-implements: KIT-9_AC-3
    pub fn render(&self, existing: Option<&str>, block: &str) -> Option<String> {
        let new_block = self.framed(block);
        let Some(existing) = existing else {
            return Some(new_block);
        };
        let crlf = existing.contains("\r\n");
        let text = normalise(existing);
        let lines: Vec<&str> = text.split('\n').collect();
        let out = self.put(&lines, self.locate(&lines), &new_block);
        let out = if crlf { out.replace('\n', "\r\n") } else { out };
        (out != existing).then_some(out)
    }

    /// `existing` with the blocks in their order, and with the region opened
    /// by the marker that this tool writes, its other lines as found. `None`
    /// when the file is already so, when it has no region, or when it mixes
    /// line endings. The file keeps its line endings. The block between the
    /// markers stays as found, so that its state and its fingerprint don't
    /// change.
    // sokf-implements: KIT-26_AC-4
    // sokf-implements: KIT-26_AC-5
    pub(crate) fn place(&self, existing: &str) -> Option<String> {
        let crlf = existing.contains("\r\n");
        // A move would rewrite mixed line endings as one kind, so the region
        // stays where it is.
        if crlf && existing.replace("\r\n", "").contains('\n') {
            return None;
        }
        let text = normalise(existing);
        let lines: Vec<&str> = text.split('\n').collect();
        let (open, close) = self.locate(&lines)?;
        if lines[open].trim_end() == self.open && !self.unordered(&lines) {
            return None;
        }
        let mut region = vec![self.open.as_str()];
        region.extend(&lines[open + 1..=close]);
        let region = format!("{}\n", region.join("\n"));
        let out = self.put(&lines, Some((open, close)), &region);
        let out = if crlf { out.replace('\n', "\r\n") } else { out };
        (out != existing).then_some(out)
    }

    /// Whether the blocks of `text` are out of their order (`KIT-26`).
    pub(crate) fn out_of_order(&self, text: &str) -> bool {
        let text = normalise(text);
        self.unordered(&text.split('\n').collect::<Vec<_>>())
    }

    /// LF `lines` with `region`, framed and LF, replacing the tool's region
    /// at `own`, or added by [`insert`](Markers::insert) when `own` is
    /// `None`; then with the blocks in their order.
    fn put(&self, lines: &[&str], own: Option<(usize, usize)>, region: &str) -> String {
        let text = match own {
            Some((open, close)) => {
                let head = lines[..open].join("\n");
                let tail = lines[close + 1..].join("\n");
                let head = if open == 0 { head } else { format!("{head}\n") };
                format!("{head}{region}{tail}")
            }
            None => self.insert(&lines.join("\n"), region),
        };
        let lines: Vec<&str> = text.split('\n').collect();
        self.arrange(&lines).join("\n")
    }

    /// LF `text`, which contains no region of the tool, with `region` added:
    /// alone in an empty file; for a tool that doesn't come last, before the
    /// first block that comes last, followed by one blank line; otherwise at
    /// the end, after one blank line.
    // sokf-implements: KIT-26_AC-3
    fn insert(&self, text: &str, region: &str) -> String {
        if text.is_empty() {
            return region.to_string();
        }
        if self.order != BlockOrder::Last {
            let lines: Vec<&str> = text.split('\n').collect();
            if let Some(at) = self.blocks(&lines).iter().find(|b| b.last).map(|b| b.open) {
                let mut out: Vec<&str> = lines[..at].to_vec();
                out.extend(region.trim_end_matches('\n').split('\n'));
                out.push("");
                out.extend(&lines[at..]);
                return out.join("\n");
            }
        }
        let mut head = text.to_string();
        if !head.ends_with('\n') {
            head.push('\n');
        }
        format!("{head}\n{region}")
    }

    /// The file with `text` kept as plain text right after the region, or at
    /// the end of the file when it has no region, or `text` alone when the
    /// file is absent or empty. `None` when the file already contains the
    /// text outside every block and fenced code, by its lines or by its
    /// meaning, or when the text is only whitespace.
    // sokf-implements: KIT-27_AC-3
    // sokf-implements: KIT-27_AC-4
    pub(crate) fn keep(&self, name: &str, existing: Option<&str>, text: &str) -> Option<String> {
        let text = normalise(text);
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
        let (at, ending) = match region {
            Some((_, close)) => (close, eol(close)),
            None => match lines.iter().rposition(|l| !l.trim().is_empty()) {
                Some(last) => (last, eol(last)),
                None => return Some(format!("{}\n", kept.join("\n"))),
            },
        };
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
        match region {
            // One blank line goes before the line that follows the region.
            Some(_) if !blank(at + 1) => out.push(ending.to_string()),
            Some(_) => {}
            // At the end of the file, the blank lines that were there go.
            None => {
                out.push(String::new());
                return Some(out.join("\n")).filter(|o| o != existing);
            }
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
    // sokf-implements: KIT-28_AC-18
    pub(crate) fn holds(name: &str, existing: &str, text: &str) -> bool {
        let (existing, text) = (normalise(existing), normalise(text));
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
    // sokf-implements: KIT-27_AC-4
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

    /// Whether `text`, with its line endings made LF, contains a line that
    /// isn't blank outside every tool's block: the project's own text, not
    /// only blocks written by tools (`HAR-16`).
    pub(crate) fn own_text(text: &str) -> bool {
        let text = normalise(text);
        let lines: Vec<&str> = text.split('\n').collect();
        // No tool has this name, so every block belongs to another tool.
        let blocks = Markers::new("/").blocks(&lines);
        lines.iter().enumerate().any(|(k, l)| {
            !l.trim().is_empty() && !blocks.iter().any(|b| b.open <= k && k <= b.close)
        })
    }

    /// Refuses `text`, handed over by a tool, when a line of it is a marker
    /// of any tool's block, or when it leaves a code fence open, so that the
    /// text can't end the tool's block early, start another block, or hide
    /// the blocks after it. `kind` says which text it is, and so chooses the
    /// error.
    // sokf-implements: KIT-27_AC-7
    // sokf-implements: KIT-17_AC-12
    pub(crate) fn check_text(text: &str, kind: TextKind) -> crate::Result<()> {
        if let Some(line) = Self::marker_line(text) {
            return Err(match kind {
                TextKind::Kept => crate::Error::MarkedText { line },
                TextKind::Instructions => crate::Error::MarkedInstructions { line },
            });
        }
        let text = normalise(text);
        let (mut open, mut opener) = (None, None);
        for l in text.split('\n') {
            let was = open;
            open = fence_step(open, l).0;
            if was.is_none() && open.is_some() {
                opener = Some(l);
            }
        }
        match open.and(opener) {
            Some(line) => Err(crate::Error::OpenFence {
                text: kind.as_str().to_string(),
                line: line.trim_end().to_string(),
            }),
            None => Ok(()),
        }
    }

    /// `text` without the whole block of every tool found outside fenced
    /// code, so that a copy of the text written inside a tool's block
    /// contains no other tool's block (`KIT-17_AC-7`). [`cut`] removes each
    /// block, with at most one blank line beside it.
    // sokf-implements: KIT-17_AC-7
    pub(crate) fn without_blocks(text: &str) -> String {
        let out = cut_blocks(normalise(text), false);
        if text.contains("\r\n") {
            out.replace('\n', "\r\n")
        } else {
            out
        }
    }

    /// Whether `text` contains nothing but whitespace and blocks of tools. A
    /// block can leave a code fence open, so that the markers after it count as
    /// fenced code, or show a marker in fenced code as an example. The function
    /// can't tell the two apart, so it reads the text in three ways, and
    /// returns `true` when any of them leaves no other text:
    ///
    /// - Without the markers in fenced code.
    /// - With the markers in fenced code.
    /// - Without the markers in fenced code, after the removal of this tool's
    ///   region, for a region that leaves a fence open beside another tool's
    ///   block that shows a marker.
    // sokf-implements: KIT-30_AC-23
    pub(crate) fn only_blocks(&self, text: &str) -> bool {
        let text = normalise(text);
        let is_blank = |text: String, fenced| cut_blocks(text, fenced).trim().is_empty();
        let rest = self.remove(&text);
        rest.is_some_and(|t| is_blank(t, false))
            || is_blank(text.clone(), false)
            || is_blank(text, true)
    }

    /// The name of each tool that has a whole block in `text`, outside fenced
    /// code.
    pub(crate) fn tools_with_blocks(text: &str) -> Vec<String> {
        let text = normalise(text);
        let lines: Vec<&str> = text.split('\n').collect();
        let plain = unfenced(&lines);
        plain
            .iter()
            .filter_map(|l| opening(l.trim_end()))
            .map(|(name, _)| name)
            .filter(|name| Markers::new(name).locate(&plain).is_some())
            .map(str::to_string)
            .collect()
    }

    /// The first line of `text` that is a marker of any tool's block, opening
    /// or closing, inside fenced code or not. A text handed over by a tool
    /// contains no such line (`KIT-17_AC-12`, `KIT-27_AC-7`).
    pub(crate) fn marker_line(text: &str) -> Option<String> {
        normalise(text)
            .split('\n')
            .map(str::trim_end)
            .find(|l| opening(l).is_some() || closing(l).is_some())
            .map(str::to_string)
    }

    /// `existing` without the region, as [`cut`] removes it, with its line
    /// endings kept. `None` when the file has no region.
    // sokf-implements: KIT-22_AC-1
    pub(crate) fn remove(&self, existing: &str) -> Option<String> {
        let crlf = existing.contains("\r\n");
        let text = normalise(existing);
        let lines: Vec<&str> = text.split('\n').collect();
        let out = cut(&lines, self.locate(&lines)?);
        Some(if crlf { out.replace('\n', "\r\n") } else { out })
    }
}

/// The LF `text` without the whole block of every tool, as [`cut`] removes
/// each. When `fenced` is true, the function also finds the markers in fenced
/// code. When it is false, a marker in a fenced example starts no block and
/// stays. Each removal cuts every line of the block, fenced code inside it
/// included.
fn cut_blocks(mut text: String, fenced: bool) -> String {
    // Each removal moves the lines after it, so the loop finds the blocks
    // again after each removal.
    loop {
        let lines: Vec<&str> = text.split('\n').collect();
        let seen = if fenced {
            lines.clone()
        } else {
            unfenced(&lines)
        };
        let found = seen
            .iter()
            .filter_map(|l| opening(l.trim_end()))
            .find_map(|(name, _)| Markers::new(name).locate(&seen));
        match found {
            Some(at) => text = cut(&lines, at),
            None => return text,
        }
    }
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
// sokf-implements: KIT-27_AC-4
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

/// LF `lines` without the region at `open`..=`close`: its marker lines, the
/// lines between them, and one blank line. That blank line is the one before
/// the opening marker, which [`Markers::render`] puts there when it appends
/// the region. When no blank line is before the region, it is the blank
/// line after the region, if the region is at the top of the file or
/// another tool's block follows that blank line, as it does for a region
/// put before a last block.
fn cut(lines: &[&str], (open, close): (usize, usize)) -> String {
    let blank = |i: usize| lines.get(i).is_some_and(|l| l.trim().is_empty());
    let block_after = unfenced(lines)
        .get(close + 2)
        .is_some_and(|l| opening(l.trim_end()).is_some());
    let (from, to) = if open > 0 && blank(open - 1) {
        (open - 1, close + 1)
    } else if blank(close + 1) && (open == 0 || block_after) {
        (open, close + 2)
    } else {
        (open, close + 1)
    };
    lines[..from]
        .iter()
        .chain(lines.get(to..).unwrap_or_default())
        .copied()
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests;
