//! The leftovers of a run: content written by the tool, as the record says, at
//! a place where no installed harness of the tool writes it now. The module
//! finds the leftovers, compares each with the record, plans their removal, and
//! keeps in the record those that stay.
//!
//! What the harnesses write now decides what is a leftover, not what the record
//! lists for another harness, because the tool dropped the content for that
//! harness too.

mod declined;
mod fate;
mod now;
mod old;
mod record;
mod report;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use declined::{Holder, external_piece, holder, old_declined};
pub(super) use fate::every_copy;
use fate::{goes_with, is_removed_by, pieces};
pub(super) use now::Now;
pub(super) use old::{KeptFiles, forget_old_files, forgotten_files, kept_files};
use old::{is_old_file, keep_whole, old_block, old_blocks, old_copy, old_hooks};
pub(super) use record::record_shared;
use report::{lost_warnings, may_contain, older_warnings, outside_place};
pub(super) use report::{removed_note, unproven_warning};
use serde_json::Value;

use crate::{
    Result, fs,
    harness::{
        Harness, Part, State,
        examine::Examined,
        install::{Covered, Member, Run, profile},
        merge::{Entry, MergeOp},
        part::Kind,
        planning::{Unlinked, remove_block, remove_entries, remove_part_file},
        record::{CopyKind, PartCopy, Recorded},
        write::Plan,
    },
    integration::{Integration, Item},
};

/// The run that asks for the leftovers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum For {
    /// An install, or a `status` or an `edits`, which report what an install
    /// would do.
    Install,
    /// An uninstall, which leaves nothing for the named harnesses to load.
    Uninstall,
}

/// What a run finds out about one recorded piece of a part, which decides
/// what the run does with the piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fate {
    /// A harness still writes the piece there, the piece is a file in a source
    /// or an entry that the library reads there, or it was there before the
    /// tool.
    Used,
    /// The piece stays, both in the file and in the record, until another
    /// harness has written its own copy: the one whose part covers this one, or,
    /// for a declined part, one that still needs the piece
    /// ([`Leftover::holder`]). Also a declined external part that the tool can't
    /// remove.
    Held,
    /// The piece is a member that matches the record, but a changed entry of
    /// the same copy needs the member, so the member stays as long as that
    /// entry does.
    Needed,
    /// The piece isn't there any more.
    Gone,
    /// The piece matches the record.
    Clean,
    /// Someone changed the piece.
    Changed,
    /// The piece is of a declined part, and the library can't read or parse its
    /// file. The piece stays, even in a forced run, so that the file doesn't
    /// block the other parts. A piece of any other part is then [`Fate::Changed`].
    Unread,
    /// The piece is at a place where the library removes no leftover, because
    /// the place can be the user's own.
    Outside(Limit),
    /// The piece is a file or an MCP server behind a link that leads to a place
    /// where no table of the record lists it, so it can be the user's.
    Behind,
    /// The piece is the tool's block in the source of the instructions, no
    /// harness writes a block there now, and the source has no text outside the
    /// blocks of tools. The block contains text other than a harness's
    /// reference to a source. The block can be the user's only copy of this
    /// text, so it stays in the file, even in a forced run. An install keeps it
    /// in the record, and so does an uninstall when another harness's table can
    /// list it ([`Leftovers::hand_over`]).
    OnlyText,
    /// The piece is a file that can be the user's, because the record doesn't
    /// show that the library created it ([`is_old_file`]). So the file stays,
    /// even in a forced run, and an install takes it out of the record.
    Old,
}

/// Why the library removes no leftover at a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Limit {
    /// The place is outside the folders from which the library removes
    /// leftovers.
    Folders,
    /// The place is a file for the user's own local settings.
    Local,
}

/// The kind of a piece, and what finds the piece in its copy.
#[derive(Debug, Clone, PartialEq, Eq)]
enum What {
    /// The file of a file part, by its path in the part.
    File(String),
    /// The tool's block.
    Block,
    /// An entry of a merge part.
    Entry(Entry),
    /// The whole external part.
    External,
}

