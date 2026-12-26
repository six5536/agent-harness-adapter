//! Whole-file reads and atomic writes that respect what the user set up, so
//! that a symlink stays a symlink and a file keeps its permissions. The
//! module also finds the home directory, and gives the rules for showing
//! and comparing paths on every system.

use std::{
    fs::{self, File, Metadata, OpenOptions, Permissions},
    io::{self, ErrorKind, Read as _, Write as _},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use crate::{Error, Result};

/// The most symlinks that [`place`] follows. Linux's limit is also 40.
const MAX_LINKS: usize = 40;

/// The most bytes that [`read`] reads. A file of `/proc` can be a regular file
/// and still never end in practice, such as `/proc/self/pagemap`.
const MAX_BYTES: u64 = 64 * 1024 * 1024;

static NEXT_TMP: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    /// The number of paths that [`real`] and [`place`] resolved in this thread,
    /// for the test of how the work grows with the number of files.
    pub(crate) static RESOLVED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The text of `path`, or `None` when the file is absent. A Unix system's null
/// device counts as an empty file. Any other file that isn't a regular file,
/// such as a named pipe, and a file of more than 64 MiB are errors.
// sokf-implements: KIT-15_AC-1
pub fn read_text(path: &Path) -> Result<Option<String>> {
    text_of(path, read(path))
}

/// The text of `path`, as [`read_text`] gives it, but also of a file of another
/// kind, such as the pipe of a shell's `<(…)`. Only for a file that the user or
/// the calling program chose, never for one that a repository can choose.
pub(crate) fn read_any(path: &Path) -> Result<Option<String>> {
    text_of(path, fs::read(path))
}

/// The text in `bytes`, the result of the read of `path`.
fn text_of(path: &Path, bytes: io::Result<Vec<u8>>) -> Result<Option<String>> {
    let not_text = |_| io::Error::new(ErrorKind::InvalidData, "not UTF-8 text");
    match bytes.and_then(|b| String::from_utf8(b).map_err(not_text)) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::io(path, e)),
    }
}

/// The bytes of `path`, a regular file of up to [`MAX_BYTES`] or the null
/// device. The function checks the kind of the file before it opens the file,
/// because the opening of a named pipe already waits.
// sokf-implements: KIT-15_AC-7
// sokf-implements: KIT-15_AC-8
pub(crate) fn read(path: &Path) -> io::Result<Vec<u8>> {
    let meta = fs::metadata(path)?;
    if is_null(&meta) {
        return Ok(Vec::new());
    }
    // For a directory, the read below gives the system's own error.
    if !meta.is_file() && !meta.is_dir() {
        let message = "neither a regular file nor the null device";
        return Err(io::Error::new(ErrorKind::InvalidInput, message));
    }
    read_up_to(MAX_BYTES, File::open(path)?)
}

/// The bytes of `file`, or an error when it has more than `most` bytes.
fn read_up_to(most: u64, file: impl io::Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    // One byte more shows that the file goes on.
    let read = file.take(most + 1).read_to_end(&mut bytes)?;
    if read as u64 > most {
        let message = format!("more than {most} bytes, too large for a text of a setup");
        return Err(io::Error::new(ErrorKind::FileTooLarge, message));
    }
    Ok(bytes)
}

/// Whether `meta` is that of the null device, by its device number, because a
/// sandbox can put the device at another path.
#[cfg(unix)]
fn is_null(meta: &Metadata) -> bool {
    use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
    let is_device = |m: &Metadata| m.file_type().is_char_device();
    is_device(meta)
        && fs::metadata("/dev/null")
            .is_ok_and(|null| is_device(&null) && null.rdev() == meta.rdev())
}

/// Always `false`, because the library recognises only the null device of a Unix
/// system.
#[cfg(not(unix))]
fn is_null(_: &Metadata) -> bool {
    false
}

/// The user's home directory: `HOME`, else `USERPROFILE` (Windows), skipping
/// a variable that is empty. `None` when neither is set to a value. When the
/// variable's path contains a `..`, the function gives the directory to which
/// that path leads.
// sokf-implements: KIT-15_AC-3
pub fn home_dir() -> Option<PathBuf> {
    home_from(|k| std::env::var_os(k)).map(|home| resolve_parents(&home))
}

