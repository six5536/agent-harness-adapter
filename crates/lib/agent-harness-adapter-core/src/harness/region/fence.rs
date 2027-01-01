//! The code fences of Markdown, as the region reads them: which lines are
//! fenced code, and where a fence opens.

/// A code fence that is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fence {
    /// The fence's character, a backtick or a tilde.
    mark: char,
    /// The number of its characters.
    len: usize,
    /// The column of the list item's text, when the fence opens right after the
    /// item's marker, and otherwise 0. The item, and the fence with it, ends at
    /// a line with less indentation.
    item: usize,
}

impl Fence {
    /// The fence that `line` opens: up to three spaces, any markers of list
    /// items, then three or more backticks or tildes.
    fn opened_by(line: &str) -> Option<Self> {
        let (mut rest, mut item) = (line, 0);
        loop {
            let text = rest.trim_start_matches(' ');
            let spaces = rest.len() - text.len();
            if spaces > 3 {
                return None;
            }
            let Some(marker) = list_marker(text) else {
                let (mark, len) = run(text)?;
                return Some(Fence { mark, len, item });
            };
            // The one space after the marker belongs to it.
            item = line.len() - text.len() + marker + 1;
            rest = text[marker..].strip_prefix(' ')?;
        }
    }

    /// Whether `line` has a fence like this one, and at least as long: `None`
    /// when it has none, and otherwise whether nothing is after the fence, so
    /// that the line closes this one.
    fn met_by(self, line: &str) -> Option<bool> {
        let text = line.trim_start_matches(' ');
        if line.len() - text.len() > self.item + 3 {
            return None;
        }
        let (mark, len) = run(text)?;
        (mark == self.mark && len >= self.len).then(|| text.trim_end().len() == len)
    }

    /// Whether `line` is after the end of the list item that contains the
    /// fence.
    fn is_left_by(self, line: &str) -> bool {
        !line.trim().is_empty() && line.len() - line.trim_start_matches(' ').len() < self.item
    }

    /// Whether this fence, open before `line`, isn't open after it.
    pub(super) fn ends_at(self, line: &str) -> bool {
        self.is_left_by(line) || self.met_by(line) == Some(true)
    }

    /// Whether `line` starts another example inside this fence: a fence like
    /// this one with an info string, such as `sh`, or after a list item's
    /// marker. The author then never closed this fence, although `CommonMark`
    /// reads on to the next line that can close it.
    pub(super) fn is_restarted_by(self, line: &str) -> bool {
        let in_item = || {
            let fence = Fence::opened_by(line).filter(|f| f.item > 0);
            fence.is_some_and(|f| f.mark == self.mark && f.len >= self.len)
        };
        !self.is_left_by(line) && (self.met_by(line) == Some(false) || in_item())
    }

    /// Whether one of `lines` ends this fence before another example starts in
    /// it.
    pub(super) fn closes_in(self, lines: &[&str]) -> bool {
        let mut decides = lines
            .iter()
            .filter(|l| self.ends_at(l) || self.is_restarted_by(l));
        decides.next().is_some_and(|l| self.ends_at(l))
    }
}

/// The character and the length of the fence at the start of `text`.
fn run(text: &str) -> Option<(char, usize)> {
    let mark = text.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let len = text.chars().take_while(|c| *c == mark).count();
    // The info string of a backtick fence contains no backtick, so a line
    // whose info string contains one is inline code.
    let info = &text[len..];
    (len >= 3 && !(mark == '`' && info.contains('`'))).then_some((mark, len))
}

/// The length of the marker of a list item at the start of `text`, such as `-`
/// or `1.`, when a space follows it.
fn list_marker(text: &str) -> Option<usize> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let end = text.as_bytes().get(digits)?;
    let is_marker = match digits {
        0 => b"-*+".contains(end),
        1..=9 => b".)".contains(end),
        _ => false,
    };
    (is_marker && text[digits + 1..].starts_with(' ')).then_some(digits + 1)
}

/// Given `open`, the fence open before `line`: the fence open after `line`,
/// and whether `line` is fenced code or one of its fences, by the rules of
/// [`unfenced`].
pub(super) fn fence_step(open: Option<Fence>, line: &str) -> (Option<Fence>, bool) {
    if let Some(f) = open.filter(|f| !f.is_left_by(line)) {
        return ((f.met_by(line) != Some(true)).then_some(f), true);
    }
    let opened = Fence::opened_by(line);
    (opened, opened.is_some())
}

/// For each of `lines`, whether it is fenced code or one of its fences, by
/// the rules of [`unfenced`].
pub(super) fn fenced(lines: &[&str]) -> Vec<bool> {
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
/// it, or at the end of the list item that contains it. A fence that never
/// closes runs to the end, as in `CommonMark`.
pub(super) fn unfenced<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines
        .iter()
        .zip(fenced(lines))
        .map(|(l, f)| if f { "" } else { *l })
        .collect()
}

/// The fence still open after `lines`, and the index of the line that opens it.
pub(super) fn open_at_end(lines: &[&str]) -> Option<(usize, Fence)> {
    let mut open: Option<(usize, Fence)> = None;
    for (k, line) in lines.iter().enumerate() {
        if open.is_none_or(|(_, f)| f.ends_at(line)) {
            let next = fence_step(open.map(|(_, f)| f), line).0;
            open = next.map(|f| (k, f));
        }
    }
    open
}

/// Whether one of the fences that open in `lines` never closes there: another
/// example starts in it, or it is open at the end.
pub(super) fn is_left_open(lines: &[&str]) -> bool {
    let mut open: Option<Fence> = None;
    for line in lines {
        if open.is_some_and(|f| f.is_restarted_by(line)) {
            return true;
        }
        open = fence_step(open, line).0;
    }
    open.is_some()
}
