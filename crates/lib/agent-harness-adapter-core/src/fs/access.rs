//! Who can use a file that the library writes.

use std::{
    fs::{self, File, Metadata, Permissions},
    io,
    path::Path,
};

#[cfg(unix)]
use list::List;

#[cfg(unix)]
mod list;
#[cfg(target_os = "linux")]
mod system;

/// The permissions of a file, on Unix the group that has the group's
/// permissions, and on Linux the access control list.
///
/// The access [`of`](FileAccess::of) a file has all of them, so that a file
/// written with it lets nobody do more than the first file did. The access made
/// from [`Permissions`] has no group and no list. A file written with it gets
/// the group that the system gives to a new file, but no list, even in a folder
/// that gives one to each new file. No file is written with the set-user-ID or
/// the set-group-ID bit.
///
/// The library reads and writes only the POSIX lists of Linux, so a file written
/// with the access of another has no copy of that file's list on macOS, on
/// Windows, or on a file system of NFS version 4.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileAccess {
    permissions: Permissions,
    #[cfg(unix)]
    group: Option<u32>,
    /// `None` for a file whose mode alone decides who can use it.
    #[cfg(unix)]
    list: Option<List>,
}

impl From<Permissions> for FileAccess {
    fn from(permissions: Permissions) -> Self {
        Self {
            permissions,
            #[cfg(unix)]
            group: None,
            #[cfg(unix)]
            list: None,
        }
    }
}

impl FileAccess {
    /// The access of the file at `path`, or of the file to which a link there
    /// leads, or `None` when there is no such file or it isn't a regular file.
    pub fn of(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        meta.is_file().then(|| Self::with_metadata(path, &meta))
    }

    /// The access of the file at `path`, whose metadata is `meta`. `Metadata`
    /// alone isn't enough, because it doesn't have the list, and the group's
    /// permissions in it are then not what the group can do.
    #[cfg(unix)]
    pub(super) fn with_metadata(path: &Path, meta: &Metadata) -> Self {
        let mut access = Self {
            permissions: meta.permissions(),
            group: Some(std::os::unix::fs::MetadataExt::gid(meta)),
            list: None,
        };
        match system::read(path) {
            Ok(list) => access.list = list,
            // The list could keep anyone out, except the owner.
            Err(_) => access.set_mode(access.mode() & !0o077),
        }
        access
    }

    #[cfg(not(unix))]
    pub(super) fn with_metadata(_: &Path, meta: &Metadata) -> Self {
        meta.permissions().into()
    }

    /// The same access with the permission to execute the file for each user who
    /// can read it.
    #[cfg(unix)]
    pub(super) fn executable(mut self) -> Self {
        let mode = self.mode();
        self.set_mode(mode | (mode & 0o444) >> 2);
        self.list = self.list.map(List::executable);
        self
    }

    /// Gives this access to `file`, which only its owner can open until then.
    /// The group comes before the permissions, because otherwise the file's
    /// first group could open the file for a moment.
    #[cfg(unix)]
    pub(super) fn give_to(self, file: &File) -> io::Result<()> {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, fchown};
        let mut list = self.entries();
        if let Some(group) = self.group {
            // The system refuses a group to which the process doesn't belong,
            // and some file systems ignore the change without an error, so only
            // the file shows whether it has the group.
            let _ = fchown(file, None, Some(group));
            if file.metadata()?.gid() != group {
                list = list.without_group();
            }
        }
        let digits = if self.list.is_some() && system::give(file, &list) {
            list.mode()
        } else if system::remove(file) {
            list.mode_alone()
        } else {
            // The file still has a list from its folder. The group's permissions
            // are that list's mask, so without them no named user can open the
            // file.
            list.mode_alone() & !0o070
        };
        // The new file can have another owner and another group, with whose rights
        // a program must not run. The system clears these bits at a write, but
        // not at a write by the superuser.
        let rest = self.mode() & !0o6777;
        file.set_permissions(Permissions::from_mode(rest | digits))
    }

    /// Gives this access to `file`.
    #[cfg(not(unix))]
    pub(super) fn give_to(self, file: &File) -> io::Result<()> {
        file.set_permissions(self.permissions)
    }

    /// The list, or the one that gives the same permissions as the mode.
    #[cfg(unix)]
    fn entries(&self) -> List {
        let list = self.list.clone();
        list.unwrap_or_else(|| List::from_mode(self.mode()))
    }

    #[cfg(unix)]
    fn mode(&self) -> u32 {
        std::os::unix::fs::PermissionsExt::mode(&self.permissions)
    }

    #[cfg(unix)]
    fn set_mode(&mut self, mode: u32) {
        std::os::unix::fs::PermissionsExt::set_mode(&mut self.permissions, mode);
    }
}