/// Whether `a` and `b` refer to the same directory: whether they're equal,
/// or equal after each is resolved, so that a path through a symlink, such
/// as macOS's `/var` for `/private/var`, or a Windows short name matches the
/// path that it refers to.
pub fn same_dir(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (fs::canonicalize(a), fs::canonicalize(b)),
            (Ok(x), Ok(y)) if x == y
        )
}

/// `path` as an absolute path. An empty path is the working directory.
fn absolute(path: &Path) -> Option<PathBuf> {
    let is_empty = path.as_os_str().is_empty();
    std::path::absolute(if is_empty { Path::new(".") } else { path }).ok()
}

/// `path` as an absolute path, with every symbolic link and `..` resolved in
/// the longest leading part of it that exists. The rest of the path stays as
/// it is.
pub(crate) fn real(path: &Path) -> PathBuf {
    #[cfg(test)]
    RESOLVED.set(RESOLVED.get() + 1);
    let path = absolute(path).unwrap_or_else(|| path.to_path_buf());
    path.ancestors()
        .find_map(|dir| {
            let base = fs::canonicalize(dir).ok()?;
            let rest = path.strip_prefix(dir).ok()?;
            Some(if rest.as_os_str().is_empty() {
                base
            } else {
                base.join(rest)
            })
        })
        .unwrap_or_else(|| path.clone())
}

/// `path` relative to `root`, with `/` between its components on every
/// system, when `path` is under `root` and is not `root` itself. The
/// function builds the result from the path's components, so that a path
/// that mixes `\` and `/`, as `root.join("a/b")` does on Windows, still
/// gives `a/b`, and a `\` in a Unix file name stays. When the paths differ
/// only through a symlink or a Windows short name, the function compares
/// the resolved paths.
///
/// The result for a `path` with a `..` is the same whatever directory the path
/// goes through. When the path goes through `root` and then leads out of it,
/// the result starts with `../`, except on Windows, where making the path
/// absolute already resolves the `..`.
///
/// Every path relative to a root, shown to a user or stored in a file by the
/// library, comes from this function or from [`shown`], never from
/// `Path::display`.
// sokf-implements: KIT-15_AC-10
pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let abs = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let (given, root) = (abs(path), resolve_parents(&abs(root)));
    let path = resolve_parents(&given);
    let rel = path
        .strip_prefix(&root)
        .ok()
        .map(Path::to_path_buf)
        .or_else(|| {
            let mut above = given.ancestors().skip(1);
            let is_through = path != given && above.any(|dir| resolve_parents(dir) == root);
            let root = is_through.then(|| place(&root)).flatten()?;
            Some(relative_place(&simplified(&root), &path).into())
        })
        .or_else(|| {
            let (p, r) = (fs::canonicalize(&path).ok()?, fs::canonicalize(&root).ok()?);
            p.strip_prefix(r).ok().map(Path::to_path_buf)
        })?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The last name of `path`, for a caller that writes a file or a directory with
/// the name. A path without a last name, such as `/`, gives an empty text.
///
/// # Errors
///
/// [`Error::File`] when the name isn't valid UTF-8, because the paths of an
/// integration are text.
// sokf-implements: KIT-15_AC-13
pub fn utf8_name(path: &Path) -> Result<&str> {
    let name = path.file_name().unwrap_or_default();
    name.to_str().ok_or_else(|| {
        let reason = "the name is not UTF-8: rename it";
        Error::file(path.display().to_string(), reason)
    })
}

/// `path` as a user reads it: relative to `root` when [`relative`] gives such a
/// path, else the whole path in the system's form.
pub fn shown(root: &Path, path: &Path) -> String {
    relative(root, path).unwrap_or_else(|| path.display().to_string())
}

/// `place` relative to `root`, with `/` between the names on every system, and
/// with `..` for each directory to go up from `root`. Both paths have every
/// symbolic link resolved. When `place` is on another drive of Windows, gives
/// its whole path.
pub(crate) fn relative_place(root: &Path, place: &Path) -> String {
    let common = root.components().zip(place.components());
    let common = common.take_while(|(a, b)| a == b).count();
    if common == 0 {
        return place.to_string_lossy().into_owned();
    }
    let up = root.components().skip(common).map(|_| "..".to_string());
    let down = place.components().skip(common);
    let down = down.map(|c| c.as_os_str().to_string_lossy().into_owned());
    up.chain(down).collect::<Vec<_>>().join("/")
}

