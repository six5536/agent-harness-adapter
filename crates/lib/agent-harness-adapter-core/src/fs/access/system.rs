//! The access control lists of Linux, which keeps the list of a file in an
//! extended attribute. A folder's default list is in another attribute, which
//! the library neither reads nor changes.

use std::{
    fs::File,
    io::{self, ErrorKind},
    path::Path,
};

use rustix::{
    buffer::spare_capacity,
    fs::{XattrFlags, fgetxattr, fremovexattr, fsetxattr, getxattr},
    io::Errno,
};

use super::list::{Entry, List, Who};

const NAME: &str = "system.posix_acl_access";

/// The number at the start of the attribute, the only version of its format.
const VERSION: u32 = 2;

/// The ID in an entry for no named user and no named group.
const NO_ID: u32 = u32::MAX;

/// The most bytes that Linux lets an attribute have.
const MAX_BYTES: usize = 64 * 1024;

/// The list of the file at `path`, or `None` when the file or its file system
/// has none.
pub(super) fn read(path: &Path) -> io::Result<Option<List>> {
    let mut bytes = Vec::with_capacity(MAX_BYTES);
    let done = getxattr(path, NAME, spare_capacity(&mut bytes));
    found(done.map(|_| bytes))
}

/// Gives `file` the list `list`, and returns whether the file has it. The system
/// refuses every list in a file system without lists, and a list with a user who
/// doesn't exist in the user namespace of a container. A file system could ignore
/// a list without an error, so only the file shows whether it has the list.
pub(super) fn give(file: &File, list: &List) -> bool {
    fsetxattr(file, NAME, &to_bytes(list), XattrFlags::empty()).is_ok()
        && read_open(file).is_ok_and(|now| now.as_ref() == Some(list))
}

/// Removes the list of `file`, which a new file gets from its folder, and
/// returns whether the file has none.
pub(super) fn remove(file: &File) -> bool {
    // A file without a list can also be an error.
    let _ = fremovexattr(file, NAME);
    matches!(read_open(file), Ok(None))
}

fn read_open(file: &File) -> io::Result<Option<List>> {
    let mut bytes = Vec::with_capacity(MAX_BYTES);
    let done = fgetxattr(file, NAME, spare_capacity(&mut bytes));
    found(done.map(|_| bytes))
}

/// The list in `bytes`, the result of a read of the attribute.
fn found(bytes: rustix::io::Result<Vec<u8>>) -> io::Result<Option<List>> {
    match bytes {
        Ok(bytes) => match from_bytes(&bytes) {
            Some(list) => Ok(Some(list)),
            None => Err(ErrorKind::InvalidData.into()),
        },
        // The file has no list, the file system has no POSIX lists, or the system
        // has no extended attributes. An NFSv4 file system keeps its own lists in
        // another attribute, `system.nfs4_acl`, which every file there has, so
        // that attribute doesn't show whether someone set a list.
        Err(Errno::NODATA | Errno::OPNOTSUPP | Errno::NOSYS) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn from_bytes(bytes: &[u8]) -> Option<List> {
    let (version, rest) = bytes.split_first_chunk()?;
    let (entries, rest) = rest.as_chunks::<8>();
    if u32::from_le_bytes(*version) != VERSION || !rest.is_empty() {
        return None;
    }
    let entries = entries.iter().map(|&[t0, t1, b0, b1, id @ ..]| {
        let id = u32::from_le_bytes(id);
        let who = match u16::from_le_bytes([t0, t1]) {
            0x01 => Who::Owner,
            0x02 => Who::User(id),
            0x04 => Who::Group,
            0x08 => Who::NamedGroup(id),
            0x10 => Who::Mask,
            0x20 => Who::Other,
            _ => return None,
        };
        let bits = u16::from_le_bytes([b0, b1]).into();
        Some(Entry { who, bits })
    });
    entries.collect::<Option<_>>().map(List)
}

pub(super) fn to_bytes(list: &List) -> Vec<u8> {
    let mut bytes = VERSION.to_le_bytes().to_vec();
    for entry in &list.0 {
        let (tag, id) = match entry.who {
            Who::Owner => (0x01u16, NO_ID),
            Who::User(id) => (0x02, id),
            Who::Group => (0x04, NO_ID),
            Who::NamedGroup(id) => (0x08, id),
            Who::Mask => (0x10, NO_ID),
            Who::Other => (0x20, NO_ID),
        };
        bytes.extend(tag.to_le_bytes());
        // The permissions are one digit of a mode, so the low half has them.
        bytes.extend(&entry.bits.to_le_bytes()[..2]);
        bytes.extend(id.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_survives_its_bytes() {
        let whos = [
            Who::Owner,
            Who::User(7),
            Who::Group,
            Who::NamedGroup(8),
            Who::Mask,
            Who::Other,
        ];
        let entries = (1..).zip(whos).map(|(bits, who)| Entry { who, bits });
        let list = List(entries.collect());
        let bytes = to_bytes(&list);
        assert_eq!(from_bytes(&bytes), Some(list));
        assert_eq!(from_bytes(&bytes[..bytes.len() - 1]), None);
        assert_eq!(from_bytes(&[3, 0, 0, 0]), None);
        let unknown = [2, 0, 0, 0, 3, 0, 4, 0, 0, 0, 0, 0];
        assert!(found(Ok(unknown.to_vec())).is_err());
    }

    // `/proc` has no lists.
    #[test]
    fn a_file_system_without_lists_has_no_list_to_read() {
        assert_eq!(read(Path::new("/proc/version")).unwrap(), None);
    }
}
