//! The crate's error type.

use std::{fmt, io, path::PathBuf};

use crate::{fs::one_line, harness::Scope};

/// The errors of the library. Every variant but [`Error::Io`],
/// [`Error::Internal`], and [`Error::Unfinished`] is a refusal: `install`
/// returns it before any write.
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
    /// early or start another block. The library refuses the text instead of
    /// escaping the line, because it never changes a tool's words.
    MarkedInstructions {
        /// The marker line.
        line: String,
    },
    /// A text handed over by a tool, its instructions or a text to keep,
    /// that leaves a code fence open, which would hide the blocks after it.
    OpenFence {
        /// Which text: `the instructions` or `the text to keep`.
        text: String,
        /// The line that opens the fence.
        line: String,
    },
    /// A variable that moves a harness's folder at the user scope, such as
    /// `CLAUDE_CONFIG_DIR`, whose value is not an absolute path. The folder
    /// given by such a value depends on the directory in which the harness
    /// starts, which an install cannot know.
    RelativeFolder {
        /// The variable.
        variable: String,
        /// The variable's value.
        value: String,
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
    /// A file that a setup from a project's config would change, although a
    /// commit to the project's repository couldn't: a file outside the
    /// repository, or one of git's own files.
    OutsideRepository {
        /// The file, relative to the config's root, or its whole path when it
        /// isn't below the root.
        file: String,
        /// The place to which the file leads, after every link and `..`, or a
        /// text that says that the place can't be resolved.
        place: String,
        /// The directory of the repository.
        repository: String,
        /// What the user can do about the file.
        advice: String,
    },
    /// A file whose text a setup from a project's config would copy into the
    /// project, although a commit to the project's repository couldn't change
    /// the file. The file can therefore be a private one of the user's.
    OutsideSource {
        /// The file, relative to the config's root, or its whole path when it
        /// isn't below the root.
        file: String,
        /// The place to which the file leads, after every link and `..`, or a
        /// text that says that the place can't be resolved.
        place: String,
        /// The directory of the repository.
        repository: String,
        /// What the user can do about the file.
        advice: String,
    },
    /// A file into which a run would write the text that the setup takes from
    /// the same file, so that the write would add a second copy of the
    /// text, or another frontmatter, to the file.
    OwnFile {
        /// The file, relative to the root, or its whole path when it isn't
        /// below the root.
        file: String,
        /// The name of the part with the text.
        part: String,
        /// The harness id.
        harness: String,
        /// What the user can do about the file.
        advice: String,
    },
    /// The refusal of a later step of an install that has already changed
    /// files, or any error of the install that follows the write of the declined
    /// parts in [`Setup::disable`](crate::manifest::Setup::disable) and
    /// [`Setup::enable`](crate::manifest::Setup::enable). Another install
    /// continues from there.
    Unfinished(Box<Error>),
    /// A refusal from the tool's own [`ExternalPart`] or [`DeclinedStore`],
    /// a refusal by [`follow`] of a request that it cannot serve, a refusal by
    /// [`Setup::disable`](crate::manifest::Setup::disable) or
    /// [`Setup::enable`](crate::manifest::Setup::enable) of a name that it
    /// doesn't know or of a call without an installed harness, or a refusal
    /// of a variable that moves a harness's folder and whose value is not
    /// valid UTF-8.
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

    /// The error of an install that has already changed files when it meets
    /// `self`: a refusal in [`Error::Unfinished`], and any other error as it
    /// is.
    #[must_use]
    pub fn unfinished(self) -> Self {
        match self {
            Error::Io { .. } | Error::Internal(_) | Error::Unfinished(_) => self,
            refusal => Error::Unfinished(Box::new(refusal)),
        }
    }

    /// The message, which can contain any character of a path or a name.
    fn message(&self) -> String {
        match self {
            Error::UnknownScope { name } => format!("no scope named `{name}`"),
            Error::UnknownEvent { name } => format!("no hook event named `{name}`"),
            Error::UnknownHarness { harness } => format!("no harness named `{harness}`"),
            Error::UnsupportedScope { harness, scope } => {
                format!("harness `{harness}` has no {scope} scope")
            }
            Error::UnknownPart { harness, part } => {
                format!("harness `{harness}` has no part named `{part}`")
            }
            Error::DeclinedPart {
                harness,
                part,
                store,
            } => format!(
                "harness `{harness}` declines `{part}` in {store}; remove it from `without` there to force it"
            ),
            Error::NoBlock { tool, scope } => {
                format!("no file holds the block of `{tool}` at {scope} scope")
            }
            Error::MarkedText { line } => {
                format!("the text to keep holds a block's marker: `{line}`")
            }
            Error::MarkedInstructions { line } => {
                format!("the instructions hold a block's marker: `{line}`")
            }
            Error::OpenFence { text, line } => {
                format!("{text}: the code fence opened by the line {line:?} never closes")
            }
            Error::RelativeFolder { variable, value } => {
                format!("{variable} is not an absolute path: `{value}`")
            }
            Error::Unsupported { harness, what } => {
                format!("harness `{harness}` cannot {what}")
            }
            Error::File { file, message } => format!("{file}: {message}"),
            Error::OutsideRepository {
                file,
                place,
                repository,
                advice,
            } => format!(
                "{file} leads to {place}, outside what a commit to {repository} can change, so a project's config can't change it: {advice}"
            ),
            Error::OutsideSource {
                file,
                place,
                repository,
                advice,
            } => format!(
                "{file} leads to {place}, outside what a commit to {repository} can change, so a project's config can't copy its text into the project: {advice}"
            ),
            Error::OwnFile {
                file,
                part,
                harness,
                advice,
            } => format!(
                "the setup takes the text of `{part}` for {harness} from {file}, and would write the text into the same file: {advice}"
            ),
            Error::Unfinished(refusal) => {
                format!("{refusal}; files have changed, and another install continues from there")
            }
            Error::Refused(message) => message.clone(),
            Error::Io { path, source } => format!("{}: {source}", path.display()),
            Error::Internal(message) => format!("internal: {message}"),
        }
    }
}

