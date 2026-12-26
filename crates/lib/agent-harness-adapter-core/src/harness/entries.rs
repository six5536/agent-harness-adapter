//! The examination of a merge part, one entry at a time: the part's state,
//! from a comparison of each entry with the record, the operations that an
//! install writes and those that an uninstall removes, and the entries to
//! record.

use std::{borrow::Cow, collections::BTreeSet};

use crate::{
    Result,
    harness::{
        State,
        meaning::Unusable,
        merge::{
            Doc, Entry, MergeOp, Op,
            rule::{Change, Effect, In, Rule, allowed_patterns, change},
        },
        record::{CopyKind, PartCopy, Recorded},
        state::{Found, Observed, differs, state},
    },
};

/// What the record says of a part at its place.
#[derive(Debug, Clone)]
pub(super) struct Vouching {
    /// The value recorded for the part.
    pub(super) value: Recorded,
    /// The copy recorded with its place and entries, or `None` when a
    /// version up to 0.7.1 wrote the record.
    pub(super) copy: Option<PartCopy>,
}

impl Vouching {
    /// The recorded entries of a merge part, or `None` when a version up to
    /// 0.7.1, which doesn't record them, wrote the part last.
    fn entries(&self) -> Option<&[Entry]> {
        self.copy
            .as_ref()
            .filter(|c| c.kind == CopyKind::Merge && c.value == self.value)
            .map(|c| c.entries.as_slice())
    }

    /// The entries that the record lists for the part, even when a version up
    /// to 0.7.1 wrote the part later.
    pub(super) fn lists(&self) -> &[Entry] {
        self.copy.as_ref().map_or(&[], |c| c.entries.as_slice())
    }

    /// Whether the record has only a value, and no matching entries, for the
    /// merge part, because a version up to 0.7.1 wrote the part last, or
    /// `Record::renew` recorded another value for it.
    pub(super) fn is_old(&self) -> bool {
        self.entries().is_none()
    }
}

/// A merge part, examined entry by entry.
#[derive(Debug, Clone, Default)]
pub(super) struct Merged {
    /// The operations that an install writes.
    pub(super) write: Vec<MergeOp>,
    /// The operations of `write` whose entries have the value of another
    /// harness's part, which only a forced install replaces.
    pub(super) others: Vec<MergeOp>,
    /// The operations whose entries an uninstall removes, except those in
    /// `marked`. The search for the entries that the part shares with those of
    /// other harnesses uses all of them.
    pub(super) undo: Vec<MergeOp>,
    /// The operations of `undo` whose entries an uninstall leaves, because they
    /// are the user's (`Run::marked_among`).
    pub(super) marked: Vec<MergeOp>,
    /// The entries to record after a write, or when the part is current,
    /// without the ordered rules.
    entries: Vec<Entry>,
    /// The ordered rules to record in the same cases.
    rules: Vec<WrittenRule>,
    /// Whether the value that a version up to 0.7.1 recorded is of content that
    /// the tool no longer declares, which might still be in the file
    /// ([`is_of_others`]).
    pub(super) lost: bool,
    /// Whether the record has no value for the part in this file, and the file
    /// has an entry of the part that no table of the record lists and that
    /// doesn't show who wrote it ([`shows_no_writer`]).
    pub(super) unlisted: bool,
    /// Whether the file has an entry that an uninstall removes, and for which
    /// only the record shows that the tool wrote it ([`shows_no_writer`]).
    pub(super) needs_record: bool,
    /// Whether the file can be the user's own, and has an entry that an
    /// uninstall leaves for this reason, although the record gives it as the
    /// tool's.
    pub(super) unproven: bool,
    /// The recorded matches that find entries which no declared match finds, at
    /// an event of the tool, in a file that can be the user's own. No run
    /// changes these entries. Each value has a single match, which finds an
    /// entry that no earlier match in the list finds.
    pub(super) older: Vec<Entry>,
}

/// An ordered rule of the tool that an install writes or finds. The merge
/// decides its place, so only the file after the merge gives its entry.
#[derive(Debug, Clone)]
struct WrittenRule {
    rule: Rule,
    /// The containers in which, before the merge, the file had an equal rule
    /// that isn't the tool's.
    theirs: Vec<In>,
}

