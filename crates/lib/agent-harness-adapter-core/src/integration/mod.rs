//! A tool's integration, declared once without naming a harness: an
//! instructions block, skills, hooks, MCP servers, permissions, subagents,
//! and slash commands, and any raw parts for one harness. Each
//! [`Harness`](crate::harness::Harness) renders it into the harness's own
//! files.

mod declaration;
mod items;
mod skill;
mod source;

pub use declaration::{ADAPTER, BlockOrder, Integration, Item};
pub use items::{Agent, Command, Hook, McpServer, Transport};
pub use skill::Skill;
pub use source::Source;
