//! A hook's answer, the same for every harness, and `emit`, which writes it
//! in the harness's form.

use std::{fmt::Display, io::Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    cli::{EXIT_ERRORS, EXIT_OK},
    harness::Harness,
    hook::Event,
};

// sokf:begin answer
/// What a hook decides. Each harness renders it in the harness's own form
/// (`Harness::answer`).
///
/// As JSON, an answer is `{"answer": "allow", "stderr"?}`,
/// `{"answer": "deny", "reason"}`, `{"answer": "continue", "reason"}`, or
/// `{"answer": "context", "text"}`.
// sokf-implements: KIT-11_AC-4
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "lowercase")]
#[non_exhaustive]
pub enum Answer {
    /// The hook has nothing to say, and at stop, it lets the agent stop.
    /// `stderr` contains text for the user, such as a report on which the
    /// hook blocked before.
    Allow {
        /// The text for stderr, when there is one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stderr: Option<String>,
    },
    /// Before a tool call or a prompt, the hook refuses it, with the reason.
    Deny {
        /// The reason, shown to the agent and the user.
        reason: String,
    },
    /// At stop, or at a sub-agent's stop, the hook keeps the agent, or the
    /// sub-agent, going, with the reason as its input.
    Continue {
        /// The reason.
        reason: String,
    },
    /// At session start, at a sub-agent's start, at prompt submit, or after a
    /// tool call, text added by the harness to the context of the agent, or
    /// of the sub-agent.
    Context {
        /// The text.
        text: String,
    },
}

impl Answer {
    /// The answer's name, such as `deny`, as an error message gives it.
    pub fn as_str(&self) -> &'static str {
        match self {
            Answer::Allow { .. } => "allow",
            Answer::Deny { .. } => "deny",
            Answer::Continue { .. } => "continue",
            Answer::Context { .. } => "context",
        }
    }

    /// The text for stderr, when there is one.
    pub fn stderr(&self) -> Option<&str> {
        match self {
            Answer::Allow { stderr } => stderr.as_deref(),
            _ => None,
        }
    }
}

/// The text written by a hook command, and its exit code, into which a
/// harness renders an [`Answer`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Output {
    /// The text for stdout, without a final newline.
    pub stdout: String,
    /// The text for stderr, when there is one.
    pub stderr: Option<String>,
    /// The exit code.
    pub exit: u8,
}
// sokf:end answer

impl Output {
    /// An output with `value` as compact JSON on stdout, and the exit code 0.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "a public signature of the published crate"
    )]
    pub fn json(value: Value) -> Self {
        Output {
            stdout: value.to_string(),
            stderr: None,
            exit: EXIT_OK,
        }
    }

    /// The output with `text` for stderr.
    #[must_use]
    pub fn stderr(mut self, text: Option<String>) -> Self {
        self.stderr = text;
        self
    }

    /// The output with the exit code `exit`.
    #[must_use]
    pub fn exit(mut self, exit: u8) -> Self {
        self.exit = exit;
        self
    }
}

/// Writes a hook's answer or failure through `harness`, and returns the exit
/// code. For an answer, it writes the stderr text of the harness's output,
/// then its stdout text and a newline, and returns the harness's exit code.
/// For a failure, or for an answer that the harness can't express for
/// `event`, it writes `error: <message>` on stderr and nothing on stdout,
/// and returns 1.
// sokf-implements: KIT-11_AC-5
pub fn emit<E: Display>(
    harness: &dyn Harness,
    event: Event,
    result: Result<Answer, E>,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> std::io::Result<u8> {
    let rendered = result
        .map_err(|e| e.to_string())
        .and_then(|a| harness.answer(event, &a).map_err(|e| e.to_string()));
    match rendered {
        Ok(out) => {
            if let Some(text) = &out.stderr {
                stderr.write_all(text.as_bytes())?;
            }
            stdout.write_all(format!("{}\n", out.stdout).as_bytes())?;
            stdout.flush()?;
            Ok(out.exit)
        }
        Err(e) => {
            writeln!(stderr, "error: {e}")?;
            Ok(EXIT_ERRORS)
        }
    }
}
