//! Line endings: the modules of file parts and of regions read and write
//! text with LF line endings, and the loop guard hashes text with them. A
//! change of one place in a file keeps the line ending of the file.

/// `text` with each CRLF replaced by LF.
pub(crate) fn normalise(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// The line ending of `text`: CRLF when the text has one, else LF.
pub(crate) fn of(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// The end of the line of `text` that contains the byte `at`, after its line
/// break.
pub(crate) fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |n| at + n + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crlf_reads_as_lf_and_a_lone_cr_stays() {
        assert_eq!(normalise("x\r\ny\r\n"), "x\ny\n");
        assert_eq!(normalise("x\ry\n"), "x\ry\n");
    }
}
