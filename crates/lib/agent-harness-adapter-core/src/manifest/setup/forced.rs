//! What a forced uninstall of a setup would remove, and what a forced install
//! would leave, so that a caller can recommend `--force` only where it does
//! something.

use super::{Change, Setup};
use crate::{
    Result,
    harness::{Action, Force, State, check_install, check_uninstall},
};

impl Setup {
    /// Each harness of `harnesses` from which a forced uninstall for that
    /// harness alone would remove a part. Writes nothing.
    ///
    /// # Errors
    ///
    /// As for [`plan_uninstall`](Setup::plan_uninstall), and each refusal of
    /// the uninstall.
    // sokf-implements: KIT-22_AC-29
    pub fn removable(&self, harnesses: &[String]) -> Result<Vec<String>> {
        let mut removable = Vec::new();
        // The result of an uninstall from several harnesses gives the removal of
        // a part that they share for only one of them.
        for id in harnesses {
            let change = self.plan_uninstall(std::slice::from_ref(id))?;
            let options = self.uninstall_options(&change, true);
            let result = check_uninstall(&self.tool_for(&change), &options)?;
            let mut own = result.harnesses.iter().filter(|h| h.harness == *id);
            if own.any(|h| h.parts.iter().any(|p| p.action == Some(Action::Removed))) {
                removable.push(id.clone());
            }
        }
        Ok(removable)
    }

    /// The edited parts that the [`install`](Setup::install) of `change`, from
    /// [`plan_install`](Setup::plan_install), would leave as they are, even with
    /// [`Force::All`]. For a change with named harnesses, `Force::All` forces
    /// only the parts of those harnesses, so the result also contains the edited
    /// parts of the others. Each pair is a harness and a part's name. Writes
    /// nothing.
    ///
    /// # Errors
    ///
    /// Each refusal of the install.
    // sokf-implements: KIT-4_AC-17
    pub fn unforceable(&self, change: &Change) -> Result<Vec<(String, String)>> {
        let mut options = self.options(change, &Force::All);
        options.without.clone_from(&change.remove);
        let result = check_install(&self.tool_for(change), &options)?;
        let parts = result.harnesses.iter().flat_map(|h| {
            let left = h.parts.iter();
            left.filter(|p| p.state == State::Edited && p.action.is_none())
                .map(|p| (h.harness.clone(), p.part.clone()))
        });
        Ok(parts.collect())
    }
}