/// Whether the file `to` has a reader, other than its owner, who can't read the
/// file `from`. The function follows each link. It always gives `false` on
/// Windows, whose files have no such permissions.
pub fn has_more_readers(to: &Path, from: &Path) -> bool {
    more_readers(to, from)
}

#[cfg(unix)]
fn more_readers(to: &Path, from: &Path) -> bool {
    // A list that the system doesn't show could let everyone read the file `to`,
    // and only the owner the file `from`.
    match (readers(to, 0o666), readers(from, 0o600)) {
        (Some(to), Some(from)) => adds_reader(&to, &from),
        _ => false,
    }
}

/// The list and the group of the file at `path`, or `None` when there is no such
/// file. A file whose list is unknown counts as one with the mode `unknown`.
#[cfg(unix)]
fn readers(path: &Path, unknown: u32) -> Option<(List, u32)> {
    use std::os::unix::fs::MetadataExt as _;
    let meta = fs::metadata(path).ok().filter(Metadata::is_file)?;
    let list = match system::read(path) {
        Ok(Some(list)) => list,
        Ok(None) => List::from_mode(meta.mode()),
        Err(_) => List::from_mode(unknown),
    };
    Some((list, meta.gid()))
}

#[cfg(not(unix))]
fn more_readers(_: &Path, _: &Path) -> bool {
    false
}

/// Whether a file with the list and the group `to` has a reader, other than its
/// owner, whom a file with the list and the group `from` doesn't let in. The
/// lists don't show who is in which group, so the function tries each named user
/// in no group and in each group, and any other user in each pair of groups. A
/// pair is enough, because one group can let a user read `to`, and one can keep
/// the user from `from`.
#[cfg(unix)]
fn adds_reader(to: &(List, u32), from: &(List, u32)) -> bool {
    let is_new = |user: Option<u32>, groups: &[u32]| {
        to.0.lets_read(user, groups, to.1) && !from.0.lets_read(user, groups, from.1)
    };
    let users: Vec<u32> = to.0.users().chain(from.0.users()).collect();
    let mut groups = vec![to.1, from.1];
    groups.extend(to.0.groups().chain(from.0.groups()));
    is_new(None, &[])
        || users.iter().any(|&user| is_new(Some(user), &[]))
        || groups.iter().any(|&a| {
            users.iter().any(|&user| is_new(Some(user), &[a]))
                || groups.iter().any(|&b| is_new(None, &[a, b]))
        })
}

/// The functions for a system other than Linux, whose lists the library doesn't
/// read.
#[cfg(all(unix, not(target_os = "linux")))]
mod system {
    use std::{fs::File, io, path::Path};

    use super::List;

