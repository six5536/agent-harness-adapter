//! The tests of how the work of a run grows with the number of files. They count
//! the paths that the library resolves, because a time depends on the machine.

use std::{fs, os::unix::fs::symlink, path::Path};

use serde_json::json;

use crate::{
    fs::{RESOLVED, make_executable},
    harness::{InstallOptions, Scope, UninstallOptions, install, status, uninstall},
    manifest::{Manifest, ManifestTool},
    test_support::temp_dir,
};

/// Two agents whose subagents, and at the user scope also their skills, are in
/// different folders. Each has its id, its main folder, and the name of the
/// folder of subagents in the main folder.
const AGENTS: [(&str, &str, &str); 2] = [
    ("claude", ".claude", "agents"),
    ("factory", ".factory", "droids"),
];

/// Where the agents' folders are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// Each agent has its own folders, under the home directory.
    Home,
    /// Each agent's folder is a link from the project to a folder outside the
    /// repository, where the record doesn't show whose a file is.
    Outside,
}

/// What the user changes after the first install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Nothing,
    /// Changes every file of the sources.
    Updated,
    /// Edits half of the copies.
    Edited,
    /// Deletes half of the skills and of the subagents from the sources.
    Dropped,
    /// Edits half of the copies, and deletes their sources.
    DroppedAndEdited,
    /// Deletes half of the skills and of the subagents from the sources, and
    /// replaces each of their copies with a link to an equal file.
    DroppedAndLinked,
    /// Replaces each copy of a subagent with a link to an equal file.
    LinkedSubagents,
}

/// A run whose resolved paths a test counts. Every run except
/// [`Step::FirstInstall`] comes after a first install and the change.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// The first install into the home directory or the project, with no change
    /// before it.
    FirstInstall,
    Install,
    Status,
    UninstallFromOne,
    UninstallFromBoth,
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Makes a link at `from` that leads to `to`, an existing file or directory.
fn link(from: &Path, to: &Path) {
    fs::create_dir_all(from.parent().unwrap()).unwrap();
    symlink(to, from).unwrap();
}

/// The tool that installs the skills and the subagents of `root` into
/// [`AGENTS`].
fn tool(root: &Path) -> ManifestTool {
    let manifest = json!({
        "version": 1,
        "name": "growth",
        "harnesses": AGENTS.map(|(id, ..)| id),
        "skills": { "from": ".agents/skills" },
        "agents": { "from": ".agents/agents" },
    });
    let manifest = Manifest::from_json(manifest, root, "the manifest").unwrap();
    ManifestTool::new(manifest, root, root)
}

/// Writes `n` skills, each with a script, and `n` subagents, to the sources
/// under `root`. Each file contains `text`.
fn write_sources(root: &Path, n: usize, text: &str) {
    let sources = root.join(".agents");
    for k in 0..n {
        let head = |name: &str| format!("---\nname: {name}{k}\ndescription: d\n---\n{text}\n");
        write(&sources.join(format!("skills/s{k}/SKILL.md")), &head("s"));
        write(&sources.join(format!("agents/a{k}.md")), &head("a"));
        let script = sources.join(format!("skills/s{k}/run.sh"));
        write(&script, &format!("echo {text} {k}\n"));
        make_executable(&script).unwrap();
    }
}

/// Makes `change` under `root`. A change of half of the `n` skills and `n`
/// subagents affects every second one, from the first. `own` is the user's
/// folder for the files to which the new links lead.
fn make(change: Change, root: &Path, own: &Path, n: usize) {
    let is_half_edited = matches!(change, Change::Edited | Change::DroppedAndEdited);
    if change == Change::Updated {
        write_sources(root, n, "two");
    }
    let is_dropped = matches!(
        change,
        Change::Dropped | Change::DroppedAndEdited | Change::DroppedAndLinked
    );
    for k in 0..n {
        let is_in_half = k % 2 == 0;
        let skill = |name: &str| format!("skills/s{k}/{name}");
        for (rel, is_subagent) in [
            (skill("SKILL.md"), false),
            (skill("run.sh"), false),
            (format!("agents/a{k}.md"), true),
        ] {
            let links = match change {
                Change::DroppedAndLinked => is_in_half,
                Change::LinkedSubagents => is_subagent,
                _ => false,
            };
            for (_, dir, subagents) in AGENTS {
                let copy = root.join(dir).join(rel.replace("agents", subagents));
                // Factory Droid loads the project's skills from the source.
                if !copy.exists() {
                    continue;
                }
                if links && !copy.is_symlink() {
                    let file = own.join(dir).join(&rel);
                    write(&file, &fs::read_to_string(&copy).unwrap());
                    fs::remove_file(&copy).unwrap();
                    link(&copy, &file);
                }
                if is_half_edited && is_in_half {
                    write(&copy, &format!("Edited {k}\n"));
                }
            }
            if is_dropped && is_in_half {
                fs::remove_file(root.join(".agents").join(&rel)).unwrap();
            }
        }
    }
}