impl Merged {
    /// Marks each entry to record as one that was in the file before the tool,
    /// and leaves an uninstall nothing to remove, because the file is the
    /// source of the entries.
    // sokf-implements: KIT-30_AC-22
    pub(super) fn is_the_users(&mut self) {
        self.undo.clear();
        self.unlisted = false;
        self.needs_record = false;
        self.unproven = false;
        for entry in &mut self.entries {
            entry.found = true;
        }
    }

    /// The operations whose entries an uninstall removes: those of `undo` that
    /// aren't in `marked`.
    pub(super) fn removed(&self) -> impl Iterator<Item = &MergeOp> {
        self.undo.iter().filter(|op| !self.marked.contains(op))
    }

    /// Whether the part has ordered rules.
    pub(super) fn has_rules(&self) -> bool {
        !self.rules.is_empty()
    }

    /// Whether the part has an entry for which only the record shows whether
    /// the tool wrote it ([`shows_no_writer`]).
    pub(super) fn needs_the_record(&self) -> bool {
        self.write.iter().any(shows_no_writer)
    }

    /// Whether the part has nothing to record.
    pub(super) fn records_nothing(&self) -> bool {
        self.entries.is_empty() && self.rules.is_empty()
    }

    /// The entries to record when the part's file is `after`. An allowed
    /// command that gave way to another rule isn't in the file, and so has no
    /// entry.
    // sokf-implements: KIT-10_AC-16
    pub(super) fn entries_in(&self, after: Option<&Doc>) -> Vec<Entry> {
        let after = after.and_then(Doc::json);
        let rules = self.rules.iter().filter_map(|w| {
            let within = w.rule.found_in(after?)?;
            let mut entry = Entry::of_rule(&w.rule, within)?;
            entry.found = w.theirs.contains(&within);
            Some(entry)
        });
        self.entries.iter().cloned().chain(rules).collect()
    }
}

/// One declared operation, with the entry recorded at its place and the
/// value found there.
struct Slot<'a> {
    declared: &'a MergeOp,
    /// The operation, with a match that also finds what the recorded
    /// entry's match finds. In a file that can be the user's own, the match
    /// finds only what a declared match finds.
    op: MergeOp,
    recorded: Option<&'a Entry>,
    /// What `op` finds.
    found: Option<serde_json::Value>,
    /// In a file that can be the user's own, what the recorded entry's match
    /// and the declared one find together. `None` in any other file, without a
    /// recorded entry, and when the two find nothing.
    whole: Option<serde_json::Value>,
    /// Whether the value found is that of another harness's part at the same
    /// place, and the record lists it as the tool's.
    is_others: bool,
    /// For an ordered rule, what an install has to do, and the operation with
    /// which an uninstall removes the rule, if the file has one that the record
    /// gives as the tool's.
    rule: Option<(Need, Option<MergeOp>)>,
    /// Whether the record can make the entry the tool's: `false` for an entry
    /// other than a hook in a file that can be the user's own.
    trusts_record: bool,
}

/// What an install has to do for one entry of a merge part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Need {
    Nothing,
    Write,
    /// Write, but only with `--force`, because someone changed or removed
    /// the entry, or the user has another value at its place.
    Force,
}

