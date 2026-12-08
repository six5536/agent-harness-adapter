//! The crate's error type.

use std::{fmt, io, path::PathBuf};

use crate::harness::Scope;

// sokf:begin error
/// The errors of the library. Every variant but [`Error::Io`] and
/// [`Error::Internal`] is a refusal: `install` returns it before any write.
// sokf-implements: KIT-16_AC-1
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// A scope name that is not `project`, `user`, or `local`.
    UnknownScope {
        /// The name given.
        name: String,
    },
    /// A hook event name that no [`Event`](crate::hook::Event) has.
    UnknownEvent {
        /// The name given.
        name: String,
    },
    /// A harness id the tool does not support.
    UnknownHarness {
        /// The harness id given.
        harness: String,
    },
    /// A harness that has no files at the scope.
    UnsupportedScope {
        /// The harness id.
        harness: String,
        /// The scope given.
        scope: Scope,
    },
    /// A part name, such as one given to `--force`, that the profile of no
    /// named harness has.
    UnknownPart {
        /// The harness, or the named harnesses separated by commas.
        harness: String,
        /// The part name given.
        part: String,
    },
    /// A forced part that the user declined for a harness in the tool's
    /// configuration.
    DeclinedPart {
        /// The harness for which the user declined the part.
        harness: String,
        /// The part name given.
        part: String,
        /// Where the user declined the part, such as `.tool/config.toml`.
        store: String,
    },
    /// No file contains the tool's block, at a scope where
    /// [`keep_instructions`] has no standard file for the kept text.
    ///
    /// [`keep_instructions`]: crate::harness::keep_instructions
    NoBlock {
        /// The tool's name.
        tool: String,
        /// The scope given.
        scope: Scope,
    },
    /// A text to keep that contains a marker line of a block, which would
    /// make the text a block ([`keep_instructions`]).
    ///
    /// [`keep_instructions`]: crate::harness::keep_instructions
    MarkedText {
        /// The marker line.
        line: String,
    },
    /// Instructions handed over by a tool, not read from a source, that
    /// contain a marker line of a block, which would end the tool's block
    /// early or start another block (`KIT-17_AC-12`).
    MarkedInstructions {
        /// The marker line.
        line: String,
    },
    /// A text handed over by a tool, its instructions or a text to keep,
    /// that leaves a code fence open, which would hide the blocks after it
    /// (`KIT-17_AC-12`, `KIT-27_AC-7`).
    OpenFence {
        /// Which text: `the instructions` or `the text to keep`.
        text: String,
        /// The line that opens the fence.
        line: String,
    },
    /// Something that a harness cannot do, such as an answer that it cannot
    /// give at an event.
    Unsupported {
        /// The harness id.
        harness: String,
        /// What the harness cannot do, such as `answer deny at stop`.
        what: String,
    },
    /// A file that the library must read, and that does not parse or has the
    /// wrong shape.
    File {
        /// The file, as the tool shows it.
        file: String,
        /// What is wrong with it.
        message: String,
    },
    /// A refusal from the tool's own [`ExternalPart`] or [`DeclinedStore`],
    /// or a refusal by [`follow`] of a request that it cannot serve.
    ///
    /// [`ExternalPart`]: crate::harness::ExternalPart
    /// [`DeclinedStore`]: crate::harness::DeclinedStore
    /// [`follow`]: crate::follow()
    Refused(String),
    /// An I/O failure on `path`.
    Io {
        /// The path of the failed operation.
        path: PathBuf,
        /// The underlying I/O error.
        source: io::Error,
    },
    /// A bug, or an inconsistent integration or harness.
    Internal(String),
}
// sokf:end error

