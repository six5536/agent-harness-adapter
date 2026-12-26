//! `Finding`: one line of a report.

use serde::{Deserialize, Serialize};

use crate::fs::one_line;

// sokf:begin finding
/// How a finding is reported.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Severity {
    /// A failure, for which the tool exits with the code 1.
    Error,
    /// A problem that the tool cannot settle alone.
    Warning,
    /// A note for the reader, never a failure.
    Info,
}

impl Severity {
    /// The level as the text report shows it.
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

/// One line of a report: a problem on a file, with its severity.
// sokf-implements: KIT-13_AC-1
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Finding {
    /// The file of the finding, as the tool shows paths.
    pub path: String,
    /// The line, when one applies.
    pub line: Option<usize>,
    /// Error, warning, or info.
    pub severity: Severity,
    /// The message.
    pub message: String,
    /// What the finding breaks, such as `CFG-3` or `spec §8`, shown in
    /// parentheses after the message.
    pub authority: Option<String>,
}
// sokf:end finding

/// Build a finding with [`Finding::error`], [`Finding::warning`], or
/// [`Finding::info`], then [`Finding::line`] and [`Finding::authority`].
impl Finding {
    /// A finding of `severity` on `path`, with no line and no authority.
    pub fn new(severity: Severity, path: impl Into<String>, message: impl Into<String>) -> Self {
        Finding {
            path: path.into(),
            line: None,
            severity,
            message: message.into(),
            authority: None,
        }
    }

    /// An error finding.
    pub fn error(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Error, path, message)
    }

    /// A warning finding.
    pub fn warning(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Warning, path, message)
    }

    /// An info finding.
    pub fn info(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Info, path, message)
    }

    /// The finding on the line `line`.
    #[must_use]
    pub fn line(mut self, line: usize) -> Self {
        self.line = Some(line);
        self
    }

    /// The finding with `authority`, what the finding breaks.
    #[must_use]
    pub fn authority(mut self, authority: impl Into<String>) -> Self {
        self.authority = Some(authority.into());
        self
    }

    /// The message with its authority: `<message> (<authority>)`.
    pub fn full_message(&self) -> String {
        match &self.authority {
            Some(a) => format!("{} ({a})", self.message),
            None => self.message.clone(),
        }
    }

    /// The text line: `<path>:<line>: <level>: <message> (<authority>)`,
    /// without `:<line>` when the finding has no line, and without
    /// ` (<authority>)` when it has no authority. The line is escaped as
    /// [`one_line`] says.
    pub fn to_line(&self) -> String {
        let level = self.severity.as_str();
        let line = self.line.map(|n| format!(":{n}")).unwrap_or_default();
        one_line(&format!(
            "{}{line}: {level}: {}",
            self.path,
            self.full_message()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // sokf-tests: KIT-13_AC-1
    // sokf-tests: KIT-13_AC-3
    #[test]
    fn the_line_carries_the_level_and_authority() {
        let f = Finding::error("a.yaml", "bad").line(3).authority("CFG-1");
        assert_eq!(f.to_line(), "a.yaml:3: error: bad (CFG-1)");
        let f = Finding::warning("a.yaml", "odd");
        assert_eq!(f.to_line(), "a.yaml: warning: odd");
        let f = Finding::info("c.toml", "project wins")
            .line(1)
            .authority("CLI-3");
        assert_eq!(f.severity, Severity::Info);
        assert_eq!(f.to_line(), "c.toml:1: info: project wins (CLI-3)");
        let f = Finding::error("a\nb", "c\u{1b}[2J").authority("d\ne");
        assert_eq!(f.to_line(), r"a\nb: error: c\u{1b}[2J (d\ne)");
        assert_eq!(f.path, "a\nb");
    }

    #[test]
    fn findings_round_trip_through_serde() {
        let f = Finding::error("a.md", "bad").line(3).authority("spec §8");
        let json = serde_json::to_string(&f).unwrap();
        assert!(json.contains("\"severity\":\"error\""), "{json}");
        let back: Finding = serde_json::from_str(&json).unwrap();
        assert_eq!(back, f);
    }
}
