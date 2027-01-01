//! Whether a search upwards from a starting folder can use a file that it
//! finds, or a `.git` that would end it. Another user of the machine might have
//! put a file into a folder above the user's own, such as `/tmp`. Like git since
//! CVE-2022-24765, the check compares owners.

use std::path::{Path, PathBuf};

use crate::fs::same_dir;

/// Gives the reason not to trust the file at the second path, which is
/// relative to the folder at the first path, or `None` to trust it.
pub(super) type Distrust<'a> = dyn Fn(&Path, &Path) -> Option<String> + 'a;

/// Why the library doesn't trust the file at `path`, relative to `dir`, that a
/// search upwards from `start` found in `dir`, or `None` when it trusts the
/// file. Each of these must belong to root, to the owner of `start`, to the
/// owner of `home`, or, on Linux, to the user who runs the program: `dir`, each
/// part of `path` below it, and, for each of them that is a link, each further
/// link on the way to its target, the target, and the folder that contains the
/// target.
#[cfg(unix)]
pub fn why_untrusted(start: &Path, home: Option<&Path>, dir: &Path, path: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt as _;
    let owner = |p: &Path| Some(std::fs::symlink_metadata(p).ok()?.uid());
    let user = running_user(Path::new("/proc"));
    by_owner(start, home, user, dir, path, &owner)
}

/// The id of the user who runs the program, from `proc`, the place of Linux's
/// `/proc`, or `None` when it can't be read, as on macOS. Rust's standard
/// library gives the id only as the owner of the process's folder there. The
/// kernel gives that folder to the effective user, also when the process can't
/// be dumped.
///
/// `None` also for the id that the kernel shows for each user without an id in
/// the process's user namespace, because the files of every such user seem to
/// have the same owner.
#[cfg(unix)]
fn running_user(proc: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt as _;
    let unknown = std::fs::read_to_string(proc.join("sys/kernel/overflowuid")).ok()?;
    let unknown: u32 = unknown.trim().parse().ok()?;
    let user = std::fs::metadata(proc.join("self")).ok()?.uid();
    (user != unknown).then_some(user)
}

/// Why the library doesn't trust the file at `path`, relative to `dir`, that a
/// search upwards from `start` found in `dir`, or `None` when it trusts the
/// file. Rust's standard library doesn't give a file's owner on this system, so
/// the check refuses only a file in the root folder of a drive or a network
/// share, in which any user can put a file, and only when `start` is another
/// folder.
#[cfg(not(unix))]
pub fn why_untrusted(
    start: &Path,
    _home: Option<&Path>,
    dir: &Path,
    _path: &Path,
) -> Option<String> {
    by_place(start, dir)
}

/// Why the file at `path`, relative to `dir`, can't make `dir` the project
/// whose files a run from `start` changes, or `None` when it can. The library
/// must trust the file ([`why_untrusted`]), and must trust it in a search from
/// `dir` too. The owner of `start` therefore counts only if `dir` also belongs
/// to them, as on a container's volume on which every file belongs to one
/// unknown user. Otherwise, the owner of a project in the user's folder could
/// make that folder the project, and so make a run change the user's files
/// there.
pub(super) fn why_not_project(
    start: &Path,
    home: Option<&Path>,
    dir: &Path,
    path: &Path,
) -> Option<String> {
    from_both(start, dir, &|start| why_untrusted(start, home, dir, path))
}

/// The first reason that `distrust` gives for the start of a search: `start`,
/// and then `dir`.
fn from_both(
    start: &Path,
    dir: &Path,
    distrust: &dyn Fn(&Path) -> Option<String>,
) -> Option<String> {
    distrust(start).or_else(|| distrust(dir))
}