impl Slot<'_> {
    // sokf-implements: KIT-3_AC-11
    // sokf-implements: KIT-3_AC-15
    fn need(&self) -> Need {
        if let Some((need, _)) = self.rule {
            return need;
        }
        if self.is_others {
            return Need::Nothing;
        }
        let is_ours = |value: &serde_json::Value| {
            self.trusts_record && self.recorded.is_some_and(|r| r.matches(value) && !r.found)
        };
        match (&self.found, &self.whole) {
            (Some(found), _) if found == self.op.value() => Need::Nothing,
            (Some(found), _) if is_ours(found) => Need::Write,
            (_, Some(whole)) if is_ours(whole) => Need::Write,
            (None, None) if self.recorded.is_none() => Need::Write,
            _ => Need::Force,
        }
    }

    /// The operation whose entries an uninstall removes, or `None` for an
    /// ordered rule when the file has no such rule written by the tool.
    fn undo(&self) -> Option<MergeOp> {
        match &self.rule {
            Some((_, removal)) => removal.clone(),
            None => Some(self.op.clone()),
        }
    }

    /// Whether the file has the entry with any value, no table of the record
    /// lists it, and it doesn't show who wrote it.
    fn is_unlisted(&self) -> bool {
        self.found.is_some() && self.recorded.is_none() && shows_no_writer(self.declared)
    }

    /// Whether the file has the entry, and the entry doesn't show who wrote it.
    /// For an ordered rule, only one written by the tool counts.
    fn needs_record(&self) -> bool {
        let is_there = match &self.rule {
            Some((_, removal)) => removal.is_some(),
            None => self.found.is_some(),
        };
        is_there && shows_no_writer(self.declared)
    }

    /// Whether `vouching`, or the table that lists the entry, gives the entry as
    /// the tool's. A table of a version up to 0.7.1, which records no entries,
    /// gives every entry of its part.
    fn is_recorded(&self, vouching: Option<&Vouching>) -> bool {
        match self.recorded {
            Some(r) => !r.found,
            None => vouching.is_some_and(Vouching::is_old),
        }
    }

    /// The entry to record after the tool's value is in the file. The entry
    /// is marked as [`found`](Entry::found) only when the file already has
    /// the tool's value, and either the recorded entry has the mark, or the
    /// record doesn't list the entry as the tool's for any harness. An entry
    /// that isn't listed gets no mark when a version up to 0.7.1 wrote the
    /// part last, as `old` says, because such a version doesn't record the
    /// entries. The entries of a hook event never get the mark.
    // sokf-implements: KIT-30_AC-8
    fn record(&self, old: bool) -> Entry {
        let mut entry = Entry::of(self.declared);
        if self.need() == Need::Nothing && !entry.is_owned() {
            entry.found = match self.recorded {
                Some(r) => r.found,
                None => !old,
            };
        }
        entry
    }
}

/// The slot of the ordered rule of `op` in the file `doc`, and the rule to
/// record, or `None` when `op` isn't for an ordered rule. `recorded` are the
/// entries that the record has for the rule, in any of its containers. `old`
/// is as for [`Slot::record`], and `allowed` has the patterns of the tool's
/// allowed commands. In a file that can be the user's own, as `can_be_users`
/// says, no rule counts as the tool's, so an install leaves a rule for the
/// pattern of an allowed command as it is.
// sokf-implements: KIT-3_AC-13
// sokf-implements: KIT-3_AC-14
fn rule_slot<'a>(
    op: &'a MergeOp,
    doc: Option<&Doc>,
    recorded: &[&'a Entry],
    old: bool,
    allowed: &BTreeSet<&str>,
    can_be_users: bool,
) -> Option<(Slot<'a>, WrittenRule)> {
    let mut rule = op.as_rule()?.clone();
    let value = doc.and_then(Doc::json).unwrap_or(&serde_json::Value::Null);
    let matching = recorded
        .iter()
        .find(|r| doc.is_some_and(|doc| r.find(doc).is_some()));
    // The tool's own rule can be in the other list if the user moved it.
    // sokf-implements: KIT-10_AC-21
    let wrote = |at: In| {
        let elsewhere = |r: &&Entry| !r.found && r.rule_container() != at;
        let entry = |r: &Entry| Entry::of_rule(&rule, r.rule_container());
        let is_mine = |r: &&Entry| entry(r).is_some_and(|e| e.is_equal(r));
        recorded
            .iter()
            .copied()
            .filter(elsewhere)
            .any(|r| is_mine(&r))
    };
    let moved = rule
        .found_in(value)
        .filter(|&at| matching.is_none() && wrote(at));
    // A version up to 0.7.1 wrote each rule as a member of an object.
    // sokf-implements: KIT-30_AC-18
    rule.own = match matching {
        Some(r) => (!r.found).then(|| r.rule_container()),
        None => moved.or(old.then_some(In::Object)),
    };
    // The member that the tool wrote with its earlier effect. The record of a
    // version up to 0.7.1 doesn't say who wrote a member.
    // sokf-implements: KIT-10_AC-20
    let is_mine = matching.is_some() && rule.own == Some(In::Object);
    let member = rule.member(value).filter(|_| is_mine);
    let other = member.filter(|v| **v != *rule.effect.as_str());
    rule.replaces = other.is_some();
    let first = matching.or(recorded.first()).copied();
    let is_present = rule.is_present(value);
    let written = rule.clone();
    // sokf-implements: KIT-30_AC-39
    if can_be_users {
        (rule.own, rule.replaces) = (None, false);
    }
    let need = match change(value, &rule, allowed) {
        Change::Nothing | Change::GivesWay => Need::Nothing,
        Change::Add(_) if !is_present => match first {
            None => Need::Write,
            Some(r) if r.found && rule.effect == Effect::Deny => Need::Write,
            Some(_) => Need::Force,
        },
        _ => Need::Write,
    };
    let (own, theirs) = written
        .all_in(value)
        .into_iter()
        .partition::<Vec<In>, _>(|&at| written.own == Some(at));
    let removal = match other {
        Some(effect) => rule.member_removal(effect),
        None => own.first().and_then(|&at| rule.removal(at)),
    };
    let written = WrittenRule {
        theirs,
        rule: written,
    };
    let slot = Slot {
        declared: op,
        found: is_present.then(|| op.value().clone()),
        recorded: first,
        whole: None,
        is_others: false,
        rule: Some((need, removal)),
        trusts_record: !can_be_users,
        op: MergeOp(Op::Rule(rule)),
    };
    Some((slot, written))
}

