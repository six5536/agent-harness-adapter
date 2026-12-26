//! The tool to which a harness integration belongs: its name, its
//! integration, the harnesses that it supports, and where it keeps its
//! files.

use std::{fmt, path::PathBuf, str::FromStr, sync::Arc};

use serde::Serialize;

use crate::{
    Error, Result,
    fs::resolve_parents,
    harness::{DeclinedStore, Harness},
    integration::Integration,
};

// sokf:begin scope
/// Where a harness integration is installed.
// sokf-implements: KIT-21_AC-1
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Scope {
    /// The project: files beside the project's own files.
    #[default]
    Project,
    /// The user: files under the home directory, in each harness's
    /// configuration directory.
    User,
    /// The project's local files that git ignores, such as
    /// `.claude/settings.local.json`, under the project's root.
    Local,
}
// sokf:end scope

impl Scope {
    /// The scope's name, as `--scope` takes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Project => "project",
            Scope::User => "user",
            Scope::Local => "local",
        }
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Scope {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "project" => Ok(Scope::Project),
            "user" => Ok(Scope::User),
            "local" => Ok(Scope::Local),
            other => Err(Error::UnknownScope {
                name: other.to_string(),
            }),
        }
    }
}

/// Whether `name` is valid as a tool's name: ASCII letters, digits, `-`,
/// `_`, and `.`, but not only dots, because the name gives the directory
/// `.<name>` of the tool's record.
pub(crate) fn is_tool_name(name: &str) -> bool {
    !name.is_empty()
        && !name.chars().all(|c| c == '.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

// sokf:begin tool
/// A CLI that plugs into agent harnesses. [`install`](crate::harness::install)
/// and [`status`](crate::harness::status) are generic over it.
// sokf-implements: KIT-1_AC-1
pub trait Tool {
    /// The tool's name, such as `mytool`, which its harness markers contain:
    /// `<!-- mytool:harness -->` and `<!-- /mytool:harness -->`, with the
    /// opening marker `<!-- mytool:harness last -->` when the integration's
    /// blocks come last ([`BlockOrder::Last`](crate::BlockOrder::Last)).
    fn name(&self) -> &str;

    /// The harnesses that the tool supports, in the order that the tool
    /// prefers. Of several harnesses that share a location, the earliest
    /// writes it. [`harness::builtin()`](crate::harness::builtin) gives all
    /// the library's harnesses.
    fn harnesses(&self) -> Vec<Arc<dyn Harness>>;

    /// What the tool installs at `scope`.
    fn integration(&self, scope: Scope) -> Integration;

    /// The directory against which the parts' relative paths resolve: the
    /// project directory at the project and local scopes, or the home
    /// directory at the user scope.
    fn root(&self, scope: Scope) -> Result<PathBuf>;

    /// The path of the record file at `scope`.
    fn record_path(&self, scope: Scope) -> Result<PathBuf>;

    /// The store of the declined parts at `scope`.
    fn declined_store(&self, scope: Scope) -> Result<Box<dyn DeclinedStore + '_>>;

    /// The record file's first line.
    fn record_header(&self) -> String {
        format!("# Written by {} harness install. Do not edit.", self.name())
    }
}
// sokf:end tool

/// The root from [`Tool::root`], as a run uses it: for a path with a `..`, the
/// directory to which the path leads.
// sokf-implements: KIT-15_AC-9
pub(crate) fn root_of<T: Tool + ?Sized>(tool: &T, scope: Scope) -> Result<PathBuf> {
    tool.root(scope).map(|root| resolve_parents(&root))
}

/// The path from [`Tool::record_path`], with a `..` resolved as in [`root_of`].
// sokf-implements: KIT-15_AC-9
pub(crate) fn record_of<T: Tool + ?Sized>(tool: &T, scope: Scope) -> Result<PathBuf> {
    tool.record_path(scope).map(|path| resolve_parents(&path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_parse_and_print() {
        for s in [Scope::Project, Scope::User, Scope::Local] {
            assert_eq!(s.as_str().parse::<Scope>().unwrap(), s);
            assert_eq!(s.to_string(), s.as_str());
        }
        assert_eq!(
            "global".parse::<Scope>().unwrap_err().to_string(),
            "no scope named `global`"
        );
        assert_eq!(serde_json::to_string(&Scope::User).unwrap(), "\"user\"");
        assert_eq!(Scope::default(), Scope::Project);
    }
}