impl Error {
    /// An [`Error::Io`] for `path` from an [`io::Error`].
    pub fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
        }
    }

    /// An [`Error::File`] for `file`, as the tool shows it, with `message`,
    /// what is wrong with the file.
    pub fn file(file: impl Into<String>, message: impl Into<String>) -> Self {
        Error::File {
            file: file.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnknownScope { name } => write!(f, "no scope named `{name}`"),
            Error::UnknownEvent { name } => write!(f, "no hook event named `{name}`"),
            Error::UnknownHarness { harness } => write!(f, "no harness named `{harness}`"),
            Error::UnsupportedScope { harness, scope } => {
                write!(f, "harness `{harness}` has no {scope} scope")
            }
            Error::UnknownPart { harness, part } => {
                write!(f, "harness `{harness}` has no part named `{part}`")
            }
            Error::DeclinedPart {
                harness,
                part,
                store,
            } => write!(
                f,
                "harness `{harness}` declines `{part}` in {store}; remove it from `without` there to force it"
            ),
            Error::NoBlock { tool, scope } => {
                write!(f, "no file holds the block of `{tool}` at {scope} scope")
            }
            Error::MarkedText { line } => {
                write!(f, "the text to keep holds a block's marker: `{line}`")
            }
            Error::MarkedInstructions { line } => {
                write!(f, "the instructions hold a block's marker: `{line}`")
            }
            Error::OpenFence { text, line } => {
                write!(
                    f,
                    "{text}: the code fence opened by the line {line:?} never closes"
                )
            }
            Error::Unsupported { harness, what } => {
                write!(f, "harness `{harness}` cannot {what}")
            }
            Error::File { file, message } => write!(f, "{file}: {message}"),
            Error::Refused(message) => f.write_str(message),
            Error::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Error::Internal(message) => write!(f, "internal: {message}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// The crate's result type.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    // sokf-tests: KIT-16_AC-1
    #[test]
    fn each_kind_displays_one_line() {
        let e = Error::io(
            "/tmp/x",
            io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        );
        let msg = e.to_string();
        assert!(msg.contains("/tmp/x") && msg.contains("denied"), "{msg}");
        assert!(std::error::Error::source(&e).is_some());
        let cases = [
            (
                Error::UnknownScope { name: "g".into() },
                "no scope named `g`",
            ),
            (
                Error::UnknownEvent { name: "e".into() },
                "no hook event named `e`",
            ),
            (
                Error::UnknownHarness {
                    harness: "x".into(),
                },
                "no harness named `x`",
            ),
            (
                Error::UnsupportedScope {
                    harness: "cursor".into(),
                    scope: Scope::Local,
                },
                "harness `cursor` has no local scope",
            ),
            (
                Error::UnknownPart {
                    harness: "claude".into(),
                    part: "p".into(),
                },
                "harness `claude` has no part named `p`",
            ),
            (
                Error::Unsupported {
                    harness: "copilot".into(),
                    what: "answer context at stop".into(),
                },
                "harness `copilot` cannot answer context at stop",
            ),
            (
                Error::MarkedInstructions {
                    line: "<!-- /x:harness -->".into(),
                },
                "the instructions hold a block's marker: `<!-- /x:harness -->`",
            ),
            (
                Error::OpenFence {
                    text: "the instructions".into(),
                    line: "```text".into(),
                },
                "the instructions: the code fence opened by the line \"```text\" never closes",
            ),
            (
                Error::file("a.json", "is not a JSON object"),
                "a.json: is not a JSON object",
            ),
            (
                Error::NoBlock {
                    tool: "pakf".into(),
                    scope: Scope::User,
                },
                "no file holds the block of `pakf` at user scope",
            ),
            (
                Error::MarkedText {
                    line: "<!-- x:harness -->".into(),
                },
                "the text to keep holds a block's marker: `<!-- x:harness -->`",
            ),
            (Error::Refused("could not run x".into()), "could not run x"),
            (Error::Internal("bug".into()), "internal: bug"),
        ];
        for (e, text) in cases {
            assert_eq!(e.to_string(), text);
            assert!(std::error::Error::source(&e).is_none());
        }
    }
}