/// One recorded piece of a part.
#[derive(Debug, Clone)]
pub(super) struct Piece {
    what: What,
    pub(super) fate: Fate,
    /// The piece's text in the file, or an empty text when the run didn't
    /// find or read it.
    pub(super) found: String,
    /// An entry's value in the file.
    value: Option<Value>,
}

/// One recorded copy of a part, with the fate of each of its pieces.
#[derive(Debug)]
pub(super) struct Leftover {
    pub(super) member: usize,
    pub(super) part: String,
    /// Whether the harness's profile has the part.
    pub(super) declared: bool,
    /// Whether the user declined the part for the harness.
    pub(super) declined: bool,
    /// The harness that needs the pieces of a declined part that are
    /// [`Fate::Held`].
    holder: Option<Holder>,
    /// Whether the harness's own part is at the copy's place now.
    pub(super) here: bool,
    /// Whether the run forces the part, and so also removes the pieces that
    /// someone changed.
    pub(super) forced: bool,
    pub(super) copy: PartCopy,
    pub(super) pieces: Vec<Piece>,
}

impl Leftover {
    /// The location of `piece`, as the user reads it.
    pub(super) fn place(&self, piece: &Piece) -> String {
        let file = self.file(piece);
        match &piece.what {
            What::Entry(e) => format!("`{}` in {file}", e.place()),
            _ => file,
        }
    }

    /// The location of `piece`, as [`place`](Leftover::place) gives it, but with
    /// the text of an entry of a list, such as `Bash(pakf *)`, because the list
    /// alone doesn't say which entry it is. The value of any other entry, and of
    /// each entry of a raw part, can contain a secret, so the result leaves it
    /// out.
    fn whole_place(&self, run: &Run, piece: &Piece) -> String {
        let place = self.place(piece);
        let (What::Entry(entry), Some(value)) = (&piece.what, &piece.value) else {
            return place;
        };
        // A raw part can have the name of an item that the tool doesn't declare,
        // so the entry must also be in a list that the harness uses for the item.
        let is_of_the_item = || {
            let item = self.part.parse::<Item>().ok()?;
            // The example of the permissions has no denied command.
            let example = match item {
                Item::Permissions => Integration::example(item).deny_command("y"),
                _ => Integration::example(item),
            };
            let part = part_for(run, &run.members[self.member], item, &example)?;
            let Kind::Merge { ops, .. } = &part.kind else {
                return None;
            };
            let mut lists = ops.iter().flat_map(Entry::all_of);
            lists.find(|e| e.is_beside(entry))
        };
        if !entry.by_value() || is_of_the_item().is_none() {
            return place;
        }
        // A rule of OpenCode is an object.
        let text = value.as_str().map_or_else(|| value.to_string(), Into::into);
        format!("`{text}` of {place}")
    }

    /// The path of `piece`'s file, as an edit or a warning gives it.
    pub(super) fn file(&self, piece: &Piece) -> String {
        match &piece.what {
            What::File(rel) => format!("{}/{rel}", self.copy.location),
            _ => self.copy.location.clone(),
        }
    }

    /// The path at which `run` finds `piece`'s file.
    fn path(&self, run: &Run, piece: &Piece) -> PathBuf {
        let at = run.cx.path(&self.copy.location);
        match &piece.what {
            What::File(rel) => at.join(rel),
            _ => at,
        }
    }

    /// Whether `piece` is a file whose path is a link to a file that a removal
    /// leaves, because [`Run::owns_target`] is false for that file.
    fn is_unowned_link(&self, run: &Run, piece: &Piece) -> bool {
        let path = self.path(run, piece);
        matches!(piece.what, What::File(_)) && path.is_symlink() && !run.owns_target(&path)
    }

