//! Who can use the files of a migration.

use std::path::Path;

use agent_harness_adapter_core::fs::FileAccess;
pub(super) use agent_harness_adapter_core::fs::has_more_readers;

/// The access of the file at `path`, or of the file to which a link there leads,
/// or `None` when there is no such file. A link to the null device, which counts
/// as an empty file, also gives `None`, because every user can write to the
/// device.
pub(super) fn permissions(path: &Path) -> Option<FileAccess> {
    FileAccess::of(path)
}