/// [`why_untrusted`] on a system that gives a file's owner. `user` is the user
/// who runs the program, when known. For a link, `owner` gives the owner of the
/// link itself, not of its target.
#[cfg(unix)]
fn by_owner(
    start: &Path,
    home: Option<&Path>,
    user: Option<u32>,
    dir: &Path,
    path: &Path,
    owner: &dyn Fn(&Path) -> Option<u32>,
) -> Option<String> {
    const ROOT: u32 = 0;
    let of_folder = |d: &Path| owner(&std::fs::canonicalize(or_here(d)).ok()?);
    let trusted = [Some(ROOT), of_folder(start), home.and_then(of_folder), user];
    let nor_user = user.map_or("", |_| ", nor the user who runs the command");
    let mut part = dir.to_path_buf();
    let mut parts = vec![or_here(dir).to_path_buf()];
    for name in path.components() {
        part.push(name);
        parts.push(part.clone());
    }
    parts
        .iter()
        .flat_map(|part| std::iter::once(part.clone()).chain(behind(part)))
        .find_map(|p| match owner(&p) {
            Some(uid) if trusted.contains(&Some(uid)) => None,
            Some(uid) => Some(format!(
                "{} belongs to the user {uid}, who is neither root, nor the owner of {}, nor the owner of the home directory{nor_user}",
                p.display(),
                or_here(start).display(),
            )),
            None => Some(format!("the owner of {} can't be read", p.display())),
        })
}

/// The paths that decide where `path` leads when it is a link: each further link
/// on the way, including one in the middle of a link's target, the folder that
/// contains the final target, and that target. Empty when `path` isn't a link.
#[cfg(unix)]
fn behind(path: &Path) -> Vec<PathBuf> {
    /// The most links that Linux follows in one path.
    const LINKS: usize = 40;
    let mut passed = Vec::new();
    let mut at = path.to_path_buf();
    // The parts of the targets that are still to follow, the next one last.
    let mut rest: Vec<PathBuf> = Vec::new();
    loop {
        if passed.len() <= LINKS
            && let Ok(target) = std::fs::read_link(&at)
        {
            passed.push(at.clone());
            // A relative target starts in the link's folder, and an absolute
            // one replaces the whole path at the next `push`.
            at.pop();
            rest.extend(target.components().rev().map(|c| c.as_os_str().into()));
        }
        let Some(part) = rest.pop() else { break };
        at.push(part);
    }
    if !passed.is_empty() {
        let place = std::fs::canonicalize(path).unwrap_or(at);
        passed.extend(place.parent().map(Path::to_path_buf));
        passed.push(place);
        // The first link is `path` itself.
        passed.remove(0);
    }
    passed
}

/// [`why_untrusted`] on a system whose files' owners the standard library
/// doesn't give. The check resolves `dir` first, because a drive can lead to a
/// folder of another drive, as one made with `subst` does.
#[cfg(any(not(unix), test))]
fn by_place(start: &Path, dir: &Path) -> Option<String> {
    let dir = or_here(dir);
    let place = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    (place.parent().is_none() && !same_dir(or_here(start), dir)).then(|| {
        format!(
            "{} is the root folder of a drive or a network share, in which any user of the computer can put a file",
            crate::fs::simplified(dir).display()
        )
    })
}

/// `dir`, or `.` for the empty path, which is the last ancestor of a relative
/// path and means the working directory, but which no file operation accepts.
fn or_here(dir: &Path) -> &Path {
    if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    }
}

/// The folders of a search upwards: `start` and each folder above it, below
/// `home`.
pub(super) fn below_home<'a>(
    start: &'a Path,
    home: Option<&'a Path>,
) -> impl Iterator<Item = &'a Path> {
    start
        .ancestors()
        .take_while(move |d| home.is_none_or(|h| !same_dir(d, h)))
}

/// The top of the git repository that contains `start`: the nearest folder
/// from `start` upwards, below `home`, with a `.git` that the library trusts
/// ([`why_untrusted`]). `None` when there is none.
pub fn repository(start: &Path, home: Option<&Path>) -> Option<PathBuf> {
    repository_by(start, home, &|dir, path| {
        why_untrusted(start, home, dir, path)
    })
}

