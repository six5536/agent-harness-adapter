//! The `region` kind of part: the tool owns one block of the user's file,
//! between the tool's markers.
//!
//! The order of the blocks is in the markers, because the file is all that the
//! tools share: each tool has its own record and knows no other tool. Every tool
//! puts all the blocks of a file in order, and not only its own, because the
//! order would otherwise depend on which tool installed last. A block in the
//! wrong place is still current, and moves with its lines as found, because a
//! rewrite would discard the user's layout.
//!
//! A byte order mark at the start of a file is no part of the file's first line,
//! which can be a marker. Each function skips the mark, and a write keeps it.

use std::collections::BTreeSet;

use crate::{
    eol::normalise,
    integration::BlockOrder,
    jsonc::{split_mark, without_mark},
};

mod fence;
mod kept;

use fence::{Fence, fence_step, is_left_open, open_at_end, unfenced};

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

/// `text` with LF line endings, and without the byte order mark at its start.
fn plain(text: &str) -> String {
    normalise(without_mark(text))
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
    /// other tools.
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

    /// Whether `line` is the tool's opening marker, in either form.
    fn opens(&self, line: &str) -> bool {
        opening(line.trim_end()).is_some_and(|(name, _)| name == self.tool)
    }

    /// Whether `line` is the tool's closing marker.
    fn closes(&self, line: &str) -> bool {
        line.trim_end() == self.close
    }

    /// The indexes of the tool's marker lines in `lines` of LF text, fenced code
    /// or not: the nearest opening marker, in either form, before the first
    /// closing marker that has one before it, and that closing marker. An
    /// opening marker whose closing marker was deleted is therefore the user's
    /// text. The pair never includes the lines between that marker and a later
    /// pair, so `--force` can't delete them.
    fn pair(&self, lines: &[&str]) -> Option<(usize, usize)> {
        lines
            .iter()
            .enumerate()
            .filter(|(_, l)| self.closes(l))
            .find_map(|(c, _)| Some((lines[..c].iter().rposition(|l| self.opens(l))?, c)))
    }

    /// The tool's region in `lines` of LF text: the first of its
    /// [`regions`](Markers::regions).
    fn locate(&self, lines: &[&str]) -> Option<(usize, usize)> {
        self.regions(lines).first().copied()
    }

    /// The indexes of the marker lines of each block of the tool in `lines` of
    /// LF text, in file order. A pair of markers in fenced code is an example,
    /// and so the user's text.
    ///
    /// The markers after a fence that never closes are a block all the same,
    /// because a file can have such a fence before the block that an earlier
    /// install wrote, and an install that didn't find that block would add
    /// another one at each run.
    fn regions(&self, lines: &[&str]) -> Vec<(usize, usize)> {
        let around = around_pairs(lines);
        let mut pairs = self.pairs(lines);
        pairs.retain(|(open, close)| !is_example(&around, *open, *close));
        pairs
    }

    /// The indexes of each opening marker of the tool and its closing marker
    /// ([`end`](Markers::end)) in `lines`, whether they are a block or an
    /// example in one fence. No pair is inside another one.
    fn pairs(&self, lines: &[&str]) -> Vec<(usize, usize)> {
        let (mut pairs, mut fence, mut k) = (Vec::new(), None, 0);
        while k < lines.len() {
            let end = self.opens(lines[k]).then(|| self.end(lines, k, fence));
            if let Some(close) = end.flatten() {
                pairs.push((k, close));
                k = close;
            } else {
                fence = fence_step(fence, lines[k]).0;
            }
            k += 1;
        }
        pairs
    }

    /// The index of the closing marker of the opening marker at `open`. `around`
    /// is the fence open at that marker.
    ///
    /// It is the first closing marker outside fenced code. A block can leave a
    /// fence open, such as a copy of a source that does, and its closing marker
    /// then seems to be in fenced code. Such a marker counts when the file shows
    /// that the fence around it never closes: another example starts in that
    /// fence, or a fence is open at the end of the file. `None` when the lines up
    /// to a closing marker could be the user's.
    fn end(&self, lines: &[&str], open: usize, around: Option<Fence>) -> Option<usize> {
        // Whether `around` closes in the lines of the pair, and again after
        // them, so that each marker is an example in a fence of its own.
        let is_split =
            |close, ended| ended && around.is_some_and(|f| f.closes_in(&lines[close + 1..]));
        let (mut fence, mut ended, mut in_code) = (around, false, None);
        // Whether the open fence shows an opening marker with no closing marker
        // yet, and whether an earlier fence does.
        let (mut shown, mut lone) = (false, false);
        for (k, line) in lines.iter().enumerate().skip(open + 1) {
            let restarts = fence.is_some_and(|f| f.is_restarted_by(line));
            if restarts && (in_code.is_some() || shown || lone) {
                return in_code;
            }
            if fence.is_some_and(|f| f.ends_at(line)) {
                (ended, lone, shown) = (true, lone || shown, false);
            }
            let (next, inside) = fence_step(fence, line);
            fence = next;
            let (opens, closes) = (self.opens(line), self.closes(line));
            if (opens || closes) && !inside {
                // When a later fence never closes, it is the fence around the
                // marker found in code that doesn't, and this marker is in an
                // example.
                if in_code.is_some() && is_left_open(&lines[k + 1..]) {
                    return in_code;
                }
                return (closes && !is_split(k, ended)).then_some(k);
            }
            if closes && !shown && !lone && in_code.is_none() && !is_split(k, ended) {
                in_code = Some(k);
            }
            shown = opens || (shown && !closes);
        }
        in_code.filter(|_| fence.is_some())
    }

    /// The blocks in `lines`, in file order: the tool's region, which comes
    /// last when the tool's order is [`BlockOrder::Last`], and each other
    /// tool's block that meets no block kept before it. The rule of
    /// [`pair`](Markers::pair) finds another tool's block in the lines outside
    /// fenced code. It leaves out a pair that [`regions`](Markers::regions)
    /// would read as an example, because a region put beside that pair would be
    /// one too. A block inside another block is part of that block's text.
    fn blocks(&self, lines: &[&str]) -> Vec<Block> {
        let own = self.locate(lines).map(|(open, close)| Block {
            open,
            close,
            last: self.order == BlockOrder::Last,
        });
        let plain = unfenced(lines);
        let around = around_pairs(lines);
        let mut names: Vec<&str> = Vec::new();
        for (name, _) in plain.iter().filter_map(|l| opening(l.trim_end())) {
            if name != self.tool && !names.contains(&name) {
                names.push(name);
            }
        }
        let mut others: Vec<Block> = names
            .into_iter()
            .filter_map(|name| {
                let (open, close) = Markers::new(name).pair(&plain)?;
                if is_example(&around, open, close) {
                    return None;
                }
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
    /// returns it: with LF line endings, with a final newline when it isn't
    /// empty, and without a byte order mark, which only the start of a file can
    /// have.
    pub(crate) fn body(block: &str) -> String {
        let mut body = plain(block);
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
    pub fn find(&self, text: &str) -> Option<String> {
        let text = plain(text);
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
    /// the file is absent; then with the blocks in their order.
    /// The file keeps its line endings, and nothing outside the region
    /// changes except the place of the blocks. `None` when nothing changes.
    pub fn render(&self, existing: Option<&str>, block: &str) -> Option<String> {
        let new_block = self.framed(block);
        let Some(existing) = existing else {
            return Some(new_block);
        };
        let (mark, existing) = split_mark(existing);
        let crlf = existing.contains("\r\n");
        let text = normalise(existing);
        let lines: Vec<&str> = text.split('\n').collect();
        let out = self.put(&lines, self.locate(&lines), &new_block);
        let out = if crlf { out.replace('\n', "\r\n") } else { out };
        (out != existing).then(|| format!("{mark}{out}"))
    }

    /// `existing` with the blocks in their order, and with the region opened
    /// by the marker that this tool writes, its other lines as found. `None`
    /// when the file is already so, when it has no region, or when it mixes
    /// line endings. The file keeps its line endings. The block between the
    /// markers stays as found, so that its state and its fingerprint don't
    /// change.
    pub(crate) fn place(&self, existing: &str) -> Option<String> {
        let (mark, existing) = split_mark(existing);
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
        (out != existing).then(|| format!("{mark}{out}"))
    }

    /// Whether the blocks of `text` are out of their order.
    pub(crate) fn out_of_order(&self, text: &str) -> bool {
        let text = plain(text);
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

    /// Whether `text`, with its line endings made LF, contains a line that
    /// isn't blank outside every tool's block: the project's own text, not
    /// only blocks written by tools.
    pub(crate) fn own_text(text: &str) -> bool {
        let text = plain(text);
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
    pub(crate) fn check_text(text: &str, kind: TextKind) -> crate::Result<()> {
        if let Some(line) = Self::marker_line(text) {
            return Err(match kind {
                TextKind::Kept => crate::Error::MarkedText { line },
                TextKind::Instructions => crate::Error::MarkedInstructions { line },
            });
        }
        let text = plain(text);
        let lines: Vec<&str> = text.split('\n').collect();
        match open_at_end(&lines).map(|(k, _)| lines[k]) {
            Some(line) => Err(crate::Error::OpenFence {
                text: kind.as_str().to_string(),
                line: line.trim_end().to_string(),
            }),
            None => Ok(()),
        }
    }

    /// `text` without the whole block of every tool found outside fenced
    /// code, so that a copy of the text written inside a tool's block
    /// contains no other tool's block. [`cut`] removes each
    /// block, with at most one blank line beside it. The result has no byte
    /// order mark, because the copy isn't the start of a file.
    pub(crate) fn without_blocks(text: &str) -> String {
        let out = cut_blocks(plain(text), false);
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
    pub(crate) fn only_blocks(&self, text: &str) -> bool {
        let text = plain(text);
        let is_blank = |text: String, fenced| cut_blocks(text, fenced).trim().is_empty();
        let rest = self.remove(&text);
        rest.is_some_and(|t| is_blank(t, false))
            || is_blank(text.clone(), false)
            || is_blank(text, true)
    }

    /// `text` without the blocks of tools, and those blocks, each line with its
    /// ending. The markers of an example in fenced code stay with the text.
    /// Neither has the byte order mark at the start of `text`, because a caller
    /// can put either of them after other text.
    pub fn split(text: &str) -> (String, String) {
        let raw: Vec<&str> = without_mark(text).split_inclusive('\n').collect();
        let lines: Vec<&str> = raw.iter().map(|l| l.trim_end()).collect();
        let mut is_block = vec![false; lines.len()];
        for name in tools(&lines) {
            for (open, close) in Markers::new(name).regions(&lines) {
                is_block[open..=close].fill(true);
            }
        }
        let pick = |wanted: bool| {
            let lines = raw.iter().zip(&is_block);
            lines
                .filter(|(_, b)| **b == wanted)
                .map(|(l, _)| *l)
                .collect()
        };
        (pick(false), pick(true))
    }

    /// The name of each tool that has a whole block in `text`, outside fenced
    /// code.
    pub(crate) fn tools_with_blocks(text: &str) -> Vec<String> {
        let text = plain(text);
        let lines: Vec<&str> = text.split('\n').collect();
        let plain = unfenced(&lines);
        plain
            .iter()
            .filter_map(|l| opening(l.trim_end()))
            .map(|(name, _)| name)
            .filter(|name| Markers::new(name).pair(&plain).is_some())
            .map(str::to_string)
            .collect()
    }

    /// The first line of `text` that is a marker of any tool's block, opening
    /// or closing, inside fenced code or not. The library refuses a text
    /// handed over by a tool that contains such a line.
    pub(crate) fn marker_line(text: &str) -> Option<String> {
        plain(text)
            .split('\n')
            .map(str::trim_end)
            .find(|l| opening(l).is_some() || closing(l).is_some())
            .map(str::to_string)
    }

    /// `existing` without the region, as [`cut`] removes it, with its line
    /// endings kept. `None` when the file has no region.
    pub(crate) fn remove(&self, existing: &str) -> Option<String> {
        let (mark, existing) = split_mark(existing);
        let crlf = existing.contains("\r\n");
        let text = normalise(existing);
        let lines: Vec<&str> = text.split('\n').collect();
        let out = cut(&lines, self.locate(&lines)?);
        let out = if crlf { out.replace('\n', "\r\n") } else { out };
        Some(format!("{mark}{out}"))
    }
}

/// The name of each tool with an opening marker in `lines`, in fenced code or
/// not.
fn tools<'a>(lines: &[&'a str]) -> BTreeSet<&'a str> {
    let names = lines.iter().filter_map(|l| opening(l.trim_end()));
    names.map(|(name, _)| name).collect()
}

/// `lines` with each line of every tool's [`pairs`](Markers::pairs) made empty.
/// What is between two markers never decides which fence is open around them,
/// because a fence in a block would seem to close the fence before it, and an
/// install that changes the block's text would then change the answer.
fn around_pairs<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    let mut around = lines.to_vec();
    for name in tools(lines) {
        for (open, close) in Markers::new(name).pairs(lines) {
            around[open..=close].fill("");
        }
    }
    around
}

/// Whether the pair of markers at `open` and `close` is in fenced code, whose
/// fences are in `around`, the lines of [`around_pairs`].
fn is_example(around: &[&str], open: usize, close: usize) -> bool {
    open_at_end(&around[..open]).is_some_and(|(_, f)| f.closes_in(&around[close + 1..]))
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
            .find_map(|(name, _)| Markers::new(name).pair(&seen));
        match found {
            Some(at) => text = cut(&lines, at),
            None => return text,
        }
    }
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
