//! The names of the parts of a harness, with which a tool checks a name that a
//! user gives before it changes a file.

use crate::{
    Result,
    harness::{InstallOptions, Part, Scope, Tool, install::run},
};

/// The names of the parts of one harness, and those that the user declined for
/// it, which can include a name that is no part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PartNames {
    /// The harness's id.
    pub(crate) harness: String,
    pub(crate) parts: Vec<String>,
    pub(crate) declined: Vec<String>,
}

/// The names of the parts that `tool` has in the harness `harness` at `scope`,
/// such as `hooks`, in the order of a report. They include the parts that the
/// user declined, and leave out each item that the tool doesn't declare or that
/// the harness doesn't support. The harness doesn't have to be installed. Writes
/// nothing.
///
/// # Errors
///
/// [`Error::UnknownHarness`](crate::Error::UnknownHarness) or
/// [`Error::UnsupportedScope`](crate::Error::UnsupportedScope) for `harness`,
/// and each error of reading the record or the declined parts.
pub fn part_names<T: Tool + ?Sized>(tool: &T, harness: &str, scope: Scope) -> Result<Vec<String>> {
    let names = names_of(tool, &[harness.to_string()], scope)?;
    Ok(names.into_iter().flat_map(|n| n.parts).collect())
}

/// The names for each harness of `harnesses`, in the tool's order. The errors
/// are those of [`part_names`].
pub(crate) fn names_of<T: Tool + ?Sized>(
    tool: &T,
    harnesses: &[String],
    scope: Scope,
) -> Result<Vec<PartNames>> {
    let mut options = InstallOptions::new(harnesses.iter().cloned(), scope);
    // The names don't depend on the other harnesses, and a settings file of one
    // of those that doesn't parse would fail the run.
    let others = tool.harnesses();
    let others = others.iter().map(|h| h.id().to_string());
    options.without = others.filter(|id| !harnesses.contains(id)).collect();
    let run = run(tool, &options)?;
    let named = run.members.into_iter().filter(|m| m.named);
    let names = named.map(|m| PartNames {
        harness: m.harness.id().to_string(),
        parts: m
            .profile
            .parts()
            .iter()
            .map(Part::name)
            .map(str::to_string)
            .collect(),
        declined: m.refused,
    });
    Ok(names.collect())
}
