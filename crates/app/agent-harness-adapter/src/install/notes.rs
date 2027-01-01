//! The notes on standard error after an `install`, an `uninstall`, or a
//! `status` whose output is text.
//!
//! A note recommends `--force` only when a forced run would change something, or
//! when the library can't tell, because a command that changes nothing would
//! contradict the library's warnings. The notes ask the library for a plan of the
//! forced run, because only such a plan applies every rule for what stays.

use std::{fmt::Write as _, io::Write};

use agent_harness_adapter_core::{
    InstallResult, State,
    harness::find,
    manifest::{Asked, Change, Setup},
};

use super::{Common, same_setup};
use crate::error::{Result, say};

/// Writes the notes about the edited parts that the run left as found: those
/// for the harnesses that `change` removes, and those for the others. `forced`
/// says whether the run is a forced uninstall. Such a run leaves only what no
/// uninstall removes, so the notes for the harnesses removed don't apply.
pub(super) fn edited(
    common: &Common,
    result: &InstallResult,
    setup: &Setup,
    change: &Change,
    forced: bool,
    err: &mut impl Write,
) -> Result<()> {
    let edited = result.harnesses.iter().flat_map(|h| {
        let parts = h.parts.iter();
        parts
            .filter(|p| p.state == State::Edited && p.action.is_none())
            .map(|p| (h.harness.clone(), p.part.clone()))
    });
    let (removed, rest): (Vec<_>, Vec<_>) = edited.partition(|(id, _)| change.remove.contains(id));
    if !rest.is_empty() {
        // An install without `--harness` might not reach every harness in the
        // result of a status. If the library returns an error, the command in
        // the note reports it.
        let reached = match setup.plan_install(Asked::Plain) {
            Ok(next) => Some(next.unwrap_or_default().install),
            Err(_) => None,
        };
        let (near, far): (Vec<_>, Vec<_>) = rest
            .into_iter()
            .partition(|(id, _)| reached.as_ref().is_none_or(|ids| ids.contains(id)));
        left_alone(common, setup, &near, false, err)?;
        left_alone(common, setup, &far, true, err)?;
    }
    if !removed.is_empty() && !forced {
        let mut ids: Vec<String> = removed.into_iter().map(|(id, _)| id).collect();
        ids.dedup();
        uninstalled(common, setup, ids, err)?;
    }
    Ok(())
}

/// Writes the note about `parts`, the edited parts that the run left in
/// harnesses from which it didn't remove the setup. Each pair is a harness and
/// a part's name. `named` says whether the commands need `--harness`, because
/// an install without it doesn't reach these harnesses.
fn left_alone(
    common: &Common,
    setup: &Setup,
    parts: &[(String, String)],
    named: bool,
    err: &mut impl Write,
) -> Result<()> {
    if parts.is_empty() {
        return Ok(());
    }
    let mut ids: Vec<String> = parts.iter().map(|(id, _)| id.clone()).collect();
    ids.dedup();
    let (mut options, mut of, mut adds) = (
        same_setup(common, common.scope),
        String::new(),
        String::new(),
    );
    if named {
        let _ = write!(options, " --harness {}", ids.join(","));
        of = format!(" of {}", ids.join(" and "));
        if setup.list().is_some() {
            adds = format!(", and adds {} to the list", ids.join(" and "));
        }
    }
    let asked = if named {
        Asked::Named(&ids)
    } else {
        Asked::Plain
    };
    // The run has succeeded, so an error here only means that the note can't be
    // exact.
    let next = setup.plan_install(asked).ok().flatten();
    let left = next.and_then(|change| setup.unforceable(&change).ok());
    let left = left.unwrap_or_default();
    let count = parts.iter().filter(|part| left.contains(part)).count();
    let overwrites =
        format!("`agent-harness-adapter install{options} --force <part>` overwrites one");
    let force = if count == parts.len() {
        "an install with --force leaves them too, as a warning says".to_string()
    } else if count > 0 {
        format!("{overwrites}, except where a warning says that nothing is written{adds}")
    } else {
        format!("{overwrites}{adds}")
    };
    say(
        err,
        &format!(
            "note: parts marked edited{of} were changed by hand and left alone; `agent-harness-adapter diff{options}` shows how, and {force}"
        ),
    )?;
    Ok(())
}

