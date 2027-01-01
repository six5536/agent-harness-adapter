//! The options of an install: the harnesses, the scope, and the parts that
//! the install writes whatever their state.

use std::{collections::HashMap, path::PathBuf};

use crate::{
    fs::FileAccess,
    harness::{Bounds, Scope},
};

/// The permissions, the group, and on Linux the access control list that a file
/// gets if a run creates it, by the file's place after every link is resolved.
/// Any other new file gets the default ones.
pub(crate) type FilePermissions = HashMap<PathBuf, FileAccess>;

/// The parts written by `install` whatever their state (`--force`), except the
/// MCP servers in the object from which the library reads them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Force {
    /// No part: an edited part is left as found.
    #[default]
    None,
    /// Every part that isn't declined (`--force all`).
    All,
    /// The parts listed (`--force <part>`).
    Parts(Vec<String>),
}

impl Force {
    /// The parts of `--force <part>`: an `all` among `parts` forces every
    /// part that isn't declined, and an empty list forces none.
    pub fn parts<I: IntoIterator<Item = S>, S: Into<String>>(parts: I) -> Self {
        let parts: Vec<String> = parts.into_iter().map(Into::into).collect();
        if parts.iter().any(|p| p == "all") {
            Force::All
        } else if parts.is_empty() {
            Force::None
        } else {
            Force::Parts(parts)
        }
    }

    /// Whether the part `name` is forced.
    pub fn covers(&self, name: &str) -> bool {
        match self {
            Force::None => false,
            Force::All => true,
            Force::Parts(parts) => parts.iter().any(|p| p == name),
        }
    }
}

/// The options of [`install`](super::install()), built with [`InstallOptions::new`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct InstallOptions {
    /// The harness ids, such as `claude`.
    pub harnesses: Vec<String>,
    /// The scope (`--scope`).
    pub scope: Scope,
    /// The parts written whatever their state (`--force`), as [`Force`] says.
    pub force: Force,
    /// The harnesses whose parts `force` applies to, or `None` for every
    /// harness of `harnesses`.
    pub forced_for: Option<Vec<String>>,
    /// The harnesses that the run leaves out although the record has them,
    /// because an uninstall takes the tool out of them, or because the run only
    /// finds the names of the parts of others.
    pub(crate) without: Vec<String>,
    /// Whether a harness gives its remarks ([`Remarks`](super::Remarks)) only
    /// when the install writes the permissions that the harness reads.
    pub(crate) quiet: bool,
    /// The limit of a setup from a project's config.
    pub(crate) bounds: Option<Bounds>,
    /// The permissions of the files that the install creates.
    pub(crate) permissions: FilePermissions,
}

impl InstallOptions {
    /// The options to install `harnesses` at `scope`, with the declined
    /// parts from the store and no forced part.
    pub fn new<I: IntoIterator<Item = S>, S: Into<String>>(harnesses: I, scope: Scope) -> Self {
        InstallOptions {
            harnesses: harnesses.into_iter().map(Into::into).collect(),
            scope,
            force: Force::None,
            forced_for: None,
            without: Vec::new(),
            quiet: false,
            bounds: None,
            permissions: FilePermissions::new(),
        }
    }

    /// Limits the forced parts to those used by `harnesses`, which are among
    /// the harnesses of the install. A part that another harness writes for
    /// one of them, because the two share its location, is forced there.
    #[must_use]
    pub fn force_only_for<I: IntoIterator<Item = S>, S: Into<String>>(
        mut self,
        harnesses: I,
    ) -> Self {
        self.forced_for = Some(harnesses.into_iter().map(Into::into).collect());
        self
    }

    /// Whether the options force the part `part` of the harness `harness`.
    pub(super) fn forces(&self, harness: &str, part: &str) -> bool {
        self.force.covers(part)
            && self
                .forced_for
                .as_ref()
                .is_none_or(|ids| ids.iter().any(|id| id == harness))
    }

    /// `--force` with no part: when `force` is `true`, every part that isn't
    /// declined, else none.
    #[must_use]
    pub fn force(mut self, force: bool) -> Self {
        self.force = if force { Force::All } else { Force::None };
        self
    }

    /// `--force <part>`: forces `parts`, as [`Force::parts`] reads them.
    #[must_use]
    pub fn force_parts<I: IntoIterator<Item = S>, S: Into<String>>(mut self, parts: I) -> Self {
        self.force = Force::parts(parts);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_build() {
        let o = InstallOptions::new(["claude", "codex"], Scope::User).force(true);
        assert_eq!(o.harnesses, ["claude", "codex"]);
        assert_eq!(o.scope, Scope::User);
        assert_eq!(o.force, Force::All);
        assert_eq!(o.clone().force(false).force, Force::None);
        let p = o.clone().force_parts(["skills", "hooks"]);
        assert_eq!(p.force, Force::Parts(vec!["skills".into(), "hooks".into()]));
        assert!(p.force.covers("hooks") && !p.force.covers("mcp"));
        assert_eq!(o.clone().force_parts(["skills", "all"]).force, Force::All);
        assert_eq!(o.force_parts(Vec::<String>::new()).force, Force::None);
        assert_eq!(
            InstallOptions::new(["c"], Scope::Project).force,
            Force::None
        );
    }

    #[test]
    fn a_forced_part_can_be_limited_to_some_harnesses() {
        let o = InstallOptions::new(["claude", "codex"], Scope::Project).force_parts(["hooks"]);
        assert!(o.forces("claude", "hooks") && o.forces("codex", "hooks"));
        let o = o.force_only_for(["codex"]);
        assert!(!o.forces("claude", "hooks") && o.forces("codex", "hooks"));
        assert!(!o.forces("codex", "mcp"));
    }
}