/// `path`, one of the user's own files, as a message shows it: with `~/` when
/// it is under the home directory `home`, or else the whole path in the
/// system's form.
pub(crate) fn shown_from_home(home: &Path, path: &Path) -> String {
    relative(home, path).map_or_else(|| path.display().to_string(), |rel| format!("~/{rel}"))
}

/// `place`, a path from [`place`](place()), as a message shows it: on one line,
/// in the form of [`shown_from_home`], but without the prefix `\\?\` that
/// Windows puts before a resolved path.
pub(crate) fn shown_whole(home: &Path, place: &Path) -> String {
    let text = one_line(&shown_from_home(home, place));
    if cfg!(windows) {
        without_prefix(&text).unwrap_or(text)
    } else {
        text
    }
}

/// `path` without the prefix `\\?\` that Windows puts before a resolved path,
/// for a program that might not accept the prefix. On every other system,
/// `path` as it is.
// sokf-implements: KIT-15_AC-5
pub fn simplified(path: &Path) -> PathBuf {
    let text = path.to_str().filter(|_| cfg!(windows));
    text.and_then(without_prefix)
        .map_or_else(|| path.to_path_buf(), PathBuf::from)
}

/// `path` with the part up to its last `..` resolved by [`place`](place()), and
/// the rest as it is, so that a link in the rest stays a link. A path without a
/// `..` doesn't change. The operating system finds nothing at `none/../a` when
/// no `none` exists, but [`write_atomic`] writes to `a`. A run resolves its
/// directories with this function before it reads anything there, so that it
/// reads the files that it writes.
// sokf-implements: KIT-15_AC-9
pub(crate) fn resolve_parents(path: &Path) -> PathBuf {
    let parts: Vec<_> = path.components().collect();
    let resolved = parts
        .iter()
        .rposition(|c| *c == Component::ParentDir)
        .and_then(|last| {
            let (up, rest) = parts.split_at(last + 1);
            let mut out = simplified(&place(&up.iter().collect::<PathBuf>())?);
            out.extend(rest);
            Some(out)
        });
    resolved.unwrap_or_else(|| path.to_path_buf())
}

/// `path` without its `..`: each `..` removes the name before it, or, when that
/// name is a link, leads to the directory above the link's target. The result
/// leads to the same [`place`](place()) as `path`. Unlike [`resolve_parents`],
/// the function resolves a link only where it is directly before a `..`, and
/// then keeps the longest start of `path` that contains the directory above the
/// link's target, so that a caller can still compare the result with the root
/// and look for links on it. A path without a `..` doesn't change, nor does one
/// with too many links before a `..`.
pub(crate) fn without_parents(path: &Path) -> PathBuf {
    if !path.components().any(|c| c == Component::ParentDir) {
        return path.to_path_buf();
    }
    let mut out = PathBuf::new();
    for part in path.components() {
        if part != Component::ParentDir {
            out.push(part);
        } else if out.file_name().is_none() && !out.has_root() {
            // A relative path that leads out of the working directory.
            out.push(part);
        } else if !out.is_symlink() {
            out.pop();
        } else {
            let Some(target) = place(&out) else {
                return path.to_path_buf();
            };
            let above = target.parent().unwrap_or(&target);
            let start = out.ancestors().skip(1).find_map(|dir| {
                let rest = above.strip_prefix(place(dir)?).ok()?;
                // `join` would add a separator to `dir` for an empty rest, and
                // `is_symlink` would then follow a link at `dir`.
                Some(dir.components().chain(rest.components()).collect())
            });
            out = start.unwrap_or_else(|| simplified(above));
        }
    }
    out
}

/// The Windows path `text` without its prefix `\\?\`, or `None` when it has
/// none.
fn without_prefix(text: &str) -> Option<String> {
    match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => Some(format!(r"\\{share}")),
        None => text.strip_prefix(r"\\?\").map(str::to_string),
    }
}

/// `text`, which contains a path, with an escape for each control character,
/// such as `\n` for a line break, for the line separator U+2028 and the
/// paragraph separator U+2029, and for each character that embeds, overrides,
/// or isolates a direction of the text. Otherwise, a path from a clone could
/// add a line to a message, change the terminal, or show the text in another
/// order.
// sokf-implements: KIT-15_AC-6
// sokf-implements: KIT-16_AC-1
pub fn one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// Adds `text` to `report` as one line, escaped by [`one_line`]. The code that
/// builds the text doesn't have to escape a path or a name in it.
pub(crate) fn push_line(report: &mut String, text: &str) {
    report.push_str(&one_line(text));
    report.push('\n');
}

