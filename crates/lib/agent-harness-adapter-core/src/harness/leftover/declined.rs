//! What a run does with the recorded copies of a part that the user declined.
//! An install or an uninstall removes them as it removes a part that the tool
//! no longer declares. But the tool still declares the part, which shows more
//! than the record of an old version does, and another harness can still need
//! the content.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{Fate, For, Leftover, Piece, What, external_warning, is_covered, old::old_copy};
use crate::{
    fs::{one_line, read_text},
    harness::{
        Part, Profile, State,
        elsewhere::Elsewhere,
        examine::Examined,
        install::{Member, Run},
        merge::{Doc, Entry, MergeOp},
        part::Kind,
        record::{CopyKind, PartCopy, Recorded},
        state::{Found, Observed, holds, observe},
    },
    integration::Item,
};

/// An installed harness that isn't named and that needs the content of a
/// declined part of a named one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Holder {
    /// The harness's id, or its table's name for a folder not in use.
    name: String,
    /// The harness's table in the record.
    pub(super) table: String,
}

/// The entries of `ops` that `doc` has, each with its operation and its value.
pub(super) fn found_entries<'a>(
    ops: impl Iterator<Item = &'a MergeOp>,
    doc: &Doc,
) -> Vec<(&'a MergeOp, Value)> {
    ops.filter_map(|op| Some((op, doc.extract(op).ok()??)))
        .collect()
}

/// Whether `value`, from a version up to 0.7.1, is the value of the entries
/// `found`.
pub(super) fn is_value_of(value: &Recorded, found: &[(&MergeOp, Value)]) -> bool {
    let values = found.iter().map(|(_, v)| v.clone()).collect();
    holds(value, &Found::Entries(values))
}

/// The copy that the library assumes for the declined part `part` when a
/// version up to 0.7.1 recorded `value` for it. Such a version recorded one
/// value for all the entries of a merge part. So the result is `None` when the
/// file has an entry of the part, but its entries don't have that value,
/// because nothing then shows which of them the tool wrote.
pub(super) fn old_declined(run: &Run, part: &Part, value: &Recorded) -> Option<PartCopy> {
    if let Kind::External(_) = part.kind {
        return Some(PartCopy {
            kind: CopyKind::External,
            location: part.location(),
            value: value.clone(),
            entries: Vec::new(),
            places: BTreeMap::new(),
            older: BTreeSet::new(),
            wrote: BTreeMap::new(),
            found: BTreeSet::new(),
        });
    }
    let mut copy = old_copy(run, part, value)?;
    let Kind::Merge { ops, .. } = &part.kind else {
        return Some(copy);
    };
    let text = read_text(&run.cx.path(&copy.location)).ok().flatten();
    let Some(doc) = text.and_then(|t| Doc::parse(&copy.location, &t).ok()) else {
        return Some(copy);
    };
    let found = found_entries(ops.iter(), &doc);
    if found.is_empty() {
        return Some(copy);
    }
    if !is_value_of(value, &found) {
        return None;
    }
    // A reference keeps only the entry with the source.
    if !part.is_reference() {
        let entries = found.iter().map(|(op, v)| Entry::of(op).with(v));
        copy.entries = entries.collect();
    }
    Some(copy)
}

/// Whether an installed harness other than `m`, in which the user didn't decline
/// it, has the same external part as `part`. Leaves out a harness from which the
/// run uninstalls the tool.
fn is_external_elsewhere(run: &Run, m: &Member, part: &Part, whose: For) -> bool {
    let here = run
        .members
        .iter()
        .filter(|o| o.table != m.table && (whose == For::Install || !o.named))
        .flat_map(|o| o.profile.parts().iter().filter(|p| !o.declines(p.name())));
    let there = run.elsewhere.iter().flat_map(|o| {
        let parts = o.profile.iter().flat_map(Profile::parts);
        parts.filter(|p| !o.declined.iter().any(|d| d == p.name()))
    });
    here.chain(there).any(|p| p.same_content(part))
}