/// The number of paths that `step` resolves after `change`, with `n` skills and
/// `n` subagents.
fn resolved(n: usize, layout: Layout, change: Change, step: Step) -> usize {
    let dir = temp_dir("growth");
    let (root, own) = (dir.join("root"), dir.join("own"));
    write_sources(&root, n, "one");
    let scope = match layout {
        Layout::Home => Scope::User,
        Layout::Outside => Scope::Project,
    };
    if layout == Layout::Outside {
        write(&root.join(".git/HEAD"), "ref: refs/heads/main\n");
        for (id, dir, _) in AGENTS {
            fs::create_dir_all(own.join(id)).unwrap();
            link(&root.join(dir), &own.join(id));
        }
    }
    let ids = AGENTS.map(|(id, ..)| id);
    if !matches!(step, Step::FirstInstall) {
        install(&tool(&root), &InstallOptions::new(ids, scope)).unwrap();
        make(change, &root, &own, n);
    }
    let tool = tool(&root);
    let before = RESOLVED.get();
    let result = match step {
        Step::FirstInstall | Step::Install => install(&tool, &InstallOptions::new(ids, scope)),
        Step::Status => status(&tool, ids, scope),
        Step::UninstallFromOne => uninstall(&tool, &UninstallOptions::new([ids[0]], scope)),
        Step::UninstallFromBoth => uninstall(&tool, &UninstallOptions::new(ids, scope)),
    };
    let count = RESOLVED.get() - before;
    result.unwrap();
    fs::remove_dir_all(&dir).unwrap();
    count
}

/// The number of paths that a status resolves for one skill with `n` files more
/// than its `SKILL.md` and its script, after the user moved the skill's copy
/// behind a link and edited each of its files.
fn resolved_for_one_skill(n: usize) -> usize {
    let dir = temp_dir("growth-one-skill");
    let (root, own) = (dir.join("root"), dir.join("own"));
    write_sources(&root, 1, "one");
    for k in 0..n {
        write(&root.join(format!(".agents/skills/s0/f{k}.md")), "Text\n");
    }
    let ids = [AGENTS[0].0];
    install(&tool(&root), &InstallOptions::new(ids, Scope::User)).unwrap();
    let copy = root.join(".claude/skills/s0");
    fs::rename(&copy, &own).unwrap();
    link(&copy, &own);
    for file in fs::read_dir(&own).unwrap() {
        write(&file.unwrap().path(), "Edited\n");
    }
    let before = RESOLVED.get();
    let result = status(&tool(&root), ids, Scope::User).unwrap();
    let count = RESOLVED.get() - before;
    // A single warning, which gives the skill by its directory, shows that the
    // run checked that every file is behind the link.
    assert_eq!(result.warnings.len(), 1, "{:?}", result.warnings);
    fs::remove_dir_all(&dir).unwrap();
    count
}

#[test]
fn twice_the_files_need_at_most_twice_the_paths_in_one_linked_skill() {
    let [few, many] = [20, 40].map(resolved_for_one_skill);
    assert!(many <= 2 * few, "{few} paths, then {many}");
}

/// Checks that the run of each of the `cases`, in `layout`, resolves at most
/// twice as many paths for twice the number of skills and subagents.
fn check(layout: Layout, cases: &[(Change, Step)]) {
    let mut faults = Vec::new();
    for &(change, step) in cases {
        let [few, many] = [6, 12].map(|n| resolved(n, layout, change, step));
        if many > 2 * few {
            faults.push(format!(
                "{step:?} after {change:?}: {few} paths, then {many}"
            ));
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

#[test]
fn twice_the_files_need_at_most_twice_the_paths_in_an_install() {
    let cases = [
        (Change::Nothing, Step::FirstInstall),
        (Change::Nothing, Step::Install),
        (Change::Updated, Step::Install),
        (Change::Dropped, Step::Install),
    ];
    check(Layout::Home, &cases);
}

#[test]
fn twice_the_files_need_at_most_twice_the_paths_in_a_status() {
    let cases = [
        (Change::Edited, Step::Status),
        (Change::DroppedAndLinked, Step::Status),
    ];
    check(Layout::Home, &cases);
}

#[test]
fn twice_the_files_need_at_most_twice_the_paths_in_an_uninstall() {
    let cases = [
        (Change::Nothing, Step::UninstallFromOne),
        (Change::LinkedSubagents, Step::UninstallFromOne),
        (Change::DroppedAndEdited, Step::UninstallFromOne),
        (Change::DroppedAndEdited, Step::UninstallFromBoth),
    ];
    check(Layout::Home, &cases);
}

#[test]
fn twice_the_files_need_at_most_twice_the_paths_outside_the_repository() {
    let cases = [
        (Change::Nothing, Step::Install),
        (Change::Edited, Step::Status),
        (Change::Nothing, Step::UninstallFromOne),
    ];
    check(Layout::Outside, &cases);
}
