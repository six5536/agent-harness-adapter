//! The commands that turn parts of a setup off and on: each checks the names,
//! writes the file of the declined parts, and then installs, because an install
//! reads the declined parts from the file.

use super::{Change, Setup, is_all};
use crate::{
    Error, Result, fs,
    harness::{
        Access, DeclinedStore as _, Force, InstallResult, PartNames, PartResult, Role, Scope,
        State, TomlDeclined, Tool as _, names_of,
    },
    manifest::list,
};

/// What [`Setup::disable`] or [`Setup::enable`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Toggled {
    /// The parts whose setting the run changed in the file of the declined
    /// parts, each as a pair of a harness and a part's name. Empty when the file
    /// already had each setting.
    pub changed: Vec<(String, String)>,
    /// The result of the install into the harnesses of the call that are
    /// installed and have one of the parts. Its warnings also say which harnesses aren't installed, and
    /// which have no part of a name.
    pub result: InstallResult,
}

impl Setup {
    /// Declines each part of `parts` in `harnesses`, or, when `harnesses` is
    /// empty or contains `all`, in every installed harness that has the part,
    /// and then installs into the installed ones of these harnesses, which
    /// removes the parts. In a harness that isn't installed, only the file of the
    /// declined parts changes. The run changes neither the config nor any other
    /// harness.
    ///
    /// # Errors
    ///
    /// A harness that the tool doesn't have, a part that no harness of the call
    /// has, a file of the declined parts that is also the manifest or a record,
    /// or that is outside the limit of a project's config, and a call for every
    /// installed harness when there is none are refused before any write. An error
    /// of the install that follows the write of the file is in
    /// [`Error::Unfinished`], and the file keeps the change, which the next
    /// install applies.
    pub fn disable(&mut self, harnesses: &[String], parts: &[String]) -> Result<Toggled> {
        self.toggle(harnesses, parts, true)
    }

    /// Takes each part of `parts` off the declined parts of `harnesses`, which
    /// mean the same as for [`disable`](Setup::disable), and installs the parts.
    /// A name that is no part, such as a misspelt one, is also taken off, which
    /// by itself needs no install.
    ///
    /// # Errors
    ///
    /// As for [`disable`](Setup::disable).
    pub fn enable(&mut self, harnesses: &[String], parts: &[String]) -> Result<Toggled> {
        self.toggle(harnesses, parts, false)
    }

    /// [`disable`](Setup::disable) when `declines` is true, else
    /// [`enable`](Setup::enable).
    fn toggle(
        &mut self,
        harnesses: &[String],
        parts: &[String],
        declines: bool,
    ) -> Result<Toggled> {
        let recorded = self.recorded()?;
        let all = is_all(harnesses);
        let ids = if all {
            recorded.ids()
        } else {
            self.listed(harnesses)?
        };
        if ids.is_empty() {
            return Err(Error::Refused(format!(
                "no harness is installed at {} scope: name one with `--harness`",
                self.scope
            )));
        }
        let names = names_of(&self.tool, &ids, self.scope)?;
        let parts = list::with(Vec::new(), parts);
        let has = |n: &PartNames, part: &String| {
            n.parts.contains(part) || (!declines && n.declined.contains(part))
        };
        if let Some(part) = parts.iter().find(|p| !names.iter().any(|n| has(n, p))) {
            return Err(unknown(part, &names, declines));
        }

        let store = self.tool.declined(self.scope)?;
        let (mut changed, mut lists) = (Vec::new(), Vec::new());
        let (mut install, mut warnings) = (Vec::new(), Vec::new());
        for n in &names {
            let (own, other): (Vec<&String>, Vec<&String>) = parts.iter().partition(|p| has(n, p));
            if !all {
                warnings.extend(other.into_iter().map(|part| {
                    format!(
                        "{}: has no part `{part}`, so nothing changes for it there",
                        n.harness
                    )
                }));
            }
            if own.is_empty() {
                continue;
            }
            let changes = own.iter().filter(|p| n.declined.contains(p) != declines);
            let changes: Vec<&String> = changes.copied().collect();
            if !changes.is_empty() {
                let mut declined = n.declined.clone();
                declined.retain(|d| !changes.contains(&d));
                if declines {
                    declined = list::with(declined, changes.iter().copied());
                }
                lists.push((n.harness.clone(), declined));
            }
            changed.extend(changes.into_iter().map(|p| (n.harness.clone(), p.clone())));
            if recorded.has(&n.harness) {
                // No file of the harness depends on a name that is no part.
                if own.iter().any(|p| n.parts.contains(p)) {
                    install.push(n.harness.clone());
                }
            } else {
                warnings.push(format!(
                    "{}: isn't installed at {} scope, so the run leaves its files as they are",
                    n.harness, self.scope
                ));
            }
        }

        if !lists.is_empty() {
            self.check_own_file(&store)?;
            if let Some(bounds) = &self.bounds {
                bounds.admit(store.path(), Access::Content, Role::Declined)?;
            }
            self.changed |= store.set(&lists)?;
        }
        if install.is_empty() {
            // An install into no harness examines every installed one, and would
            // fail for a file that has nothing to do with this call.
            self.changed = false;
            let result = InstallResult {
                scope: self.scope,
                root: self.tool.root(self.scope)?,
                harnesses: Vec::new(),
                warnings,
                missing: Vec::new(),
                list: None,
                not_listed: Vec::new(),
                not_installed: Vec::new(),
                left_changed: false,
            };
            return Ok(Toggled { changed, result });
        }
        let change = Change {
            install,
            warnings,
            ..Change::default()
        };
        let mut result = self.install(&change, &Force::None).map_err(|e| match e {
            e @ Error::Unfinished(_) => e,
            // The file says what the user asked for, whatever stopped the install.
            e if !lists.is_empty() => Error::Unfinished(Box::new(e)),
            e => e,
        })?;
        if declines {
            let others = recorded.ids().into_iter().filter(|id| !ids.contains(id));
            let released = self.released(others, &parts, &store);
            result.warnings.extend(released.map_err(Error::unfinished)?);
        }
        Ok(Toggled { changed, result })
    }

