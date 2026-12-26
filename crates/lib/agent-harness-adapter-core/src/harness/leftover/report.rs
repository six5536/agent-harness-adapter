//! What the result says of the leftovers: the state and the action of a part
//! with leftovers, a line for each part that the tool no longer declares,
//! and a note for each removal that no line gives.

use std::path::PathBuf;

use super::{Fate, For, Leftover, Leftovers, Limit};
use crate::{
    Result, fs,
    harness::{
        Action, Part, PartResult, State,
        entries::Vouching,
        examine::Examined,
        install::Run,
        merge::{Doc, Entry, render_unmerge},
        part::Kind,
        record::CopyKind,
        write::resolved,
    },
};

/// The note that a run removed leftovers of `part` from `place`.
pub(in crate::harness) fn removed_note(place: &str, part: &str) -> String {
    format!("removed what the tool no longer writes from {place} ({part})")
}

/// The place to which `path` leads, which is outside the folders from which the
/// library removes leftovers, and the advice about the link that leads there.
/// The advice is empty when the user can keep the link, because the link leads
/// to a place in the repository.
pub(super) fn outside_place(run: &Run, path: PathBuf) -> (String, &'static str) {
    let link = if run.limit().is_some_and(|b| b.holds(&path)) {
        ""
    } else {
        ", and replace the link, if one leads there"
    };
    let home = run.cx.user_root.as_deref().unwrap_or(&run.cx.root);
    let at = fs::shown_whole(home, &fs::place(&path).unwrap_or(path));
    (at, link)
}

/// The warning that the file at `place` may still have entries of `part` that
/// the tool no longer declares.
pub(super) fn may_contain(harness: &str, part: &str, place: &str) -> String {
    format!(
        "{harness}: {part} in {place} may still contain what the tool no longer declares, as its record is from an older version"
    )
}

