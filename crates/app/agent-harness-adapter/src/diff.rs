//! `agent-harness-adapter diff` prints a unified diff of each part edited by
//! hand, from the text that `install` would write to the text found.

use agent_harness_adapter_core::{Edit, cli, fs::one_line};
use clap::Args;
use similar::TextDiff;

use crate::{
    error::Result,
    install::{Common, load},
};

// sokf:begin args
/// `agent-harness-adapter diff`.
#[derive(Debug, Args)]
pub struct DiffArgs {
    #[command(flatten)]
    pub common: Common,
    /// The harnesses (default: the ones installed before).
    #[arg(long, value_name = "IDS", value_delimiter = ',')]
    pub harness: Vec<String>,
}
// sokf:end args

// sokf-implements: AHA-3_AC-7
pub fn run(args: &DiffArgs) -> Result<u8> {
    let setup = load(&args.common, None)?;
    let text: String = setup.edits(&args.harness)?.iter().map(patch).collect();
    cli::write_stdout(text.as_bytes())?;
    Ok(cli::EXIT_OK)
}

/// `edit` as a unified diff with three lines of context. The path in the header
/// is escaped, but the text of the file stays as it is.
// sokf-implements: AHA-3_AC-12
fn patch(edit: &Edit) -> String {
    let path = one_line(&edit.path);
    TextDiff::from_lines(&edit.expected, &edit.found)
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{path}"), &format!("b/{path}"))
        .to_string()
}
