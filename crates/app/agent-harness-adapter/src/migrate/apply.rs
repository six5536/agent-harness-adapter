//! The writes and the removals of a planned migration, and the backup before
//! them.

use std::{
    fs,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use agent_harness_adapter_core::{
    Scope,
    fs::{self as kit_fs, FileAccess},
};

use super::{
    Content, Plan, claude_dir, kit_fs_error, permissions::permissions, read, read_content,
};
use crate::error::{Error, Result};

/// Writes the plan: the new files, then the removals. At user scope, first
/// copies every file that the plan changes or removes to the backup directory,
/// `.agents/backup-<UTC time>/` of the home directory, and returns that
/// directory's path. The copy of a removed link whose target is a directory or
/// doesn't exist is a file that contains the target's path. When Claude Code's
/// folder is outside the home directory, the copies of its files go under
/// `moved/` in the backup directory. The copy of any other file outside the home
/// directory, which a source in the config can be, goes under `outside/`, at the
/// file's whole path. A moved file and a copy in the backup get the permissions,
/// the group, and on Linux the access control list of the original, through
/// `write_atomic_with`.
pub fn apply(plan: &Plan, scope: Scope, root: &Path) -> Result<Option<PathBuf>> {
    let backup = if scope == Scope::User {
        let dir = root.join(".agents").join(format!("backup-{}", utc_now()));
        let claude = claude_dir(scope, root)?;
        for path in plan.touched() {
            let to = if let Some(rel) = under(root, path) {
                dir.join(rel)
            } else if let Some(rel) = under(&claude, path) {
                dir.join("moved").join(rel)
            } else {
                dir.join("outside").join(whole(path)?)
            };
            // The migration deletes nothing behind a link to a directory, and a
            // link without a target leads to no text, so the copy contains the
            // path in the link. It isn't a link itself, because Windows lets
            // only some users create one.
            let is_moved = plan.moved.iter().any(|p| p == path);
            match fs::read_link(path) {
                Ok(target) if is_moved && !path.is_file() => {
                    kit_fs::write_atomic(&to, format!("{}\n", target.display()))?;
                }
                _ => match read_content(path)? {
                    Some(Content::Text(text)) => write(&to, text, permissions(path))?,
                    Some(Content::Bytes(bytes)) => write(&to, bytes, permissions(path))?,
                    None => {}
                },
            }
        }
        Some(dir)
    } else {
        None
    };
    // These files come before the texts, because the next run compares only the
    // visible files of a skill. If one of these writes failed after the texts,
    // that run would find the skill complete, and leave the hidden file behind.
    for (path, bytes) in &plan.bytes {
        write(path, bytes, plan.permissions.get(path).cloned())?;
    }
    for (path, text) in &plan.writes {
        if let Some(text) = text
            && read(path)?.as_ref() != Some(text)
        {
            write(path, text, plan.permissions.get(path).cloned())?;
        }
    }
    let emptied = plan.writes.iter().filter(|(_, text)| text.is_none());
    for path in emptied.map(|(p, _)| p).chain(&plan.moved) {
        // The metadata of a link exists even if its target doesn't.
        if let Ok(meta) = path.symlink_metadata() {
            remove(path, meta.is_symlink()).map_err(|e| kit_fs_error(path, e))?;
        }
    }
    for dir in &plan.dirs {
        // Only directories the moves emptied.
        let _ = remove_empty(dir);
    }
    Ok(backup)
}

/// Writes `contents` to the file at `path`, with `permissions` if they are given.
/// No other user can open a private file at any moment of the write.
fn write(path: &Path, contents: impl AsRef<[u8]>, permissions: Option<FileAccess>) -> Result<()> {
    match permissions {
        Some(p) => kit_fs::write_atomic_with(path, contents, p)?,
        None => kit_fs::write_atomic(path, contents)?,
    }
    Ok(())
}

/// `path` relative to `base`, without following a link at `path` itself, or
/// `None` when it isn't under `base`.
fn under(base: &Path, path: &Path) -> Option<PathBuf> {
    let (dir, name) = (path.parent()?, path.file_name()?);
    if kit_fs::same_dir(base, dir) {
        return Some(name.into());
    }
    // A path that goes through `base` and out of it starts with a `..`.
    let dir = PathBuf::from(kit_fs::relative(base, dir)?);
    (!dir.starts_with("..")).then(|| dir.join(name))
}

/// The whole path of the file `path` as a relative path, in which the drive of
/// Windows is a directory such as `C`.
fn whole(path: &Path) -> Result<PathBuf> {
    let place = kit_fs::own_place(path)
        .ok_or_else(|| Error::Usage(format!("no place to back up {}", path.display())))?;
    let parts = kit_fs::simplified(&place);
    let parts = parts.components().filter_map(|part| match part {
        Component::Normal(name) => Some(name.to_owned()),
        Component::Prefix(drive) => {
            let drive = drive.as_os_str().to_string_lossy();
            let names = drive.split(|c: char| !c.is_alphanumeric());
            Some(
                names
                    .filter(|n| !n.is_empty())
                    .collect::<Vec<_>>()
                    .join("-")
                    .into(),
            )
        }
        _ => None,
    });
    Ok(parts.collect())
}

/// Removes the file at `path`, or the link there when `is_link` is true.
/// Windows removes a link to a directory only as a directory.
fn remove(path: &Path, is_link: bool) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if is_link => fs::remove_dir(path).map_err(|_| e),
        done => done,
    }
}

/// Removes `dir` and the directories in it, when they contain nothing else.
/// The function follows no link, because the directory behind a link isn't
/// part of what moved.
fn remove_empty(dir: &Path) -> std::io::Result<()> {
    if !fs::symlink_metadata(dir)?.is_dir() {
        return Ok(());
    }
    for e in fs::read_dir(dir)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            remove_empty(&e.path())?;
        }
    }
    fs::remove_dir(dir)
}

/// The time now in UTC as `YYYYMMDDTHHMMSSZ`.
pub(super) fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    #[expect(
        clippy::cast_possible_wrap,
        reason = "`u64::MAX / 86_400` days is far below `i64::MAX`"
    )]
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}
