//! The `file` kind of part, whose files the tool owns whole.

use crate::{
    eol::normalise,
    harness::part::{Kind, Part},
};

/// The files written by a `file` part, each with LF line endings, or none
/// for a part of another kind.
pub(crate) fn render_files(part: &Part) -> Vec<(String, String)> {
    match &part.kind {
        Kind::Files { files, .. } => files
            .iter()
            .map(|(p, t)| (p.clone(), normalise(t)))
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // sokf-tests: KIT-2_AC-1
    #[test]
    fn renders_each_file_with_lf() {
        let part = Part::files("x", "d", vec![("a.md".into(), "a\r\nb\r\n".into())]);
        assert_eq!(
            render_files(&part),
            vec![("a.md".to_string(), "a\nb\n".to_string())]
        );
        let files = render_files(&Part::region("i", "N.md", "b"));
        assert!(files.is_empty(), "{files:?}");
    }
}