/// The [`repository`] that contains `start`, as the project whose files a run
/// changes. `None` also when the owner of `start` put the repository's `.git`
/// into another user's folder, because the run could then change that user's
/// files.
pub fn project_repository(start: &Path, home: Option<&Path>) -> Option<PathBuf> {
    repository(start, home)
        .filter(|top| why_not_project(start, home, top, Path::new(".git")).is_none())
}

/// [`repository`], with `distrust` as the check. The search passes over a
/// `.git` that isn't trusted, because another user could otherwise turn a
/// shared folder into a repository.
pub(super) fn repository_by(
    start: &Path,
    home: Option<&Path>,
    distrust: &Distrust,
) -> Option<PathBuf> {
    let git = Path::new(".git");
    below_home(start, home)
        .find(|d| d.join(git).exists() && distrust(d, git).is_none())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aha-trust-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::canonicalize(d).unwrap()
    }

    #[cfg(unix)]
    const ME: u32 = 1000;
    #[cfg(unix)]
    const OTHER: u32 = 1001;
    #[cfg(unix)]
    const FILE: &str = ".agents/hooks.json";

    /// [`check_as`] for an unknown user.
    #[cfg(unix)]
    fn check(dir: &Path, start: &str, owners: &[(&str, u32)]) -> Option<String> {
        check_as(None, dir, start, owners)
    }

    /// The check of `FILE` in `dir/shared` for a search by `user` from `start`
    /// with the home directory `dir/home`. `owners` gives the owner of each path
    /// in `dir` that doesn't belong to `ME`.
    #[cfg(unix)]
    fn check_as(
        user: Option<u32>,
        dir: &Path,
        start: &str,
        owners: &[(&str, u32)],
    ) -> Option<String> {
        let owner = |p: &Path| {
            fs::symlink_metadata(p).ok()?;
            let owned = owners.iter().find(|(path, _)| p == dir.join(path));
            Some(owned.map_or(ME, |(_, uid)| *uid))
        };
        let (start, home) = (dir.join(start), dir.join("home"));
        by_owner(
            &start,
            Some(&home),
            user,
            &dir.join("shared"),
            Path::new(FILE),
            &owner,
        )
    }

    #[cfg(unix)]
    #[test]
    fn a_file_is_trusted_only_when_each_part_has_a_trusted_owner() {
        let dir = tmp("owners");
        for folder in ["home", "shared/.agents", "shared/work"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        fs::write(dir.join("shared").join(FILE), "{}").unwrap();
        let (shared, agents, file) = ("shared", "shared/.agents", "shared/.agents/hooks.json");
        // Each case gives the owners, and the part that isn't trusted.
        let everything = |uid| {
            let paths = ["home", shared, "shared/work", agents, file];
            paths.map(|path| (path, uid)).to_vec()
        };
        for (owners, refused) in [
            (vec![], None),
            // The user's own file in a folder of root, such as `/tmp`, and a
            // file of root.
            (vec![(shared, 0)], None),
            (vec![(shared, 0), (agents, 0), (file, 0)], None),
            // A volume on which every file has one owner, whoever it is.
            (everything(OTHER), None),
            // A home directory of root, as in a container.
            (vec![("home", 0)], None),
            // The start belongs to root, and the home directory to the user.
            (vec![("shared/work", 0)], None),
            // The other user planted `.agents`, or only the file, or owns the
            // folder that contains the user's own `.agents`.
            (
                vec![(shared, 0), (agents, OTHER), (file, OTHER)],
                Some(agents),
            ),
            (vec![(file, OTHER)], Some(file)),
            (vec![(shared, OTHER)], Some(shared)),
        ] {
            let why = check(&dir, "shared/work", &owners);
            let path = |part| dir.join(part).display().to_string();
            match refused {
                None => assert_eq!(why, None, "{owners:?}"),
                Some(part) => {
                    let start = format!("{} belongs to the user 1001,", path(part));
                    assert!(why.unwrap().starts_with(&start), "{owners:?}");
                }
            }
        }
        // Without a home directory, the owner of the start still decides.
        let owner = |_: &Path| Some(ME);
        let shared = dir.join(shared);
        for home in [None, Some(dir.join("none"))] {
            let start = shared.join("work");
            let why = by_owner(
                &start,
                home.as_deref(),
                None,
                &shared,
                Path::new(FILE),
                &owner,
            );
            assert_eq!(why, None);
        }
        // A file whose owner can't be read isn't trusted.
        let why = by_owner(
            &shared,
            None,
            None,
            &shared,
            Path::new("none"),
            &|p: &Path| fs::symlink_metadata(p).ok().map(|_| ME),
        );
        assert!(why.is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_running_users_files_are_trusted_whoever_owns_the_folders() {
        let dir = tmp("user");
        for folder in ["home", "shared/.agents"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        fs::write(dir.join("shared").join(FILE), "{}").unwrap();
        // As in a container that runs with an arbitrary user id.
        let of_root = [("home", 0), ("shared", 0)];
        assert_eq!(check_as(Some(ME), &dir, "shared", &of_root), None);
        let why = check_as(None, &dir, "shared", &of_root).unwrap();
        assert!(why.ends_with("the home directory"), "{why}");
        // Another user's file in the same folder isn't trusted.
        let planted = [of_root.as_slice(), &[("shared/.agents", OTHER)]].concat();
        let why = check_as(Some(ME), &dir, "shared", &planted).unwrap();
        assert!(why.ends_with("nor the user who runs the command"), "{why}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_running_user_is_the_owner_of_the_process() {
        use std::os::unix::fs::MetadataExt as _;

        let dir = tmp("proc");
        let me = fs::metadata(&dir).unwrap().uid();
        fs::create_dir_all(dir.join("self")).unwrap();
        fs::create_dir_all(dir.join("sys/kernel")).unwrap();
        assert_eq!(running_user(&dir), None);
        // The id of a user whom the process's namespace doesn't know.
        fs::write(dir.join("sys/kernel/overflowuid"), format!("{me}\n")).unwrap();
        assert_eq!(running_user(&dir), None);
        let other = me.wrapping_add(1);
        fs::write(dir.join("sys/kernel/overflowuid"), format!("{other}\n")).unwrap();
        assert_eq!(running_user(&dir), Some(me));
        #[cfg(target_os = "linux")]
        assert!(running_user(Path::new("/proc")).is_none_or(|user| user == me));
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_projects_owner_makes_only_their_own_folder_the_project() {
        let dir = tmp("project");
        for folder in ["home", "shared/.agents", "shared/work"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        fs::write(dir.join("shared").join(FILE), "{}").unwrap();
        let (shared, work) = ("shared", "shared/work");
        let (agents, file) = ("shared/.agents", "shared/.agents/hooks.json");
        // Each case gives the owners, and whether the file counts for a search,
        // and for the choice of the project.
        for (owners, searched, project) in [
            (vec![], true, true),
            // The user's own file above another user's project.
            (vec![(work, OTHER)], true, true),
            // A volume on which every file has one owner.
            (
                [shared, work, agents, file]
                    .map(|path| (path, OTHER))
                    .to_vec(),
                true,
                true,
            ),
            // The project's owner planted `.agents` in a folder of the user or
            // of root.
            (
                vec![(work, OTHER), (agents, OTHER), (file, OTHER)],
                true,
                false,
            ),
            (
                vec![(shared, 0), (work, OTHER), (agents, OTHER)],
                true,
                false,
            ),
            // The user works in their own folder of another user's project.
            (vec![(shared, OTHER), (agents, OTHER)], false, false),
        ] {
            let check = |start: &str| check(&dir, start, &owners);
            assert_eq!(check(work).is_none(), searched, "{owners:?}");
            let why = from_both(&dir.join(work), &dir.join(shared), &|start| {
                check(start.strip_prefix(&dir).unwrap().to_str().unwrap())
            });
            assert_eq!(why.is_none(), project, "{owners:?}: {why:?}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_and_each_place_to_which_it_leads_need_a_trusted_owner() {
        use std::os::unix::fs::symlink;

        let dir = tmp("links");
        for folder in ["home", "shared/work", "mine/.agents"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
        }
        fs::write(dir.join("mine").join(FILE), "{}").unwrap();
        // `shared/.agents` leads to `hop`, and `hop` to the user's own folder.
        symlink("../hop", dir.join("shared/.agents")).unwrap();
        symlink("mine/.agents/", dir.join("hop")).unwrap();
        let check = |owners: &[(&str, u32)]| check(&dir, "shared/work", owners);
        assert_eq!(check(&[]), None);
        // `mine` is the folder that contains the final target.
        for path in ["shared/.agents", "shared/../hop", "mine/.agents", "mine"] {
            let why = check(&[(path, OTHER)]).unwrap();
            assert!(why.contains("belongs to the user 1001"), "{path}: {why}");
        }
        // Another user's link in the middle of a target decides where the target
        // leads.
        fs::create_dir_all(dir.join("team")).unwrap();
        symlink(dir.join("mine"), dir.join("team/current")).unwrap();
        fs::remove_file(dir.join("shared/.agents")).unwrap();
        symlink(dir.join("team/current/.agents"), dir.join("shared/.agents")).unwrap();
        assert_eq!(check(&[]), None);
        let why = check(&[("team/current", OTHER)]).unwrap();
        assert!(
            why.contains("team/current belongs to the user 1001"),
            "{why}"
        );
        // A loop of links ends.
        symlink("loop", dir.join("loop")).unwrap();
        assert!(behind(&dir.join("loop")).len() < 50);
        fs::remove_dir_all(dir).unwrap();
    }

    // This test uses the files' real owners. It also starts from a relative
    // path, whose last ancestor is the empty path.
    #[test]
    fn the_users_own_files_are_trusted() {
        let dir = tmp("own");
        fs::create_dir_all(dir.join(".agents")).unwrap();
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join(".agents/hooks.json"), "{}").unwrap();
        let path = Path::new(".agents/hooks.json");
        assert_eq!(why_untrusted(&dir.join("src"), None, &dir, path), None);
        // The tests run in the crate's folder.
        for start in ["src", "."] {
            let why = why_untrusted(
                Path::new(start),
                None,
                Path::new(""),
                Path::new("Cargo.toml"),
            );
            assert_eq!(why, None, "{start}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_root_folder_of_a_drive_is_trusted_only_as_the_start() {
        let dir = tmp("drive");
        let root = dir.ancestors().last().unwrap();
        let why = by_place(&dir, root).unwrap();
        assert!(why.contains("the root folder of a drive"), "{why}");
        assert_eq!(by_place(root, root), None);
        assert_eq!(by_place(&dir.join("x"), &dir), None);
        assert_eq!(by_place(Path::new("."), Path::new("")), None);
        #[cfg(not(unix))]
        assert!(why_untrusted(&dir, None, root, Path::new(".git")).is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_untrusted_git_is_passed_over() {
        let dir = tmp("git");
        let start = dir.join("shared/work/src");
        fs::create_dir_all(&start).unwrap();
        fs::create_dir_all(dir.join("shared/.git")).unwrap();
        fs::create_dir_all(dir.join(".git")).unwrap();
        let shared = dir.join("shared");
        assert_eq!(repository(&start, None), Some(shared.clone()));
        let planted = |d: &Path, path: &Path| {
            assert_eq!(path, Path::new(".git"));
            (*d == *shared).then(|| "planted".to_string())
        };
        assert_eq!(repository_by(&start, None, &planted), Some(dir.clone()));
        assert_eq!(repository_by(&start, Some(&dir), &planted), None);
        fs::remove_dir_all(dir).unwrap();
    }
}
