//! Claude Code: [`Claude`], the harness, and [`instructions_file`], which
//! chooses the instructions file read by Claude Code.

mod adapter;

pub use adapter::{Claude, instructions_file};
pub(crate) use adapter::{matcher, named_matcher, tool_kind};
