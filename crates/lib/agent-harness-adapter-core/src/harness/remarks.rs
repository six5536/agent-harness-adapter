//! The remarks of each harness after an install or in a status: the notes and
//! the warnings that depend on what the files contain.

use super::{PartResult, install::Run, planning::existing_text, write::Plan};
use crate::integration::Item;

// sokf:begin remarks
/// What a harness tells the user about its files after an install or in a
/// status ([`Harness::remarks`](crate::harness::Harness::remarks)).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Remarks {
    /// What the user might want to know, such as a rule that keeps an allowed
    /// command from taking effect. A status leaves these notes out.
    pub notes: Vec<String>,
    /// What the user should correct after an install, such as a rule that
    /// undoes a denied command. A status leaves these warnings out.
    pub warnings: Vec<String>,
    /// What the user should know even when someone else ran the install, such as
    /// a teammate who committed the files. An install and a status give these
    /// warnings.
    pub status_warnings: Vec<String>,
}
// sokf:end remarks

impl Run {
    /// The remarks of the member `i`, from `parts`, the results of the members'
    /// parts, and from the files as `plan` leaves them.
    fn remarks(&self, i: usize, plan: &Plan, parts: &[(usize, PartResult)]) -> Remarks {
        let own: Vec<PartResult> = parts
            .iter()
            .filter(|(j, _)| *j == i)
            .map(|(_, p)| p.clone())
            .collect();
        let member = &self.members[i];
        let cx = self.context(member);
        let after = |rel: &str| existing_text(plan, &cx.path(rel)).ok().flatten();
        member.harness.remarks(&cx, &self.integration, &own, &after)
    }

    /// The `status_warnings` in the remarks of each named harness, for a status.
    /// The harness takes them from `parts`, the results of the members' parts,
    /// and from the files as they are.
    // sokf-implements: KIT-20_AC-8
    pub(super) fn status_warnings(&self, parts: &[(usize, PartResult)]) -> Vec<String> {
        let named = (0..self.members.len()).filter(|i| self.members[*i].named);
        named
            .flat_map(|i| self.remarks(i, &Plan::default(), parts).status_warnings)
            .collect()
    }

    /// Adds the remarks of each named harness to the run. The harness takes
    /// them from `parts`, the results of the members' parts, and from the files
    /// as `plan` leaves them. With `only_written`, a harness gives its remarks
    /// only when the plan writes the permissions that the harness reads.
    // sokf-implements: KIT-20_AC-6
    // sokf-implements: KIT-20_AC-7
    pub(super) fn add_remarks(
        &mut self,
        plan: &Plan,
        parts: &[(usize, PartResult)],
        only_written: bool,
    ) {
        let is_permissions = |p: &PartResult| p.part == Item::Permissions.as_str();
        let written: Vec<&str> = parts
            .iter()
            .filter(|(_, p)| is_permissions(p) && p.wrote())
            .map(|(_, p)| p.path.as_str())
            .collect();
        for i in 0..self.members.len() {
            let has_written = |(j, p): &(usize, PartResult)| {
                *j == i
                    && is_permissions(p)
                    && written.iter().any(|at| self.same_place(at, &p.path))
            };
            if !self.members[i].named || (only_written && !parts.iter().any(has_written)) {
                continue;
            }
            let remarks = self.remarks(i, plan, parts);
            self.members[i].remarks = remarks.notes;
            self.warnings.extend(remarks.warnings);
            self.warnings.extend(remarks.status_warnings);
        }
    }
}