/// The message on one line, escaped as [`one_line`] says, whatever text the
/// variant contains.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&one_line(&self.message()))
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            Error::Unfinished(refusal) => Some(refusal),
            _ => None,
        }
    }
}

/// The crate's result type.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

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
                Error::RelativeFolder {
                    variable: "CODEX_HOME".into(),
                    value: "work".into(),
                },
                "CODEX_HOME is not an absolute path: `work`",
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
            (
                Error::OutsideRepository {
                    file: ".r".into(),
                    place: "~/r".into(),
                    repository: "~/p".into(),
                    advice: "move it".into(),
                },
                ".r leads to ~/r, outside what a commit to ~/p can change, so a project's config can't change it: move it",
            ),
            (Error::Refused("could not run x".into()), "could not run x"),
            (Error::Internal("bug".into()), "internal: bug"),
        ];
        for (e, text) in cases {
            assert_eq!(e.to_string(), text);
            assert!(std::error::Error::source(&e).is_none());
        }
    }

    #[test]
    fn a_path_or_a_name_adds_no_line_to_an_error() {
        let odd = "a\nerror: b\u{1b}[2J";
        let denied = io::Error::new(io::ErrorKind::PermissionDenied, "denied");
        for (e, text) in [
            (Error::io(odd, denied), r"a\nerror: b\u{1b}[2J: denied"),
            (
                Error::file(odd, "x").unfinished(),
                r"a\nerror: b\u{1b}[2J: x; files have changed, and another install continues from there",
            ),
            (Error::Refused(odd.into()), r"a\nerror: b\u{1b}[2J"),
        ] {
            assert_eq!(e.to_string(), text);
        }
    }

    #[test]
    fn a_text_from_its_own_file_gives_the_file_the_part_and_the_harness() {
        let e = Error::OwnFile {
            file: "AGENTS.md".into(),
            part: "instructions".into(),
            harness: "codex".into(),
            advice: "move the text".into(),
        };
        assert_eq!(
            e.to_string(),
            "the setup takes the text of `instructions` for codex from AGENTS.md, and would write the text into the same file: move the text"
        );
    }

    #[test]
    fn a_refused_copy_gives_the_file_the_place_and_the_advice() {
        let e = Error::OutsideSource {
            file: "x/notes".into(),
            place: "~/key".into(),
            repository: "~/p".into(),
            advice: "replace the link".into(),
        };
        assert_eq!(
            e.to_string(),
            "x/notes leads to ~/key, outside what a commit to ~/p can change, so a project's config can't copy its text into the project: replace the link"
        );
    }
}