    #[expect(
        clippy::unnecessary_wraps,
        reason = "the version for Linux, which has the same callers, can fail"
    )]
    pub(super) fn read(_: &Path) -> io::Result<Option<List>> {
        Ok(None)
    }

    pub(super) fn give(_: &File, _: &List) -> bool {
        false
    }

    pub(super) fn remove(_: &File) -> bool {
        true
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    use super::*;
    use crate::{
        fs::{write_atomic, write_atomic_with},
        test_support::temp_dir,
    };

    /// A group to which the process doesn't belong, so that the system refuses
    /// it, unless the superuser runs the test.
    const GROUP: u32 = 1_999_999_999;

    #[test]
    fn a_refused_group_gets_no_permission() {
        let dir = temp_dir("fs-group");
        let at = dir.join("f");
        let access = FileAccess {
            group: Some(GROUP),
            ..Permissions::from_mode(0o640).into()
        };
        write_atomic_with(&at, "x", access).unwrap();
        let meta = fs::metadata(&at).unwrap();
        let want = if meta.gid() == GROUP { 0o640 } else { 0o600 };
        assert_eq!(meta.mode() & 0o777, want);
        assert_eq!(fs::read_to_string(&at).unwrap(), "x");
        fs::remove_dir_all(&dir).unwrap();
    }

    // The write of an empty text doesn't make the system clear the bits.
    #[test]
    fn no_file_runs_with_the_rights_of_its_owner_or_its_group() {
        let dir = temp_dir("fs-set-id");
        let at = dir.join("f");
        write_atomic_with(&at, "", Permissions::from_mode(0o6755)).unwrap();
        assert_eq!(fs::metadata(&at).unwrap().mode() & 0o7777, 0o755);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_keeps_its_permissions_with_its_group() {
        let dir = temp_dir("fs-own-group");
        let at = dir.join("f");
        for mode in [0o640, 0o604, 0o664] {
            fs::write(&at, "x").unwrap();
            fs::set_permissions(&at, Permissions::from_mode(mode)).unwrap();
            let before = FileAccess::of(&at).unwrap();
            write_atomic(&at, "y").unwrap();
            assert_eq!(FileAccess::of(&at).unwrap(), before);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    // A test can't give a file to a group to which its user doesn't belong.
    #[test]
    fn another_group_has_more_readers() {
        let (a, b) = (1, 2);
        let access = |(mode, group)| (List::from_mode(mode), group);
        for (to, from, want) in [
            ((0o640, a), (0o640, a), false),
            ((0o640, a), (0o640, b), true),
            ((0o600, a), (0o640, b), false),
            ((0o640, a), (0o600, a), true),
            // Everyone can read the original.
            ((0o640, a), (0o644, b), false),
            ((0o644, a), (0o640, a), true),
        ] {
            let is_wider = adds_reader(&access(to), &access(from));
            assert_eq!(is_wider, want, "{to:?} {from:?}");
        }
    }

    #[cfg(target_os = "linux")]
    mod lists {
        use rustix::fs::{XattrFlags, setxattr};

        use super::*;
        use crate::fs::{
            access::list::{Entry, Who},
            make_executable,
        };

        /// A list with the mode 640 that lets the user `id` read the file, but
        /// not the file's group.
        fn list(id: u32) -> List {
            let entries = [
                (Who::Owner, 6),
                (Who::User(id), 4),
                (Who::Group, 0),
                (Who::Mask, 4),
                (Who::Other, 0),
            ];
            List(entries.map(|(who, bits)| Entry { who, bits }).to_vec())
        }

        fn listed(id: u32) -> FileAccess {
            FileAccess {
                list: Some(list(id)),
                ..Permissions::from_mode(0o640).into()
            }
        }

        /// A folder whose file system has lists, or `None`, with which a test
        /// has nothing to check.
        fn folder(name: &str) -> Option<std::path::PathBuf> {
            let dir = temp_dir(name);
            let at = dir.join("probe");
            fs::write(&at, "").unwrap();
            system::give(&File::open(&at).unwrap(), &list(1)).then_some(dir)
        }

        /// Makes `dir` give each new file the list of [`list`].
        fn give_default(dir: &Path) {
            let bytes = system::to_bytes(&list(1));
            let name = "system.posix_acl_default";
            setxattr(dir, name, &bytes, XattrFlags::empty()).unwrap();
        }

        /// The digits of the mode and the list of the file at `path`.
        fn now(path: &Path) -> (u32, Option<List>) {
            let access = FileAccess::of(path).unwrap();
            (access.mode() & 0o777, access.list)
        }

        #[test]
        fn a_replaced_file_keeps_its_list() {
            let Some(dir) = folder("acl-keep") else {
                return;
            };
            let at = dir.join("f");
            write_atomic_with(&at, "x", listed(1)).unwrap();
            assert_eq!(now(&at), (0o640, Some(list(1))));
            give_default(&dir);
            write_atomic(&at, "y").unwrap();
            assert_eq!(now(&at), (0o640, Some(list(1))));
            make_executable(&at).unwrap();
            assert_eq!(now(&at), (0o750, Some(list(1).executable())));
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn a_replaced_file_gets_no_list_from_its_folder() {
            let Some(dir) = folder("acl-default") else {
                return;
            };
            let at = dir.join("f");
            fs::write(&at, "x").unwrap();
            fs::set_permissions(&at, Permissions::from_mode(0o640)).unwrap();
            give_default(&dir);
            write_atomic(&at, "y").unwrap();
            assert_eq!(now(&at), (0o640, None));
            write_atomic_with(&dir.join("g"), "x", Permissions::from_mode(0o644)).unwrap();
            assert_eq!(now(&dir.join("g")), (0o644, None));
            // A file that replaces none gets what the folder gives.
            write_atomic(&dir.join("new"), "x").unwrap();
            assert!(now(&dir.join("new")).1.is_some());
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn a_list_that_keeps_someone_out_shows_a_new_reader() {
            let list = |named: &[(Who, u32)], group, other| {
                let is_user = |(who, _): &&(Who, u32)| matches!(who, Who::User(_));
                let mut all = vec![(Who::Owner, 6)];
                all.extend(named.iter().filter(is_user));
                all.push((Who::Group, group));
                all.extend(named.iter().filter(|entry| !is_user(entry)));
                all.extend([(Who::Mask, 4), (Who::Other, other)]);
                List(
                    all.into_iter()
                        .map(|(who, bits)| Entry { who, bits })
                        .collect(),
                )
            };
            let plain = |group| (List::from_mode(0o640), group);
            let without_user = || (list(&[(Who::User(7), 0)], 4, 0), 1);
            let without_group = |other| (list(&[(Who::NamedGroup(7), 0)], 4, other), 1);
            for (to, from, want) in [
                // The user can be a member of the group.
                (plain(1), without_user(), true),
                (without_user(), without_user(), false),
                ((list(&[(Who::User(7), 4)], 0, 0), 1), plain(1), true),
                // A member of both groups can read both files.
                (plain(1), without_group(0), false),
                // A member of both groups can read only the new file.
                (plain(2), without_group(4), true),
                (plain(2), (list(&[], 4, 4), 1), false),
            ] {
                assert_eq!(adds_reader(&to, &from), want, "{to:?} {from:?}");
            }
        }

        // No file has the name that the access is read from, so the list is
        // unknown, as it is after any other error of the system.
        #[test]
        fn an_unknown_list_leaves_the_file_to_its_owner() {
            let dir = temp_dir("acl-unknown");
            let at = dir.join("f");
            fs::write(&at, "x").unwrap();
            fs::set_permissions(&at, Permissions::from_mode(0o644)).unwrap();
            let meta = fs::metadata(&at).unwrap();
            let access = FileAccess::with_metadata(&dir.join("none"), &meta);
            assert_eq!(access.mode() & 0o777, 0o600);
            fs::remove_dir_all(&dir).unwrap();
        }

        // The system refuses a list with an ID that no user can have, as
        // it does for a user whom a container doesn't know.
        #[test]
        fn a_refused_list_lets_nobody_new_in() {
            let dir = temp_dir("acl-refused");
            let at = dir.join("f");
            write_atomic_with(&at, "x", listed(u32::MAX)).unwrap();
            assert_eq!(now(&at), (0o600, None));
            assert_eq!(fs::read_to_string(&at).unwrap(), "x");
            fs::remove_dir_all(&dir).unwrap();
        }

        #[test]
        fn a_list_keeps_its_users_when_the_group_is_refused() {
            let Some(dir) = folder("acl-group") else {
                return;
            };
            let at = dir.join("f");
            let mut access = listed(1);
            access.group = Some(GROUP);
            access.list.as_mut().unwrap().0[2].bits = 4;
            let before = access.list.clone().unwrap();
            write_atomic_with(&at, "x", access).unwrap();
            let is_kept = fs::metadata(&at).unwrap().gid() == GROUP;
            let want = if is_kept { before } else { list(1) };
            assert_eq!(now(&at), (0o640, Some(want)));
            fs::remove_dir_all(&dir).unwrap();
        }
    }
}