/// The warnings that a file may still have entries that the tool no longer
/// declares, because a version up to 0.7.1 recorded for a named harness the
/// value of other content
/// ([`Merged::lost`](crate::harness::entries::Merged::lost)).
///
/// The function compares each harness's own value, even when another harness's
/// part now covers the harness's part, and gives one warning for each part and
/// file. It gives none for a declined part, or when the file has nothing else
/// that could be such an entry ([`has_more`]). It also gives the warning for a
/// file that the library can't read or parse now.
/// [`old_warning`](super::old_warning) gives the warning about a covered
/// reference.
// sokf-implements: KIT-30_AC-10
pub(super) fn lost_warnings(run: &Run, examined: &[Examined<'_>]) -> Vec<String> {
    let mut told: Vec<(&str, String)> = Vec::new();
    let mut out = Vec::new();
    for e in examined.iter().filter(|e| run.members[e.member].named) {
        let (m, part, at) = (&run.members[e.member], e.part, e.part.location());
        let is_told =
            |(name, place): &(&str, String)| *name == part.name() && run.same_place(place, &at);
        if e.state == State::Skipped
            || (e.state == State::Shared && part.is_reference())
            || told.iter().any(is_told)
        {
            continue;
        }
        let is_left = is_lost(run, &m.table, m.harness.id(), part)
            .and_then(|is_lost| Ok(is_lost && has_more(run, examined, part)?));
        if is_left.unwrap_or(true) {
            out.push(may_contain(m.harness.id(), part.name(), &at));
            told.push((part.name(), at));
        }
    }
    out
}

/// Whether `table`, the table of `harness`, has only a value from a version up
/// to 0.7.1 for the merge part `part`, and the value is of content other than
/// what the tool declares now
/// ([`Merged::lost`](crate::harness::entries::Merged::lost)).
fn is_lost(run: &Run, table: &str, harness: &str, part: &Part) -> Result<bool> {
    let at = part.location();
    let own = run.vouching_in(table, part, &at).filter(Vouching::is_old);
    let Some(own) = own.filter(|_| matches!(part.kind, Kind::Merge { .. })) else {
        return Ok(false);
    };
    let (_, _, merged) = run.looker(harness, part, &at, Vec::new())?(&[own])?;
    Ok(merged.lost)
}

/// Whether the file of the merge part `part` has, in the objects at the top
/// level of the file into which `part` merges, any entry that no part of the
/// run declares and no table of the record lists. The library removes each
/// entry that a table lists, or gives a separate warning about it.
// sokf-implements: KIT-30_AC-42
fn has_more(run: &Run, examined: &[Examined<'_>], part: &Part) -> Result<bool> {
    let at = part.location();
    let Some(text) = fs::read_text(&run.cx.path(&at))? else {
        return Ok(false);
    };
    let doc = Doc::parse(&at, &text)?;
    let ops_of = |part: &Part| match &part.kind {
        Kind::Merge { ops, .. } => ops.clone(),
        _ => Vec::new(),
    };
    let parts = examined.iter().map(|e| e.part);
    let here = parts.filter(|p| run.same_place(&p.location(), &at));
    let listed = run.all_listed(&at);
    let listed = listed
        .iter()
        .filter_map(|l| Some(l.removal(&l.find(&doc)?)));
    let known: Vec<_> = here.flat_map(ops_of).chain(listed).collect();
    let rest = render_unmerge(&at, &text, &known)?;
    let rest = rest.map_or(Ok(doc), |text| Doc::parse(&at, &text))?;
    let own = ops_of(part);
    let mut own = own.iter().flat_map(Entry::all_of);
    Ok(own.any(|entry| rest.has_content(entry.top_key())))
}

/// The warnings about the entries of the part `e` that only a match in the
/// record finds, at an event of the tool, in a file that can be the user's own
/// ([`Merged::older`](crate::harness::entries::Merged::older)). The warnings
/// give the match, which comes from the record, and not the entry, which can
/// contain a secret.
// sokf-implements: KIT-30_AC-38
pub(super) fn older_warnings(run: &Run, e: &Examined<'_>) -> Vec<String> {
    let path = run.cx.path(&e.path);
    let place = resolved(&path);
    let limit = run.limit_at(&path, &place);
    let why = match limit.filter(|_| !e.merged.older.is_empty()) {
        None => return Vec::new(),
        Some(Limit::Local) => format!(
            "{} is for your own settings, so the entry might be yours; if the tool wrote it, delete it by hand",
            run.shown_place(&place)
        ),
        Some(Limit::Folders) => {
            let (at, link) = outside_place(run, path);
            format!(
                "it is outside the folders from which the tool removes old content, at {at}; if the tool wrote it, remove it there by hand{link}"
            )
        }
    };
    let harness = run.members[e.member].harness.id();
    let file = fs::one_line(&e.path);
    let part = e.part.name();
    let warning = |entry: &Entry| {
        let event = fs::one_line(&entry.place());
        let found = fs::one_line(&entry.describe_match()?);
        Some(format!(
            "{harness}: an entry of `{event}` in {file} ({part}) is left: {found}, as the record says of an earlier entry of the tool, but {why}"
        ))
    };
    e.merged.older.iter().filter_map(warning).collect()
}

/// The warning about the entries of the part `e` that an uninstall leaves in a
/// file that can be the user's own, although the record gives them as the
/// tool's ([`Merged::unproven`](crate::harness::entries::Merged::unproven)).
// sokf-implements: KIT-30_AC-40
pub(in crate::harness) fn unproven_warning(run: &Run, e: &Examined<'_>) -> String {
    let place = resolved(&run.cx.path(&e.path));
    let at = run.shown_place(&place);
    let file = fs::one_line(&e.path);
    let place = if at == file {
        "is for your own settings".to_string()
    } else {
        format!("leads to {at}")
    };
    format!(
        "{}: {file} ({}) is left, even with --force: it {place}, where the record can't show that the content is the tool's, so it might be your own; delete it by hand if you don't need it",
        run.members[e.member].harness.id(),
        e.part.name()
    )
}

impl Leftovers {
    /// The result of the part `e`, and a note for each removed leftover of
    /// the part that the result doesn't give. `action` is what the run did to
    /// the part itself, and `done` says whether the run removes leftovers,
    /// which a `status` doesn't.
    // sokf-implements: KIT-30_AC-3
    pub(in crate::harness) fn report(
        &self,
        e: &Examined<'_>,
        action: Option<Action>,
        whose: For,
        done: bool,
    ) -> (PartResult, Vec<String>) {
        let name = e.part.name();
        let all: Vec<&Leftover> = self.of(e.member, name).collect();
        let clean = |here: bool| all.iter().find(|l| l.here == here && l.has(Fate::Clean));
        let gone: Vec<&&Leftover> = all.iter().filter(|l| done && l.removes()).collect();
        let mut out = PartResult {
            part: name.to_string(),
            state: e.state,
            action,
            path: e.path.clone(),
            by: e.by.clone(),
            in_place: e.in_place,
        };
        // When the part itself needs no change, its line can give a
        // leftover.
        let free = match e.state {
            State::Current | State::Shared => true,
            State::Absent => whose == For::Uninstall,
            _ => false,
        };
        let mut told = None;
        if action.is_some_and(|a| a != Action::Kept) {
            told = Some(e.path.clone());
        } else if free && action.is_none() {
            let here = gone.iter().find(|l| l.here);
            let at = here.or(gone.first());
            if let Some(l) = at {
                out.action = Some(match (whose, l.here, l.copy.kind) {
                    (For::Install, true, CopyKind::Files) => Action::Rewrote,
                    (For::Install, true, _) => Action::Updated,
                    _ => Action::Removed,
                });
                told = Some(l.copy.location.clone());
            }
            let shown = at
                .map(|l| **l)
                .or_else(|| clean(true).or(clean(false)).copied());
            if let Some(l) = shown.filter(|l| !l.here) {
                out.path.clone_from(&l.copy.location);
                out.by = None;
                out.in_place = false;
            }
        }
        if clean(true).is_some() && out.action == Some(Action::Created) {
            // The part replaces what the tool wrote there.
            out.action = Some(match e.part.kind.copy_kind() {
                CopyKind::Files => Action::Rewrote,
                _ => Action::Updated,
            });
        }
        let settled = matches!(e.state, State::Current | State::Shared | State::Absent);
        if settled && (clean(true).is_some() || clean(false).is_some()) {
            out.state = State::Stale;
        }
        if whose == For::Install && !e.not_executable.is_empty() {
            out.state = State::Stale;
        }
        let mut notes = Vec::new();
        for l in gone {
            let told = told.as_ref() == Some(&l.copy.location) || (l.here && told.is_some());
            let note = removed_note(&l.copy.location, name);
            if !told && !notes.contains(&note) {
                notes.push(note);
            }
        }
        (out, notes)
    }

    /// The result of each part of `member` that the tool no longer declares
    /// but of which something is left, and a note for each other copy of
    /// the part that the run removes. `done` is as for
    /// [`report`](Leftovers::report). When someone changed all that is left of
    /// a part, an uninstall that isn't forced leaves the part out of the
    /// results, and only a warning gives it. The uninstall removes the part's
    /// record, so a later forced uninstall couldn't find the part.
    // sokf-implements: KIT-30_AC-9
    pub(in crate::harness) fn report_dropped(
        &self,
        member: usize,
        whose: For,
        done: bool,
    ) -> (Vec<PartResult>, Vec<String>) {
        let mut out = Vec::new();
        let mut notes = Vec::new();
        for name in self.dropped(member) {
            let all: Vec<&Leftover> = self.of(member, name).collect();
            let clean = all.iter().find(|l| l.has(Fate::Clean));
            let Some(shown) = clean.or_else(|| all.iter().find(|l| l.has(Fate::Changed))) else {
                continue;
            };
            let goes = |l: &Leftover| done && l.removes();
            if whose == For::Uninstall && !goes(shown) {
                continue;
            }
            out.push(PartResult {
                part: name.to_string(),
                state: if clean.is_some() {
                    State::Stale
                } else {
                    State::Edited
                },
                action: goes(shown).then_some(Action::Removed),
                path: shown.copy.location.clone(),
                by: None,
                in_place: false,
            });
            notes.extend(
                all.iter()
                    .filter(|l| goes(l) && l.copy.location != shown.copy.location)
                    .map(|l| removed_note(&l.copy.location, name)),
            );
        }
        (out, notes)
    }
}