/// The slot of `op`, which isn't for an ordered rule, in the file `doc`.
/// `recorded` are the entries that the record has at the op's place, and
/// `others` are the operations of other harnesses' parts in the same file.
/// `can_be_users` says whether the file can be the user's own.
fn op_slot<'a>(
    op: &'a MergeOp,
    doc: Option<&Doc>,
    recorded: &[&'a Entry],
    others: &[&MergeOp],
    can_be_users: bool,
) -> Result<Slot<'a>> {
    let extract = |op: &MergeOp| doc.map_or(Ok(None), |doc| doc.extract(op));
    // Another harness's install might have written the entry last, so the slot
    // gets the recorded entry that matches the file. When none matches, it
    // gets the first one, which is the part's own if the record has one.
    let mut seen = Vec::new();
    for &r in recorded {
        let wide = r.widen(op);
        let found = extract(&wide)?;
        seen.push((wide, Some(r), found));
    }
    let matching = seen
        .iter()
        .position(|(_, r, found)| matches!((r, found), (Some(r), Some(f)) if r.matches(f)));
    let (mut wide, recorded, mut found) = if seen.is_empty() {
        (op.clone(), None, extract(op)?)
    } else {
        seen.swap_remove(matching.unwrap_or(0))
    };
    let mut whole = None;
    // The record can come from someone else, so its match alone doesn't make
    // an entry the tool's.
    // sokf-implements: KIT-30_AC-38
    if let Some(r) = recorded.filter(|_| can_be_users) {
        wide = r.widen_within(op, others);
        whole = std::mem::replace(&mut found, extract(&wide)?);
    }
    let place = Entry::of(op);
    let is_others = found.as_ref().is_some_and(|found| {
        found != op.value()
            && recorded.is_some_and(|r| r.matches(found) && !r.found)
            && others
                .iter()
                .any(|o| o.value() == found && Entry::of(o).same_place(&place))
    });
    Ok(Slot {
        declared: op,
        is_others,
        op: wide,
        recorded,
        found,
        whole,
        rule: None,
        trusts_record: !can_be_users || place.is_owned(),
    })
}

/// The value of [`Merged::older`] for `op`: the recorded matches that find
/// entries in the file `doc` which neither `op` nor one of `others` finds.
/// `recorded` are the entries that the record has at the place of `op`.
fn older_matches(
    op: &MergeOp,
    doc: Option<&Doc>,
    recorded: &[&Entry],
    others: &[&MergeOp],
) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    let Some(doc) = doc else {
        return Ok(out);
    };
    let place = Entry::of(op);
    let others = others.iter().map(|o| Entry::of(o));
    let others = others.filter(|o| o.same_place(&place));
    let mut known = others.fold(op.clone(), |op, other| other.widen(&op));
    let mut found = doc.extract(&known)?;
    for one in recorded.iter().flat_map(|r| r.single_matches()) {
        let wide = one.widen(&known);
        let more = doc.extract(&wide)?;
        if more != found {
            out.push(one);
            (known, found) = (wide, more);
        }
    }
    Ok(out)
}

