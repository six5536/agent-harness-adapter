//! The permissions that the files of a migration keep.

use std::{
    fs::{self, Permissions},
    path::Path,
};

/// The permissions of the file at `path`, or of the file to which a link there
/// leads, or `None` when there is no such file. A link to the null device, which
/// counts as an empty file, also gives `None`, because every user can write to
/// the device.
pub(super) fn permissions(path: &Path) -> Option<Permissions> {
    let meta = fs::metadata(path).ok()?;
    meta.is_file().then(|| meta.permissions())
}

/// Whether a group or other users can read the file `to`, but not the file
/// `from`. The function follows each link. It always gives `false` on Windows,
/// which has no such permissions.
// sokf-implements: AHA-9_AC-26
#[cfg(unix)]
pub(super) fn has_more_readers(to: &Path, from: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let access = |path: &Path| {
        let meta = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
        Some((meta.mode(), meta.gid()))
    };
    match (access(to), access(from)) {
        (Some(to), Some(from)) => is_wider(to, from),
        _ => false,
    }
}

#[cfg(not(unix))]
pub(super) fn has_more_readers(_: &Path, _: &Path) -> bool {
    false
}

/// Whether a file with the mode and the group `to` has readers, other than its
/// owner, that a file with the mode and the group `from` doesn't have.
#[cfg(unix)]
fn is_wider((to, to_group): (u32, u32), (from, from_group): (u32, u32)) -> bool {
    let has_new_class = to & !from & 0o044 != 0;
    let is_other_group = to & 0o040 != 0 && from & 0o004 == 0 && to_group != from_group;
    has_new_class || is_other_group
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    // A test can't give a file to a group to which its user doesn't belong.
    // sokf-tests: AHA-9_AC-26
    #[test]
    fn another_group_has_more_readers() {
        let (a, b) = (1, 2);
        for (to, from, wider) in [
            ((0o640, a), (0o640, a), false),
            ((0o640, a), (0o640, b), true),
            ((0o600, a), (0o640, b), false),
            ((0o640, a), (0o600, a), true),
            // Everyone can read the original.
            ((0o640, a), (0o644, b), false),
            ((0o644, a), (0o640, a), true),
        ] {
            assert_eq!(is_wider(to, from), wider, "{to:?} {from:?}");
        }
    }
}