fn home_from(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(var)
        .find(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Writes `contents` to `path` through a temporary file and a rename, so
/// that a reader never sees half a file, and creates the parent
/// directories. When `path` is a symlink, the function replaces the file
/// that the link points to, not the link. The new file keeps the
/// permissions of the replaced file. The name of the temporary file
/// is unique to each write, so that concurrent writers never share one.
// sokf-implements: KIT-15_AC-2
pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    replace(
        &place(path).unwrap_or_else(|| path.to_path_buf()),
        contents.as_ref(),
    )
}

/// Writes `contents` to `path` as [`write_atomic`] does, but gives the file
/// `permissions`, whatever file it replaces. On Unix, no other user can open
/// the file before it has these permissions.
// sokf-implements: KIT-15_AC-12
pub fn write_atomic_with(
    path: &Path,
    contents: impl AsRef<[u8]>,
    permissions: Permissions,
) -> Result<()> {
    let place = place(path).unwrap_or_else(|| path.to_path_buf());
    replace_with(&place, contents.as_ref(), Some(permissions))
}

/// Writes `contents` to `path` as [`write_atomic`] does, but replaces a
/// symlink at `path` itself, and leaves the link's target as it was.
pub(crate) fn replace(path: &Path, contents: &[u8]) -> Result<()> {
    let replaced = fs::symlink_metadata(path).ok().filter(Metadata::is_file);
    replace_with(path, contents, replaced.map(|meta| meta.permissions()))
}

/// Writes `contents` to `path` with `permissions`, or with the default ones,
/// and replaces a symlink at `path` itself.
pub(crate) fn replace_with(
    path: &Path,
    contents: &[u8],
    permissions: Option<Permissions>,
) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    let (tmp, file) = temporary(path, permissions.is_some())?;
    let written = fill(file, permissions, contents)
        .map_err(|e| Error::io(&tmp, e))
        .and_then(|()| fs::rename(&tmp, path).map_err(|e| Error::io(path, e)));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// Creates a temporary file beside `path`. When something with the file's name
/// already exists, the function tries the next name, because a repository can
/// contain a link with that name, which a write must not follow. When
/// `is_private` is true, only the file's owner can open the file, because
/// another user who opened it before it got its permissions could read the
/// contents later.
// sokf-implements: KIT-15_AC-2
fn temporary(path: &Path, is_private: bool) -> Result<(PathBuf, File)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    if is_private {
        make_private(&mut options);
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    loop {
        let n = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()));
        match options.open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(Error::io(&tmp, e)),
        }
    }
}

/// Makes `options` create a file that only its owner can open.
#[cfg(unix)]
fn make_private(options: &mut OpenOptions) {
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
}

#[cfg(not(unix))]
fn make_private(_: &mut OpenOptions) {}

/// Gives `file` the permissions `permissions`, if any, before it writes
/// `contents` to `file`.
fn fill(mut file: File, permissions: Option<Permissions>, contents: &[u8]) -> io::Result<()> {
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    file.write_all(contents)
}

/// Whether `path` leads to a file that its owner can execute. Git records only
/// this permission. No file is executable on Windows, which has no such
/// permission.
// sokf-implements: KIT-4_AC-13
#[cfg(unix)]
pub(crate) fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o100 != 0)
}

#[cfg(not(unix))]
pub(crate) fn is_executable(_: &Path) -> bool {
    false
}

/// Gives each user who can read the file at `path` the permission to execute
/// it, and leaves a missing file and a file that is already executable as they
/// are. The function replaces the file with one that has the same contents,
/// because only the file's owner can change its permissions.
// sokf-implements: KIT-4_AC-10
#[cfg(unix)]
pub(crate) fn make_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let Ok(meta) = fs::metadata(path) else {
        return Ok(());
    };
    if !meta.is_file() || is_executable(path) {
        return Ok(());
    }
    let mode = meta.permissions().mode();
    let contents = read(path).map_err(|e| Error::io(path, e))?;
    let permissions = Permissions::from_mode(mode | (mode & 0o444) >> 2);
    write_atomic_with(path, contents, permissions)
}

#[cfg(not(unix))]
pub(crate) fn make_executable(_: &Path) -> Result<()> {
    Ok(())
}

