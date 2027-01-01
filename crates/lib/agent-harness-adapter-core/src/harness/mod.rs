//! The code shared by every harness: the [`Harness`] trait, the parts that
//! a harness renders (`file`, `region`, `merge`, and `external`), the state
//! of each part, the choice made for a shared location, the record, the
//! declined parts, and [`install`], [`status`], and [`uninstall`] over a
//! set of harnesses. The formats of each harness are in its own module,
//! such as [`claude`](crate::claude).

mod adapter;
mod behind_link;
mod bounds;
mod companion;
mod copied;
mod declined;
mod edits;
mod elsewhere;
mod entries;
mod examine;
mod file;
mod folder;
mod found;
#[cfg(all(test, unix))]
mod growth;
mod in_source;
mod install;
mod installed;
mod keep;
mod leftover;
mod marks;
mod meaning;
mod merge;
mod missed;
mod names;
mod one_place;
mod options;
mod part;
mod planning;
mod record;
mod reference;
mod region;
mod remaining;
mod remarks;
mod result;
mod shared;
mod state;
mod status;
mod still_loaded;
mod tool;
mod uninstall;
mod write;

pub use adapter::{Companion, Context, Harness, Reads, builtin, find};
pub(crate) use bounds::{Access, Bounds, Role};
pub use declined::{DeclinedStore, TomlDeclined};
pub(crate) use edits::edits_within;
pub use edits::{Edit, edits};
pub use folder::{FolderVariable, user_folder};
pub(crate) use folder::{Folders, installed_in, is_table_of};
pub(crate) use in_source::finds;
pub use install::install;
pub use installed::{expand, installed};
pub(crate) use installed::{skipped_note, unknown_note, unknown_tables};
pub use keep::{Kept, keep_instructions};
pub(crate) use keep::{is_kept, keep_beside};
pub(crate) use meaning::{digits, plain, reads_as_text};
pub use merge::{EntryMatch, MergeOp};
pub(crate) use merge::{
    holds_nothing, render_merge, render_restored, render_unmerge,
    rule::{self, ArrayRules, Effect, Lists, ObjectRules, Rule},
};
pub use names::part_names;
pub(crate) use names::{PartNames, names_of};
pub use one_place::same_text;
pub(crate) use options::FilePermissions;
pub use options::{Force, InstallOptions};
pub(crate) use part::Profile;
pub use part::{ExternalPart, Part};
pub(crate) use planning::check_install;
pub(crate) use record::read_record;
pub use region::Markers;
pub(crate) use region::TextKind;
pub use remarks::Remarks;
pub use result::{Action, HarnessList, HarnessResult, InstallResult, MissingSource, PartResult};
pub use state::State;
pub use status::status;
pub(crate) use status::status_within;
pub use tool::{Scope, Tool};
pub(crate) use tool::{is_tool_name, record_of, root_of};
pub(crate) use uninstall::check_uninstall;
pub use uninstall::{UninstallOptions, uninstall};
pub(crate) use write::is_unchanged;
