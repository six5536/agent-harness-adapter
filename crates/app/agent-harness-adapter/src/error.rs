//! The errors of `agent-harness-adapter`: the library's errors, IO errors on
//! the standard streams, and mistakes in the arguments that clap can't detect.

use std::{
    fmt,
    io::{self, Write},
};

use agent_harness_adapter_core::fs::one_line;

/// What can make an `agent-harness-adapter` command fail.
#[derive(Debug)]
pub enum Error {
    /// An error from the library, such as a refusal, a mistake in a
    /// manifest, or a failed file operation.
    Core(agent_harness_adapter_core::Error),
    /// Reading stdin, or writing stdout or stderr.
    Io(io::Error),
    /// A mistake in the arguments, such as user scope with no home directory.
    Usage(String),
    /// A refusal whose message continues with a list, such as of files.
    Listed {
        /// The message before the list.
        message: String,
        /// The lines after the message, each of which stays a separate line.
        lines: Vec<String>,
    },
}

/// `agent-harness-adapter`'s result.
pub type Result<T> = std::result::Result<T, Error>;

/// Writes `text` to `out` as one line, escaped as [`one_line`] says, so that no
/// path or name in it can add a line or change the terminal. Use it for every
/// message of a command except an error, a hook's message, and the list of a
/// migration's moves, whose lines `Plan::describe` escapes.
// sokf-implements: AHA-3_AC-12
pub fn say(out: &mut impl Write, text: &str) -> Result<()> {
    writeln!(out, "{}", one_line(text))?;
    Ok(())
}

/// The message with each line escaped as [`one_line`] says.
// sokf-implements: AHA-3_AC-12
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Core(e) => e.fmt(f),
            Error::Io(e) => f.write_str(&one_line(&e.to_string())),
            Error::Usage(m) => f.write_str(&one_line(m)),
            Error::Listed { message, lines } => {
                f.write_str(&one_line(message))?;
                lines
                    .iter()
                    .try_for_each(|line| write!(f, "\n{}", one_line(line)))
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Core(e) => Some(e),
            Error::Io(e) => Some(e),
            Error::Usage(_) | Error::Listed { .. } => None,
        }
    }
}

impl From<agent_harness_adapter_core::Error> for Error {
    fn from(e: agent_harness_adapter_core::Error) -> Self {
        Error::Core(e)
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::*;

    #[test]
    fn each_kind_displays_and_chains() {
        let core = Error::from(agent_harness_adapter_core::Error::Refused("no".into()));
        assert_eq!(core.to_string(), "no");
        assert!(core.source().is_some());
        let io = Error::from(io::Error::new(io::ErrorKind::BrokenPipe, "pipe"));
        assert_eq!(io.to_string(), "pipe");
        assert!(agent_harness_adapter_core::cli::is_broken_pipe(&io));
        let usage = Error::Usage("set HOME".into());
        assert_eq!(usage.to_string(), "set HOME");
        assert!(usage.source().is_none());
    }

    // sokf-tests: AHA-3_AC-12
    #[test]
    fn a_refusal_with_a_list_keeps_only_its_own_line_breaks() {
        let e = Error::Listed {
            message: "x\ny:".into(),
            lines: vec!["  a\nb".into(), "  c\u{1b}[2J".into()],
        };
        assert_eq!(e.to_string(), "x\\ny:\n  a\\nb\n  c\\u{1b}[2J");
        assert!(e.source().is_none());
        let usage = Error::Usage("a\nb".into());
        assert_eq!(usage.to_string(), "a\\nb");
        let mut out = Vec::new();
        say(&mut out, "a\nb").unwrap();
        assert_eq!(out, b"a\\nb\n");
    }
}