/// The operation `op`, except that a default entry of an array becomes a normal
/// entry when the tool didn't start the array. In that case, the user's own
/// array had already replaced the harness's defaults, so nothing needs the
/// entry.
///
/// `recorded` are the entries that the record lists for the file, and `ops` are
/// the part's operations. `old` is true when a version up to 0.7.1 wrote the
/// part last. Such a version records no entries, but adds its own after those of
/// the user, so the tool started the array only when the array begins with the
/// first default entry of `ops`.
// sokf-implements: HAR-14_AC-13
// sokf-implements: HAR-14_AC-15
fn as_started<'a>(
    op: &'a MergeOp,
    ops: &[MergeOp],
    doc: Option<&Doc>,
    recorded: &[&Entry],
    old: bool,
) -> Cow<'a, MergeOp> {
    if !matches!(op.0, Op::ArrayEntry { .. }) || op.needed_by().is_empty() {
        return Cow::Borrowed(op);
    }
    let path = op.path();
    let first = doc.and_then(|doc| doc.array(path)?.first());
    let mut known = recorded.iter().filter_map(|e| e.in_array(path)).peekable();
    let is_started = match first {
        None => true,
        Some(_) if known.peek().is_some() => known.any(|is_needed| is_needed),
        Some(first) => {
            let own = ops.iter().find(|o| o.needed_by() == path);
            old && own.is_some_and(|o| o.value() == first)
        }
    };
    if is_started {
        Cow::Borrowed(op)
    } else {
        Cow::Owned(op.unneeded())
    }
}

/// Whether the entry of `op` in a file doesn't show who wrote it. A hook shows
/// its writer, because the tool's match finds only the tool's hooks. A member
/// that other content of the file needs, such as the `version` of a hooks file,
/// doesn't count, because the member stays or goes with that content.
fn shows_no_writer(op: &MergeOp) -> bool {
    op.needed_by().is_empty() && !Entry::of(op).is_owned()
}

/// The slots whose entries an uninstall removes. An entry that the record
/// lists goes unless it was in the file before the tool. An entry that isn't
/// listed counts as the tool's when a version up to 0.7.1, which records no
/// entries, wrote the part last. Otherwise, only the tool's match shows that
/// the tool wrote an entry. Where the record has no value for the part, the
/// member that a hook needs goes too when the file has a hook of the tool's,
/// found by a slot or by one of `unused`, the operations for the hook events
/// without a declared hook. The same applies to each entry for which the record
/// doesn't count ([`Slot::trusts_record`]), except that a member stays if the
/// record marks it as one that was in the file before the tool.
// sokf-implements: KIT-30_AC-8
// sokf-implements: KIT-30_AC-25
// sokf-implements: KIT-30_AC-26
// sokf-implements: KIT-30_AC-40
fn our_slots<'s, 'a>(
    slots: &'s [Slot<'a>],
    unused: &[&MergeOp],
    vouching: Option<&Vouching>,
) -> Vec<&'s Slot<'a>> {
    let is_hook = |s: &&Slot<'_>| s.found.is_some() && Entry::of(s.declared).is_owned();
    let hooks = slots.iter().filter(is_hook).map(|s| s.declared);
    let hooks: Vec<Entry> = hooks.chain(unused.iter().copied()).map(Entry::of).collect();
    let is_ours = |s: &&Slot<'_>| {
        let entry = Entry::of(s.declared);
        let is_known = s.recorded.is_some() || vouching.is_some();
        if s.trusts_record && is_known {
            return s.is_recorded(vouching) || (s.recorded.is_none() && entry.is_owned());
        }
        let is_the_users = s.recorded.is_some_and(|r| r.found);
        is_hook(s) || (!is_the_users && hooks.iter().any(|hook| entry.is_needed_by(hook)))
    };
    slots.iter().filter(is_ours).collect()
}

/// An entry that the tool's match finds at a hook event with no declared hook.
struct Stray {
    /// The number of declared entries that come before this entry in the order
    /// of the part's operations, which is the order in which a version up to
    /// 0.7.1 hashed the entries.
    at: usize,
    value: serde_json::Value,
}

