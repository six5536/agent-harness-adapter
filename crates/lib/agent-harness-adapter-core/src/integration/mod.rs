//! A tool's integration, declared once without naming a harness: an
//! instructions block, skills, hooks, MCP servers, permissions, subagents,
//! and slash commands, and any raw parts for one harness. Each
//! [`Harness`](crate::harness::Harness) renders it into the harness's own
//! files.

mod declaration;
mod hook;
mod items;
mod one_name;
mod skill;
mod source;
mod text_file;

pub(crate) use declaration::DISPATCH;
pub use declaration::{ADAPTER, BlockOrder, Integration, Item};
pub use hook::{Background, Hook};
pub use items::{Agent, Command, McpServer, Transport};
pub use skill::Skill;
pub use source::Source;
pub(crate) use source::{HOOKS, SERVERS, SourceFile, SourceFiles, standard_sources};
pub(crate) use text_file::{Copies, Given, TextFile, TextOf};