    /// The warnings about the pieces behind a link that leads to a new place.
    fn behind_warnings(&self, run: &Run) -> Vec<String> {
        let id = run.members[self.member].harness.id();
        let (part, at) = (&self.part, &self.copy.location);
        let mut out = Vec::new();
        let (mut all, mut behind) = (Vec::new(), Vec::new());
        for piece in self.pieces.iter().filter(|p| p.fate != Fate::Gone) {
            if let What::File(rel) = &piece.what {
                all.push(rel.as_str());
            }
            match &piece.what {
                _ if piece.fate != Fate::Behind => {}
                What::File(rel) => behind.push(rel.clone()),
                _ => out.push(run.left_entry_warning(id, part, at, &self.place(piece))),
            }
        }
        out.extend(run.left_files_warnings(id, part, at, &all, &behind));
        out
    }

    pub(super) fn has(&self, fate: Fate) -> bool {
        self.pieces.iter().any(|p| p.fate == fate)
    }

    /// Whether the run removes `piece`.
    fn goes(&self, piece: &Piece) -> bool {
        piece.fate == Fate::Clean
            || (self.forced && matches!(piece.fate, Fate::Changed | Fate::Needed))
    }

    /// Whether the run removes any piece.
    pub(super) fn removes(&self) -> bool {
        self.pieces.iter().any(|p| self.goes(p))
    }
}

/// The recorded copies of the named harnesses' parts, which include every
/// leftover, and the warnings about them.
#[derive(Debug, Default)]
pub(super) struct Leftovers {
    pub(super) list: Vec<Leftover>,
    /// The warnings that don't depend on whether a part is forced: those
    /// about an old record, an external part that stays, the earlier copy of a
    /// harness that isn't named, and an entry that only the record's match finds
    /// at an event of the tool.
    warnings: Vec<String>,
}

/// The recorded form of the entries that `ops` can write.
pub(super) fn entries_of(ops: &[MergeOp]) -> Vec<Entry> {
    ops.iter()
        .filter(|op| !op.expects_nothing())
        .flat_map(Entry::all_of)
        .collect()
}

/// The part that the harness of `m` renders now for an example of `item`,
/// which gives the place where the harness writes the item. `None` when the
/// harness renders no part for it.
fn usual_part(run: &Run, m: &Member, item: Item) -> Option<Part> {
    part_for(run, m, item, &Integration::example(item))
}

/// The part that the harness of `m` renders now for the item `item` of
/// `integration`, or `None` when it renders none.
fn part_for(run: &Run, m: &Member, item: Item, integration: &Integration) -> Option<Part> {
    let harness: &dyn Harness = m.harness.as_ref();
    let (profile, _) = profile(harness, integration, &run.context(m)).ok()?;
    profile.part(item.as_str()).cloned()
}