/// Writes the notes about the edited parts of `ids`, the harnesses from which
/// the run removed the setup without `--force`.
fn uninstalled(
    common: &Common,
    setup: &Setup,
    ids: Vec<String>,
    err: &mut impl Write,
) -> Result<()> {
    // If the library can't tell, the command in the note reports the error.
    let removable = setup.removable(&ids).unwrap_or_else(|_| ids.clone());
    let (removable, left): (Vec<String>, Vec<String>) =
        ids.into_iter().partition(|id| removable.contains(id));
    let start = "were changed by hand and left alone";
    if !removable.is_empty() {
        say(
            err,
            &format!(
                "note: parts marked edited of {} {start}; `agent-harness-adapter uninstall{} --harness {} --force` removes what the tool wrote in them, except what another agent uses, what is in your own source, or what a warning says is left{}",
                removable.join(" and "),
                same_setup(common, common.scope),
                removable.join(","),
                unlists(setup, &removable)
            ),
        )?;
    }
    if !left.is_empty() {
        say(
            err,
            &format!(
                "note: parts marked edited of {} {start}; an uninstall with --force leaves them too, because another agent uses them, they are in your own source, or a warning says so",
                left.join(" and ")
            ),
        )?;
    }
    Ok(())
}

/// A run for every harness of the record.
#[derive(Clone, Copy)]
pub(super) enum Whole {
    Status,
    Uninstall { forced: bool },
}

/// Whether a run with the harnesses `harnesses` of `--harness` is for every
/// harness of the record, and the record has none.
pub(super) fn has_no_record(setup: &Setup, harnesses: &[String]) -> Result<bool> {
    let is_whole = harnesses.is_empty() || harnesses.iter().any(|h| h == "all");
    Ok(is_whole && !setup.is_installed()?)
}

/// Writes the note about a record without a harness.
pub(super) fn no_record(
    common: &Common,
    setup: &Setup,
    run: Whole,
    err: &mut impl Write,
) -> Result<()> {
    let options = same_setup(common, common.scope);
    let mut known = setup.list().unwrap_or_default().to_vec();
    known.retain(|id| find(id).is_some());
    let ids = if known.is_empty() {
        "<ids>".to_string()
    } else {
        known.join(",")
    };
    match run {
        Whole::Status => say(
            err,
            &format!(
                "note: the record lists no agent; `agent-harness-adapter status{options} --harness {ids}` shows what an agent's files have of the setup"
            ),
        )?,
        Whole::Uninstall { forced } => say(
            err,
            &format!(
                "note: nothing was removed, because the record lists no agent; if an agent's files still have the setup, `agent-harness-adapter uninstall{options} --harness {ids}{}` removes what the tool wrote in them, except what a warning or a note says is left{}",
                if forced { " --force" } else { "" },
                unlists(setup, &known)
            ),
        )?,
    }
    Ok(())
}

/// What an uninstall from `ids` changes in the config's list, for the end of a
/// note. An uninstall without `--harness` keeps the list.
fn unlists(setup: &Setup, ids: &[String]) -> String {
    let list = setup.list().unwrap_or_default();
    let listed: Vec<&str> = ids
        .iter()
        .filter(|id| list.contains(id))
        .map(String::as_str)
        .collect();
    if listed.is_empty() {
        String::new()
    } else {
        format!(", and takes {} off the list", listed.join(" and "))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use agent_harness_adapter_core::{Force, Scope};

    use super::*;

    // Somebody breaks a settings file between the run and its note.
    #[test]
    fn a_note_recommends_the_command_when_the_library_cannot_tell() {
        let name = format!("aha-notes-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let (home, project) = (dir.join("home"), dir.join("home/p"));
        fs::create_dir_all(project.join(".git")).unwrap();
        fs::create_dir_all(project.join(".agents")).unwrap();
        let config = "version = 1\nname = \"p\"\nharnesses = [\"claude\"]\ninstructions = \"Use it.\\n\"\n\n[[hooks]]\nevent = \"stop\"\nrun = \"x\"\n";
        let file = project.join(".agents/agent-harness-adapter.toml");
        fs::write(file, config).unwrap();
        let mut setup = Setup::find(Scope::Project, None, &project, &home)
            .unwrap()
            .unwrap();
        let change = setup.plan_install(Asked::Plain).unwrap().unwrap();
        setup.install(&change, &Force::None).unwrap();
        let text = project.join("CLAUDE.md");
        let edited_text = fs::read_to_string(&text).unwrap().replace("Use", "Mine");
        fs::write(&text, edited_text).unwrap();
        let change = setup.plan_uninstall(&["claude".into()]).unwrap();
        let result = setup.uninstall(&change, false).unwrap();
        fs::create_dir_all(project.join(".claude")).unwrap();
        fs::write(project.join(".claude/settings.json"), "{").unwrap();
        assert!(setup.removable(&["claude".into()]).is_err());
        let common = Common {
            manifest: None,
            scope: Scope::Project,
            root: None,
            json: false,
        };
        let mut err = Vec::new();
        edited(&common, &result, &setup, &change, false, &mut err).unwrap();
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("uninstall --harness claude --force`"), "{err}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