/// The only piece of a recorded copy of the declined external part `part` of `m`,
/// whose recorded value is `value`, and a warning when the piece stays because
/// the tool can't remove it. `whose` is the kind of run.
pub(super) fn external_piece(
    run: &Run,
    m: &Member,
    part: &Part,
    value: &Recorded,
    whose: For,
) -> (Piece, Option<String>) {
    let mut fate = match observe(&run.cx, part, &part.location(), &run.markers) {
        Ok(Observed::Absent) => Fate::Gone,
        Ok(Observed::Present(found)) if holds(value, &found) => Fate::Clean,
        Ok(Observed::Present(_)) => Fate::Changed,
        Err(_) => Fate::Unread,
    };
    if fate != Fate::Gone && is_external_elsewhere(run, m, part, whose) {
        fate = Fate::Used;
    }
    let can_go = matches!(&part.kind, Kind::External(ext) if ext.removable());
    let mut warning = None;
    if matches!(fate, Fate::Clean | Fate::Changed) && !can_go {
        fate = Fate::Held;
        warning = Some(external_warning(
            m.harness.id(),
            &part.location(),
            part.name(),
        ));
    }
    let piece = Piece {
        what: What::External,
        fate,
        found: String::new(),
        value: None,
    };
    (piece, warning)
}

/// The installed harness that isn't named, and that loads the content of `name`
/// only from `location`, where `m` has a copy of that part. `None` when every
/// other harness has the content elsewhere, or gets it there in this run.
/// `examined` are the parts of `run`.
pub(super) fn holder(
    run: &Run,
    examined: &[Examined<'_>],
    m: &Member,
    name: &str,
    location: &str,
) -> Option<Holder> {
    let item = name.parse::<Item>().ok()?;
    let needs = |e: &&Examined<'_>| {
        let other = &run.members[e.member];
        let lacks = e.state == State::Absent || !is_covered(run, examined, e);
        let mut loaded = other.reads.get(&item).into_iter().flat_map(|r| &r.always);
        e.part.name() == name
            && !other.named
            && lacks
            && loaded.any(|l| run.same_place(l, location))
    };
    let here = examined.iter().find(needs).map(|e| {
        let other = &run.members[e.member];
        Holder {
            name: other.harness.id().to_string(),
            table: other.table.clone(),
        }
    });
    here.or_else(|| {
        let part = m.profile.part(name)?;
        let needs = |there: &&Elsewhere| {
            !there.declined.iter().any(|d| d == name)
                && there.needs(&run.record, part, location).is_some()
        };
        let there = run.elsewhere.iter().find(needs)?;
        Some(Holder {
            name: there.table.clone(),
            table: there.table.clone(),
        })
    })
}

impl Leftover {
    /// Leaves, for `holder`, each piece that the run would remove.
    pub(super) fn hold(&mut self, holder: &Holder) {
        let forced = self.forced;
        let goes = |p: &&mut Piece| {
            p.fate == Fate::Clean || (forced && matches!(p.fate, Fate::Changed | Fate::Needed))
        };
        for piece in self.pieces.iter_mut().filter(goes) {
            piece.fate = Fate::Held;
            self.holder = Some(holder.clone());
        }
    }

    /// The warnings about a declined part that stays although nobody changed it:
    /// because the library can't read its file, or because another harness needs
    /// it. `uninstalls` says whether the run is an uninstall, which takes the
    /// harness of `id` out of the record.
    pub(super) fn declined_warnings(&self, id: &str, uninstalls: bool) -> Vec<String> {
        let (part, mut out) = (&self.part, Vec::new());
        for piece in self.pieces.iter().filter(|p| p.fate == Fate::Unread) {
            let at = one_line(&self.file(piece));
            // No later run finds the part after an uninstall, which takes the
            // harness out of the record.
            let remedy = if uninstalls {
                "delete the part there by hand"
            } else {
                "correct it, and run the command again"
            };
            let warning = format!(
                "{id}: the declined part {part} might still be in {at}, because the library can't read or parse it; {remedy}"
            );
            if !out.contains(&warning) {
                out.push(warning);
            }
        }
        if let Some(Holder { name, .. }) = &self.holder {
            let at = one_line(&self.copy.location);
            let remedy = if uninstalls {
                format!("the next install into {name} removes it")
            } else {
                format!("install into {name}, and then into {id} again, to remove it")
            };
            out.push(format!(
                "{id}: {at} ({part}) is left, although the part is declined, because {name} still needs it; {remedy}"
            ));
        }
        out
    }
}
