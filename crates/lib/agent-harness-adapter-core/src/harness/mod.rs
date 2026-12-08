//! The code shared by every harness: the [`Harness`] trait, the parts that
//! a harness renders (`file`, `region`, `merge`, and `external`), the state
//! of each part, the choice made for a shared location, the record, the
//! declined parts, and [`install`], [`status`], and [`uninstall`] over a
//! set of harnesses. The formats of each harness are in its own module,
//! such as [`claude`](crate::claude).

mod adapter;
mod companion;
mod declined;
mod edits;
mod file;
mod install;
mod installed;
mod keep;
mod meaning;
mod merge;
mod missed;
mod part;
mod record;
mod region;
mod result;
mod shared;
mod state;
mod status;
mod tool;
mod uninstall;
mod write;

pub use adapter::{Companion, Context, Harness, Reads, builtin, find};
pub use declined::{DeclinedStore, TomlDeclined};
pub use edits::{Edit, edits};
pub use install::{Force, InstallOptions, install};
pub use installed::{expand, installed};
pub(crate) use keep::keep_beside;
pub use keep::{Kept, keep_instructions};
pub(crate) use meaning::{digits, plain, reads_as_text};
pub(crate) use merge::parse_toml;
pub use merge::{EntryMatch, MergeOp};
pub(crate) use part::Profile;
pub use part::{ExternalPart, Part};
pub(crate) use record::read_record;
pub use region::Markers;
pub(crate) use region::TextKind;
pub use result::{Action, HarnessResult, InstallResult, MissingSource, PartResult};
pub use state::State;
pub use status::status;
pub(crate) use tool::is_tool_name;
pub use tool::{Scope, Tool};
pub use uninstall::{UninstallOptions, uninstall};