/// The values that `value` gives for `slots`, with those of `strays`, in the
/// order of the part's operations.
fn in_order<'a>(
    slots: &[Slot<'a>],
    strays: &[Stray],
    value: impl Fn(&Slot<'a>) -> Option<serde_json::Value>,
) -> Vec<serde_json::Value> {
    let strays_at = |at: usize| strays.iter().filter(move |s| s.at == at);
    let strays_at = |at: usize| strays_at(at).map(|s| s.value.clone());
    let mut out = Vec::new();
    for (at, slot) in slots.iter().enumerate() {
        out.extend(strays_at(at));
        out.extend(value(slot));
    }
    out.extend(strays_at(slots.len()));
    out
}

/// Whether `value`, one value for the whole part from a version up to 0.7.1, is
/// of content that isn't all in `slots`, the entries that the tool declares
/// now, so that the file might still have an entry that the tool no longer
/// declares. `strays` are as for [`state_of_value`]. `false` for a value that
/// the library can't compare, for the value of all the declared entries, and
/// for the value of the declared entries that the file has, because the setup
/// then only got more entries.
///
/// The value of a member of an object, or of an ordered rule in an object,
/// doesn't include its name. So when the file lacks such a declared entry, an
/// earlier entry with another name can have the same value, and the function
/// compares `value` only with that of the declared entries that the file has.
// sokf-implements: KIT-30_AC-42
fn is_of_others(slots: &[Slot<'_>], strays: &[Stray], value: &Recorded) -> bool {
    let is_other = |values: Vec<serde_json::Value>| differs(value, &Found::Entries(values));
    // The recorded value can also include what only a recorded match finds.
    let here = in_order(slots, strays, |s| s.whole.clone().or(s.found.clone()));
    let is_missing = |s: &Slot<'_>| s.found.is_none() && has_name(s.declared);
    let want = slots.iter().map(|s| s.op.value().clone()).collect();
    is_other(here) && (slots.iter().any(is_missing) || is_other(want))
}

/// Whether the entry of `op` has a name that its value doesn't include: the key
/// of a member of an object, or the pattern of an ordered rule in an object.
fn has_name(op: &MergeOp) -> bool {
    let entry = Entry::of(op);
    !entry.by_value() && !entry.is_owned()
}

/// The state of a merge part for which the record has only `value`, one value
/// for the whole part from a version up to 0.7.1, and why the value can't
/// vouch for the part. `slots` are the part's entries, and `strays` are the
/// entries that the tool's match finds at hook events without a declared hook.
fn state_of_value(
    slots: &[Slot<'_>],
    strays: &[Stray],
    value: &Recorded,
) -> (State, Option<Unusable>) {
    let found = in_order(slots, strays, |s| s.found.clone());
    let want = Found::Entries(slots.iter().map(|s| s.op.value().clone()).collect());
    let observed = if found.is_empty() {
        Observed::Absent
    } else {
        Observed::Present(Found::Entries(found))
    };
    let (mut st, mut unusable) = state(&observed, &want, Some(value), false);
    // This comparison ignores the place of each entry, so it also gives
    // the state current when a hook is at another event than the declared
    // one. The recorded value then decides whether the part is stale or
    // edited.
    let in_place = |s: &Slot<'_>| s.found.as_ref() == Some(s.op.value());
    if st == State::Current && !slots.iter().all(in_place) {
        let none = Found::Entries(Vec::new());
        (st, unusable) = state(&observed, &none, Some(value), false);
    }
    // The recorded value doesn't include the place of an ordered rule, so
    // the part is stale when an install would write or move a rule.
    let moves = |s: &Slot<'_>| s.rule.is_some() && s.need() == Need::Write;
    if st == State::Current && slots.iter().any(moves) {
        st = State::Stale;
    }
    // The recorded value can also include the entries that the run leaves.
    // sokf-implements: KIT-30_AC-38
    if st == State::Edited && slots.iter().any(|s| s.whole.is_some()) {
        let whole = in_order(slots, strays, |s| s.whole.clone().or(s.found.clone()));
        let whole = Observed::Present(Found::Entries(whole));
        if state(&whole, &want, Some(value), false).0 != State::Edited {
            (st, unusable) = (State::Stale, None);
        }
    }
    // In a file that can be the user's own, neither a recorded entry nor a
    // value for the whole part makes an entry the tool's.
    // sokf-implements: KIT-30_AC-39
    let is_the_users =
        |s: &Slot<'_>| !s.trusts_record && s.found.is_some() && s.need() == Need::Force;
    if st == State::Stale && slots.iter().any(is_the_users) {
        st = State::Edited;
    }
    (st, unusable)
}

/// Examines the merge part with the operations `ops` in the file `doc`,
/// which is `None` when the file doesn't exist. `vouching` is what the
/// record says of the part, and `listed` are the entries of the file that the
/// record lists as the tool's for any harness. `others` are the operations with
/// which other harnesses write other values to entries of the part.
/// `can_be_users` says whether the file can be the user's own
/// ([`Run::limit_at`](crate::harness::install::Run::limit_at)). In such a file,
/// only a declared match makes an entry of a hook event the tool's, and the
/// record makes no other entry the tool's.
// sokf-implements: KIT-3_AC-11
// sokf-implements: KIT-10_AC-6
pub(super) fn examine_entries(
    doc: Option<&Doc>,
    ops: &[MergeOp],
    vouching: Option<&Vouching>,
    listed: &[Entry],
    others: &[&MergeOp],
    can_be_users: bool,
) -> Result<(State, Option<Unusable>, Merged)> {
    let extract = |op: &MergeOp| match doc {
        Some(doc) => doc.extract(op),
        None => Ok(None),
    };
    let known = vouching.map_or(&[][..], Vouching::lists);
    let old = vouching.is_some_and(Vouching::is_old);
    let recorded: Vec<&Entry> = known.iter().chain(listed).collect();
    let ops: Vec<Cow<'_, MergeOp>> = ops
        .iter()
        .map(|op| as_started(op, ops, doc, &recorded, old))
        .collect();
    let ops: Vec<&MergeOp> = ops.iter().map(Cow::as_ref).collect();
    let rules: Vec<&Rule> = ops.iter().filter_map(|op| op.as_rule()).collect();
    let allowed = allowed_patterns(&rules);
    let mut out = Merged::default();
    let mut slots = Vec::new();
    for &op in ops.iter().filter(|op| !op.expects_nothing()) {
        let places = Entry::all_of(op);
        let is_here = |r: &&&Entry| places.iter().any(|p| r.same_place(p));
        let recorded: Vec<&Entry> = recorded.iter().filter(is_here).copied().collect();
        if let Some((slot, written)) = rule_slot(op, doc, &recorded, old, &allowed, can_be_users) {
            slots.push(slot);
            out.rules.push(written);
            continue;
        }
        if can_be_users {
            out.older.extend(older_matches(op, doc, &recorded, others)?);
        }
        slots.push(op_slot(op, doc, &recorded, others, can_be_users)?);
    }
    // The operations for the hook events without a declared hook at which the
    // tool's match finds entries, and those entries.
    let mut unused = Vec::new();
    let mut strays = Vec::new();
    let mut at = 0;
    for &op in &ops {
        if !op.expects_nothing() {
            at += 1;
        } else if let Some(value) = extract(op)? {
            unused.push(op);
            strays.push(Stray { at, value });
        }
    }
    let plain = slots.iter().filter(|s| s.rule.is_none());
    out.entries = plain.map(|s| s.record(old)).collect();
    out.write = slots.iter().map(|s| s.op.clone()).collect();
    let of_others = slots.iter().filter(|s| s.is_others);
    out.others = of_others.map(|s| s.op.clone()).collect();
    let ours = our_slots(&slots, &unused, vouching);
    out.needs_record = ours.iter().any(|s| s.needs_record());
    out.undo = ours.into_iter().filter_map(Slot::undo).collect();
    let left = slots.iter().filter(|s| !s.trusts_record);
    let mut left = left.filter(|s| s.is_recorded(vouching));
    out.unproven = left.any(Slot::needs_record);
    out.unlisted = vouching.is_none() && slots.iter().any(Slot::is_unlisted);
    if vouching.is_none() || old {
        // Without a record of the entries, the operations with no entries
        // remove the tool's old entries. When the record lists the entries,
        // the leftovers module removes them.
        for op in unused {
            out.write.push(op.clone());
            out.undo.push(op.clone());
        }
    }
    if let Some(v) = vouching.filter(|_| old) {
        let (st, unusable) = state_of_value(&slots, &strays, &v.value);
        out.lost = is_of_others(&slots, &strays, &v.value);
        return Ok((st, unusable, out));
    }
    let needs: Vec<Need> = slots.iter().map(Slot::need).collect();
    let stray = vouching.is_none() && !strays.is_empty();
    // An allowed command that gives way to another rule doesn't make the part
    // absent.
    let waits = slots.is_empty() || needs.iter().any(|n| *n != Need::Nothing);
    let st = if slots.iter().all(|s| s.found.is_none()) && waits && !stray {
        State::Absent
    } else if stray || needs.contains(&Need::Force) {
        State::Edited
    } else if needs.contains(&Need::Write) {
        State::Stale
    } else {
        State::Current
    };
    Ok((st, None, out))
}