/// The [`Leftovers`] of `run`, whose shared parts are `shared` and whose
/// parts are `examined`, for the kind of run that `whose` gives. `forced`
/// returns whether the run forces a leftover. Its arguments are the leftover's
/// member, the name of its part, and whether the harness's own part is at the
/// leftover's place.
pub(super) fn leftovers(
    run: &Run,
    shared: &BTreeMap<(usize, String), Covered>,
    examined: &[Examined<'_>],
    whose: For,
    forced: impl Fn(usize, &str, bool) -> bool,
) -> Leftovers {
    let now = Now::of(run, shared);
    let mut out = Leftovers::default();
    for (i, m) in run.members.iter().enumerate() {
        let recorded = run.record.harnesses.get(&m.table).into_iter().flatten();
        for (name, value) in recorded {
            let declined = m.declines(name);
            if declined && !m.named {
                continue;
            }
            let part = m.profile.part(name);
            let e = examined
                .iter()
                .find(|e| e.member == i && e.part.name() == name);
            let copies = copies_of(run, m, name, value);
            if m.named {
                out.warnings.extend(old_warning(run, m, name, e, &copies));
            }
            let held = whose == For::Install && e.is_some_and(|e| !is_covered(run, examined, e));
            for copy in copies {
                let here = e.is_some_and(|e| {
                    !matches!(e.state, State::Shared | State::Skipped)
                        && e.part.kind.copy_kind() == copy.kind
                        && run.same_place(&copy.location, &e.path)
                });
                let mut left = Leftover {
                    member: i,
                    part: name.clone(),
                    declared: part.is_some(),
                    here,
                    declined,
                    holder: None,
                    // An install forces only parts that aren't declined.
                    forced: forced(i, name, here) && !(declined && whose == For::Install),
                    pieces: Vec::new(),
                    copy,
                };
                if left.copy.kind == CopyKind::External {
                    let part = part.filter(|p| p.kind.copy_kind() == CopyKind::External);
                    if let Some(part) = part.filter(|_| declined) {
                        let (piece, warning) =
                            external_piece(run, m, part, &left.copy.value, whose);
                        left.pieces.push(piece);
                        out.list.push(left);
                        out.warnings.extend(warning);
                        continue;
                    }
                    let stays = part.is_some();
                    if m.named && !stays {
                        out.warnings.push(external_warning(
                            m.harness.id(),
                            &left.copy.location,
                            name,
                        ));
                    }
                    continue;
                }
                left.pieces = pieces(run, m, &now, name, &left.copy, held);
                if declined && let Some(h) = holder(run, examined, m, name, &left.copy.location) {
                    left.hold(&h);
                }
                if let Some(e) = e.filter(|_| left.here) {
                    let changes = match (e.state, whose) {
                        (State::Edited, _) => left.forced,
                        (state, For::Install) => state != State::Current,
                        (_, For::Uninstall) => true,
                    };
                    for piece in &mut left.pieces {
                        let goes = match piece.fate {
                            Fate::Changed => e.state == State::Stale && goes_with(e, &piece.what),
                            Fate::Outside(_) => changes && is_removed_by(e, &piece.what),
                            _ => false,
                        };
                        if goes {
                            piece.fate = Fate::Gone;
                        }
                    }
                }
                if m.named {
                    out.list.push(left);
                } else if whose == For::Install
                    && let Some(e) = e.filter(|e| e.state == State::Shared)
                {
                    out.warnings.extend(covered_warning(m, e, &left));
                }
            }
        }
    }
    out.warnings.extend(lost_warnings(run, examined));
    let named = examined.iter().filter(|e| run.members[e.member].named);
    out.warnings
        .extend(named.flat_map(|e| older_warnings(run, e)));
    out
}

/// The recorded copies of the part `name` of `m`, as [`copies`] gives them.
/// When the profile of `m` doesn't have the part and [`copies`] gives none, the
/// result is what [`old_block`] and [`old_hooks`] assume for a record of a
/// version up to 0.7.1. For a declined part, the result is instead what
/// [`old_declined`] assumes. `value` is the part's recorded value.
fn copies_of(run: &Run, m: &Member, name: &str, value: &Recorded) -> Vec<PartCopy> {
    let part = m.profile.part(name);
    if let Some(part) = part.filter(|_| m.declines(name)) {
        let mut copies = copies(run, &m.table, name, value, None);
        if copies.is_empty() {
            copies.extend(old_declined(run, part, value));
        }
        return copies;
    }
    let mut copies = copies(run, &m.table, name, value, part);
    if part.is_none() && copies.is_empty() {
        copies.extend(old_block(run, m, name, value));
        copies.extend(old_hooks(run, m, name, value));
    }
    copies
}

/// The recorded copies of the part `name` in `table`. `value` is the part's
/// recorded value, and `part` is the part in the profile of the table's
/// harness, or `None` when the tool no longer declares it or the harness isn't
/// a member of `run`.
pub(super) fn copies(
    run: &Run,
    table: &str,
    name: &str,
    value: &Recorded,
    part: Option<&Part>,
) -> Vec<PartCopy> {
    let later = run.record.written(table, name).map(|w| w.copy.kind);
    // When the last copy listed by the table isn't a block, a later value can
    // be that of a block written by a version up to 0.7.1.
    let blocks = match later {
        Some(CopyKind::Region) => Vec::new(),
        Some(_) if run.record.later(table, name).is_none() => Vec::new(),
        _ => old_blocks(run, table, name, value),
    };
    match run.record.written(table, name) {
        Some(written) => written
            .copies()
            .enumerate()
            .map(|(k, c)| {
                let mut c = c.clone();
                // When a version up to 0.7.1 wrote the block later, only
                // `value` is the block's value.
                if k == 0 && c.kind == CopyKind::Region {
                    c.value = value.clone();
                }
                c
            })
            .chain(blocks)
            .chain(written.forgotten.clone())
            .collect(),
        None if blocks.is_empty() => {
            // When the value is that of a block, and the part is now a
            // reference in a settings file, nothing of the block is at the
            // reference's place.
            let fits = |p: &&Part| {
                p.kind.copy_kind() != CopyKind::Merge || !run.is_of_a_block(table, value)
            };
            let part = part.filter(|p| name != Item::Instructions.as_str() || fits(p));
            part.and_then(|p| old_copy(run, p, value))
                .into_iter()
                .collect()
        }
        None => blocks,
    }
}

/// Whether the harness of `e` finds the content of its part after this run.
/// `false` only for a shared part when the harness that writes it isn't
/// named and its part is absent, because this run then doesn't write the
/// part.
fn is_covered(run: &Run, examined: &[Examined<'_>], e: &Examined<'_>) -> bool {
    let (State::Shared, Some(by)) = (e.state, &e.by) else {
        return true;
    };
    examined
        .iter()
        .find(|w| {
            w.part.name() == e.part.name() && run.members[w.member].harness.id() == by.as_str()
        })
        .is_none_or(|w| run.members[w.member].named || w.state != State::Absent)
}

/// The warning about an external part that stays, because the tool can't
/// remove it or no longer declares it.
pub(super) fn external_warning(harness: &str, location: &str, part: &str) -> String {
    format!("{harness}: {location} ({part}) is left: the tool cannot remove it")
}

/// The warning about the entries of `part` that stay at an uninstall because
/// the record doesn't list them.
pub(super) fn unlisted_warning(harness: &str, location: &str, part: &str) -> String {
    format!(
        "{harness}: {} ({part}) is left, even with --force: the record doesn't list it as the tool's, so it might be your own; delete it by hand if you don't need it",
        fs::one_line(location)
    )
}

/// The warning about an edited `part` that stays at an uninstall, after which
/// the record no longer lists its entries.
pub(super) fn forgotten_warning(harness: &str, location: &str, part: &str) -> String {
    format!(
        "{harness}: {} ({part}) is left: it was changed by hand, and no later uninstall removes it, not even with --force; delete it by hand if you don't need it",
        fs::one_line(location)
    )
}

/// The warning about content of `part` at `place` that stays because someone
/// changed it. `remedy` tells the user what to do.
fn changed_warning(harness: &str, place: &str, part: &str, remedy: &str) -> String {
    format!(
        "{harness}: {place} ({part}) is left: the tool no longer writes it, but it has changed since; {remedy}"
    )
}

/// The [`changed_warning`] about content that a forced install of `harness`
/// removes, or replaces when `here` is true, because the harness's own part is
/// then at that place.
pub(super) fn edited_warning(harness: &str, place: &str, part: &str, here: bool) -> String {
    let does = if here { "replaces" } else { "removes" };
    let remedy = format!("install --force {part} {does} it");
    changed_warning(harness, place, part, &remedy)
}

/// The warning that something of the part `name` of `m` might be left, for a
/// record of a version up to 0.7.1, which doesn't say what. `e` is the part
/// as examined, or `None` when the tool no longer declares it, and `copies`
/// are its recorded copies. A declined part counts as one that the tool no
/// longer declares. [`lost_warnings`] gives the warnings about the
/// declared merge parts.
fn old_warning(
    run: &Run,
    m: &Member,
    name: &str,
    e: Option<&Examined<'_>>,
    copies: &[PartCopy],
) -> Option<String> {
    let id = m.harness.id();
    if let Some(e) = e.filter(|e| e.state != State::Skipped) {
        // When a copy replaces a reference written by a version up to 0.7.1,
        // the library removes only the entry with the source, so other
        // entries of the tool might be left.
        let is_old = run.record.written(&m.table, name).is_none();
        let old = copies.first().filter(|c| {
            is_old && c.kind == CopyKind::Merge && e.state == State::Shared && e.part.is_reference()
        });
        return old.map(|c| may_contain(id, name, &c.location));
    }
    // When a version up to 0.7.1 wrote a merge part later, the record might
    // not list every entry of the part.
    let known = copies.first().is_some_and(|c| {
        c.kind != CopyKind::Merge || run.record.value(&m.table, name) == Some(&c.value)
    });
    if known {
        return None;
    }
    let place = copies.first().map(|c| c.location.clone()).or_else(|| {
        let item = name.parse::<Item>().ok()?;
        Some(usual_part(run, m, item)?.location())
    });
    let place = place.map(|p| format!(" in {p}")).unwrap_or_default();
    let why = if m.declines(name) {
        "although the part is declined, as"
    } else {
        "as the tool no longer declares it and"
    };
    Some(format!(
        "{id}: {name} may be left{place}, {why} its record is from an older version"
    ))
}

/// The warning that an earlier copy, `left`, of the shared part `e` is still
/// there. `m`, the harness of `e`, isn't named, so this run leaves the copy.
/// `None` when nothing of the copy matches the record.
fn covered_warning(m: &Member, e: &Examined<'_>, left: &Leftover) -> Option<String> {
    let by =
        e.by.as_ref()
            .map(|by| format!(" ({by})"))
            .unwrap_or_default();
    left.has(Fate::Clean).then(|| {
        format!(
            "{id}: the {} now come from {}{by}; an install into {id} removes the earlier copy in {}",
            left.part,
            e.path,
            left.copy.location,
            id = m.harness.id()
        )
    })
}

impl Leftovers {
    /// The recorded copies of the part `name` of the member `member`.
    pub(super) fn of<'a>(
        &'a self,
        member: usize,
        name: &'a str,
    ) -> impl Iterator<Item = &'a Leftover> {
        self.list
            .iter()
            .filter(move |l| l.member == member && l.part == name)
    }

    /// The names of the parts of `member` that the tool no longer declares,
    /// each once.
    pub(super) fn dropped(&self, member: usize) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for l in &self.list {
            if l.member == member && !l.declared && !out.contains(&l.part.as_str()) {
                out.push(&l.part);
            }
        }
        out
    }

    /// Whether the run leaves `entry` in the file at `place`, a path with every
    /// link resolved, because the library removes nothing there.
    pub(super) fn leaves_outside(&self, run: &Run, place: &Path, entry: &Entry) -> bool {
        let is_it = |l: &Leftover, p: &Piece| {
            matches!(p.fate, Fate::Outside(_))
                && matches!(&p.what, What::Entry(e) if e.same_place(entry))
                && fs::real(&l.path(run, p)) == place
        };
        self.list
            .iter()
            .any(|l| l.pieces.iter().any(|p| is_it(l, p)))
    }

    /// Whether the run leaves any piece because someone changed it, or because
    /// the library can't read its file.
    pub(super) fn leaves_changed(&self) -> bool {
        let stays = |l: &Leftover| (!l.forced && l.has(Fate::Changed)) || l.has(Fate::Unread);
        self.list.iter().any(stays)
    }

    /// Every warning: those that don't depend on whether a part is forced,
    /// and those about each leftover that stays because someone changed it,
    /// because it has the only text of the source of the instructions, because
    /// it is at a place where the library removes none, because it is behind a
    /// link that leads to a new place, because the record doesn't show that the
    /// library created it, because the library can't read its file, or because
    /// another harness needs it.
    pub(super) fn warnings(&self, run: &Run, whose: For) -> Vec<String> {
        let mut out = self.warnings.clone();
        for l in &self.list {
            let id = run.members[l.member].harness.id();
            let part = &l.part;
            out.extend(l.behind_warnings(run));
            out.extend(l.old_file_warnings(id));
            out.extend(l.declined_warnings(id, whose == For::Uninstall));
            for piece in &l.pieces {
                let place = fs::one_line(&l.place(piece));
                if piece.fate == Fate::Changed && !l.forced {
                    out.push(match whose {
                        _ if l.is_unowned_link(run, piece) => {
                            let target = run.shown_place(&fs::real(&l.path(run, piece)));
                            let remedy = format!(
                                "it is a link to {target}, so delete the link by hand, and also that file if you don't need it"
                            );
                            changed_warning(id, &place, part, &remedy)
                        }
                        For::Install if !l.declined => edited_warning(id, &place, part, false),
                        _ => changed_warning(
                            id,
                            &place,
                            part,
                            "delete it by hand if you don't need it",
                        ),
                    });
                } else if piece.fate == Fate::OnlyText {
                    out.push(format!(
                        "{id}: {place} ({part}) is left: the file is now the source of the instructions, and has no text outside the blocks of tools; delete the two marker lines of the tool's block to keep its text, or delete the whole block"
                    ));
                } else if piece.fate == Fate::Outside(Limit::Local) {
                    let place = fs::one_line(&l.whole_place(run, piece));
                    let at = run.shown_place(&fs::real(&l.path(run, piece)));
                    out.push(format!(
                        "{id}: {place} ({part}) is left: the tool no longer writes it, but {at} is for your own settings, so the content might be yours; delete it by hand if you don't need it"
                    ));
                } else if piece.fate == Fate::Outside(Limit::Folders) {
                    let place = fs::one_line(&l.whole_place(run, piece));
                    let (at, link) = outside_place(run, l.path(run, piece));
                    out.push(format!(
                        "{id}: {place} ({part}) is left: the tool no longer writes it, but it is outside the folders from which the tool removes old content, at {at}; remove it there by hand{link}"
                    ));
                }
            }
        }
        out
    }

    /// Plans the removal of each leftover that matches the record, except a
    /// member that a changed entry needs. For each part that the run forces,
    /// also plans the removal of each leftover that someone changed and of
    /// each such member. Leaves a block with the only text of the source of the
    /// instructions, even in a part that the run forces. Returns each file that
    /// stays after the removal of a link to it.
    pub(super) fn plan(&self, run: &Run, plan: &mut Plan) -> Result<Vec<Unlinked>> {
        let mut unlinked = Vec::new();
        for l in &self.list {
            let mut ops = Vec::new();
            for piece in l.pieces.iter().filter(|p| l.goes(p)) {
                let path = l.path(run, piece);
                match &piece.what {
                    // No harness writes the file now, so no part that stays
                    // has it.
                    What::File(rel) => {
                        let at = (l.copy.location.as_str(), rel.as_str());
                        let place = remove_part_file(run, plan, &Now::default(), at, false);
                        unlinked.extend(place.map(|place| Unlinked {
                            member: l.member,
                            part: l.part.clone(),
                            path: l.place(piece),
                            place,
                        }));
                    }
                    What::Block => remove_block(plan, &run.markers, path)?,
                    What::External => {
                        let part = run.members[l.member].profile.part(&l.part);
                        if let Some(Kind::External(ext)) = part.map(|p| &p.kind) {
                            plan.removals.push(ext.clone());
                        }
                    }
                    What::Entry(entry) => {
                        ops.push(entry.removal(piece.value.as_ref().unwrap_or(&Value::Null)));
                    }
                }
            }
            if !ops.is_empty() {
                let path = run.cx.path(&l.copy.location);
                remove_entries(plan, path, &l.copy.location, &ops)?;
            }
        }
        Ok(unlinked)
    }
}