/// The place to which `path` leads: `path` as an absolute path with every `..`
/// and every symlink resolved, including a symlink whose target doesn't exist
/// yet. `None` when the path leads through more than 40 such symlinks, as an
/// endless chain does. An empty path is the working directory.
///
/// The operating system resolves the part of the path that exists, so a Windows
/// short name and the case of the letters there have the system's form.
// sokf-implements: KIT-15_AC-4
pub fn place(path: &Path) -> Option<PathBuf> {
    #[cfg(test)]
    RESOLVED.set(RESOLVED.get() + 1);
    let mut path = absolute(path)?;
    let mut links = 0;
    'path: loop {
        if let Ok(done) = fs::canonicalize(&path) {
            return Some(done);
        }
        let (base, rest) = path.ancestors().skip(1).find_map(|dir| {
            let base = fs::canonicalize(dir).ok()?;
            Some((base, path.strip_prefix(dir).ok()?.to_path_buf()))
        })?;
        let mut rest = rest.components();
        let Component::Normal(name) = rest.next()? else {
            // A `..` after a file.
            path = base.parent()?.join(rest.as_path());
            continue;
        };
        let mut done = base.join(name);
        if let Ok(target) = fs::read_link(&done) {
            links += 1;
            if links > MAX_LINKS {
                return None;
            }
            // A relative link is relative to the link's directory. `join`
            // keeps an absolute link as it is.
            path = base.join(target).join(rest.as_path());
            continue;
        }
        // Nothing at `done` exists, so a `..` removes the name before it. When
        // no missing name is left, the rest of the path can exist, and lead
        // through a link.
        let mut depth = 1;
        while let Some(part) = rest.next() {
            if part == Component::ParentDir {
                done.pop();
                depth -= 1;
                if depth == 0 {
                    path = done.join(rest.as_path());
                    continue 'path;
                }
            } else {
                done.push(part);
                depth += 1;
            }
        }
        return Some(done);
    }
}

/// Whether `path` leads through the symlink at `link`, directly or through
/// another symlink ([`links_on`]).
pub(crate) fn leads_through(path: &Path, link: &Path) -> bool {
    own_place(link).is_some_and(|link| links_on(path).any(|on| on == link))
}

/// The place, given by [`own_place`], of each symlink through which `path`
/// leads, directly or through another symlink. Follows at most 40 symlinks.
pub(crate) fn links_on(path: &Path) -> impl Iterator<Item = PathBuf> {
    let mut rest = Some(path.to_path_buf());
    let links = std::iter::from_fn(move || {
        let path = rest.take()?;
        let first = path.ancestors().filter(|dir| dir.is_symlink()).last()?;
        rest = follow(&path, first);
        Some(own_place(first))
    });
    links.take(MAX_LINKS).flatten()
}

/// `path` with the symlink `link` replaced by its target. `link` is `path`
/// itself or one of its ancestors. `None` when the symlink can't be read.
fn follow(path: &Path, link: &Path) -> Option<PathBuf> {
    let to = real(link.parent()?).join(fs::read_link(link).ok()?);
    let rest = path.strip_prefix(link).ok()?;
    // A join with an empty `rest` would add a separator at the end, and
    // `is_symlink` would then follow a link at `to` instead of finding it.
    Some(if rest.as_os_str().is_empty() {
        to
    } else {
        to.join(rest)
    })
}

/// The places to which the symlink at `path` leads, in order: the place of each
/// further symlink, and then the place of the file, which might not exist. Each
/// place is the one that [`own_place`] gives. Empty when no symlink is at
/// `path`, or when `path` leads through too many symlinks.
pub(crate) fn link_chain(path: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut at = path.to_path_buf();
    while let Ok(target) = fs::read_link(&at) {
        let next = at.parent().map(|dir| real(dir).join(target));
        let Some(next) = next.as_deref().and_then(own_place) else {
            return Vec::new();
        };
        if out.len() == MAX_LINKS {
            return Vec::new();
        }
        out.push(next.clone());
        at = next;
    }
    out
}

/// The place of the file or the link at `path` itself: [`place`](place()) of
/// its directory, joined with the last name of `path`. A deletion of `path`
/// deletes what is at this place, even when that is a symlink. `None` when
/// `place` gives `None` for the directory.
// sokf-implements: KIT-15_AC-4
pub fn own_place(path: &Path) -> Option<PathBuf> {
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => Some(place(dir)?.join(name)),
        _ => place(path),
    }
}

#[cfg(test)]
mod tests;
