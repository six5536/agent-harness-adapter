//! Hooks, the same for every harness: the hook events, the input sent by a
//! harness, the answer given by a hook, [`emit`], which writes the answer in
//! the harness's form, and [`LoopGuard`]. The public submodules
//! contain the hooks file ([`file`](mod@file)), the hook contract ([`wire`]), and the
//! names of tool calls in Claude Code's terms ([`claude_names`]).

mod answer;
pub mod claude_names;
mod event;
pub mod file;
mod guard;
mod input;
pub mod wire;

pub use answer::{Answer, Output, emit};
pub use event::{Event, ToolCall, ToolKind};
pub use file::HooksFile;
pub use guard::LoopGuard;
pub use input::HookInput;