    /// The warnings about the copies of `parts` that an install into a harness of
    /// `others` would remove, because that harness declined the part earlier. A
    /// harness of the call can have shared such a copy and needed it until now.
    fn released(
        &self,
        others: impl Iterator<Item = String>,
        parts: &[String],
        store: &TomlDeclined,
    ) -> Result<Vec<String>> {
        let mut ids = Vec::new();
        for id in others {
            if store.declined(&id)?.iter().any(|d| parts.contains(d)) {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for h in self.status_of(&ids)?.harnesses {
            let declined = store.declined(&h.harness)?;
            let is_left = |p: &&PartResult| {
                p.state == State::Stale && parts.contains(&p.part) && declined.contains(&p.part)
            };
            out.extend(h.parts.iter().filter(is_left).map(|p| {
                format!(
                    "{id}: {} ({}) is still there, although the part is declined; install into {id} to remove it",
                    fs::one_line(&p.path),
                    p.part,
                    id = h.harness
                )
            }));
        }
        Ok(out)
    }

    /// Refuses the file of `store` when it is also the manifest or a record,
    /// because the manifest refuses the table of a harness, and the next install
    /// replaces the record.
    fn check_own_file(&self, store: &TomlDeclined) -> Result<()> {
        let own = fs::place(store.path());
        let config = self.config().map(|found| found.path.clone());
        let manifest = config.or_else(|| self.tool.manifest().file.clone());
        let mut others = vec![(manifest, "manifest")];
        // The project and the local scope have one root, and can have one file of
        // declined parts, but each has its own record.
        for scope in [Scope::Project, Scope::User, Scope::Local] {
            others.push((Some(self.tool.record_path(scope)?), "record"));
        }
        for (path, what) in others {
            if own.is_some() && path.and_then(|p| fs::place(&p)) == own {
                return Err(Error::Refused(format!(
                    "{}: the file is also the tool's {what}, so it can't list the declined parts: give another file as `declined` in the manifest",
                    fs::one_line(&store.location())
                )));
            }
        }
        Ok(())
    }

    /// [`known`](Setup::known), whose refusal of an unknown id lists the ids of
    /// the scope.
    fn listed(&self, ids: &[String]) -> Result<Vec<String>> {
        self.known(ids).map_err(|e| match e {
            Error::UnknownHarness { harness } => {
                let all = self.tool.harnesses();
                let all = all.iter().filter(|h| h.scopes().contains(&self.scope));
                let all: Vec<&str> = all.map(|h| h.id()).collect();
                Error::Refused(format!(
                    "no harness named `{harness}`; the harnesses are {}",
                    all.join(", ")
                ))
            }
            e => e,
        })
    }
}

/// The refusal of `part`, which no harness of `names` has. Where the run enables
/// parts, a declined name that is no part is valid too.
fn unknown(part: &str, names: &[PartNames], declines: bool) -> Error {
    let ids: Vec<&str> = names.iter().map(|n| n.harness.as_str()).collect();
    let mut valid = Vec::new();
    for n in names {
        valid = list::with(valid, &n.parts);
        if !declines {
            valid = list::with(valid, &n.declined);
        }
    }
    let valid = if valid.is_empty() {
        "the setup has no part there".to_string()
    } else {
        format!("the parts are {}", valid.join(", "))
    };
    Error::Refused(format!(
        "no part named `{part}` in {}; {valid}",
        ids.join(", ")
    ))
}
