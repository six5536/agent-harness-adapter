//! The conventions shared by the commands of tools: the exit codes, the
//! writes to standard output, the detection of a broken pipe, and the exit
//! code of a command's result, with `error: <message>` for a failure.

use std::{
    error::Error as StdError,
    io::{self, Write},
    process::ExitCode,
};

use serde::Serialize;

// sokf:begin exit-codes
// sokf-implements: KIT-14_AC-1
/// Exit code: no error.
pub const EXIT_OK: u8 = 0;
/// Exit code: errors found, such as findings at the error level or a failed
/// hook.
pub const EXIT_ERRORS: u8 = 1;
/// Exit code: a usage or internal error, reported on standard error.
pub const EXIT_FAILURE: u8 = 2;
// sokf:end exit-codes

/// Writes a fully rendered buffer to standard output and flushes it. The
/// function flushes the buffer itself because the runtime's flush at exit
/// discards its error. Without this flush, a broken pipe would show only
/// when the buffer filled during the rendering.
// sokf-implements: KIT-14_AC-3
pub fn write_stdout(bytes: &[u8]) -> io::Result<()> {
    write_all(&mut io::stdout().lock(), bytes)
}

fn write_all(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    out.write_all(bytes)?;
    out.flush()
}

/// `value` as one JSON object followed by a newline, and nothing else.
pub fn json_line(value: &impl Serialize) -> serde_json::Result<Vec<u8>> {
    let mut buf = serde_json::to_vec(value)?;
    buf.push(b'\n');
    Ok(buf)
}

/// Whether `error`, or an error that caused it, is a broken pipe, closed by
/// the reader of the output, rather than a real fault.
pub fn is_broken_pipe(error: &(dyn StdError + 'static)) -> bool {
    let mut cur = Some(error);
    while let Some(e) = cur {
        if e.downcast_ref::<io::Error>()
            .is_some_and(|io| io.kind() == io::ErrorKind::BrokenPipe)
        {
            return true;
        }
        cur = e.source();
    }
    false
}

/// The exit code of a command's result. For a failure, the function writes
/// `error: <message>` to `stderr` and returns [`EXIT_FAILURE`]. A broken
/// pipe gives [`EXIT_OK`] and no message, as in ripgrep, because the reader
/// of the output closed the pipe, as `| head` does, and the command didn't
/// fail.
// sokf-implements: KIT-14_AC-2
pub fn exit_code<E: StdError + 'static>(result: Result<u8, E>, stderr: &mut impl Write) -> u8 {
    match result {
        Ok(code) => code,
        Err(e) if is_broken_pipe(&e) => EXIT_OK,
        Err(e) => {
            let _ = writeln!(stderr, "error: {e}");
            EXIT_FAILURE
        }
    }
}

/// The process's exit code for a command's result, from [`exit_code`],
/// which writes any message to the process's standard error.
pub fn finish<E: StdError + 'static>(result: Result<u8, E>) -> ExitCode {
    ExitCode::from(exit_code(result, &mut io::stderr()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    // sokf-tests: KIT-14_AC-2
    #[test]
    fn broken_pipe_is_the_only_error_treated_as_clean() {
        let epipe = Error::io(
            "<stdout>",
            io::Error::new(io::ErrorKind::BrokenPipe, "Broken pipe"),
        );
        assert!(is_broken_pipe(&epipe));
        assert!(is_broken_pipe(&io::Error::from(io::ErrorKind::BrokenPipe)));
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::NotFound,
            io::ErrorKind::WriteZero,
        ] {
            let e = Error::io("<stdout>", io::Error::new(kind, "nope"));
            assert!(!is_broken_pipe(&e), "{kind:?} must not be swallowed");
        }
        assert!(!is_broken_pipe(&Error::Refused("no".into())));
    }

    // sokf-tests: KIT-14_AC-1
    // sokf-tests: KIT-14_AC-2
    #[test]
    fn exit_codes_and_the_error_line() {
        let mut err = Vec::new();
        assert_eq!(exit_code::<Error>(Ok(EXIT_ERRORS), &mut err), 1);
        let pipe = Error::io("<stdout>", io::Error::from(io::ErrorKind::BrokenPipe));
        assert_eq!(exit_code(Err(pipe), &mut err), 0);
        assert!(err.is_empty(), "{err:?}");
        assert_eq!(
            exit_code(
                Err(Error::UnknownHarness {
                    harness: "x".into()
                }),
                &mut err
            ),
            2
        );
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "error: no harness named `x`\n"
        );
        assert_eq!(finish::<Error>(Ok(0)), ExitCode::from(0));
    }

    // sokf-tests: KIT-14_AC-3
    #[test]
    fn stdout_helpers() {
        assert!(write_stdout(b"").is_ok());
        let mut buf = Vec::new();
        write_all(&mut buf, b"x\n").unwrap();
        assert_eq!(buf, b"x\n");
        assert_eq!(
            json_line(&serde_json::json!({"a": 1})).unwrap(),
            b"{\"a\":1}\n"
        );
    }
}
