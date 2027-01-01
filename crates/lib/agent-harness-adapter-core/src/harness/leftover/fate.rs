//! The fate of each recorded piece of a part: whether a harness still uses
//! the piece, and whether the piece is still in the files as the tool wrote
//! it.

use std::{
    cell::LazyCell,
    path::{Component, Path, PathBuf},
};

use same_same::Fingerprint;

use super::{Fate, Limit, Now, Piece, What, copies, is_old_file, keep_whole, usual_part};
use crate::{
    fs::{link_chain, read_text, real},
    harness::{
        Part, Scope,
        behind_link::{WHOLE, has_places},
        examine::Examined,
        install::{Member, Run, profile},
        meaning::{self, Vouch},
        merge::{Doc, Entry},
        part::Kind,
        record::{CopyKind, PartCopy, Recorded},
        write::resolved,
    },
    integration::{Integration, Item},
};

/// Whether a run that writes or removes the stale part `e` also removes the
/// entry `what`. The run does so for an entry of a hook event that the tool
/// no longer uses, when a version up to 0.7.1 wrote the part last. The part
/// then matches that version's value, but `what` can have the hash of an
/// earlier value of the entry.
pub(super) fn goes_with(e: &Examined<'_>, what: &What) -> bool {
    let What::Entry(entry) = what else {
        return false;
    };
    let mut unused = e.merged.write.iter().filter(|op| op.expects_nothing());
    unused.any(|op| Entry::of(op).same_place(entry))
}

/// The pieces of `copy`, a copy of the part `name` of `m`, with the fate of
/// each. `held` says whether a piece that no harness writes stays for now, as
/// [`Fate::Held`], unless it is a file that gets [`Fate::Old`]. When `copy` has
/// the files that a version up to 0.7.1 took out of the harness's own table
/// ([`forgotten`](crate::harness::record::Written::forgotten)), the result has
/// only the files that the run removes, or leaves with a warning. The record
/// says nothing else about such a file.
pub(super) fn pieces(
    run: &Run,
    m: &Member,
    now: &Now,
    name: &str,
    copy: &PartCopy,
    held: bool,
) -> Vec<Piece> {
    let has_places = has_places(name, copy.kind);
    let at = run.cx.path(&copy.location);
    let whats: Vec<What> = match &copy.value {
        Recorded::Files(files) => files.keys().cloned().map(What::File).collect(),
        Recorded::One(_) if copy.kind == CopyKind::Merge => {
            copy.entries.iter().cloned().map(What::Entry).collect()
        }
        Recorded::One(_) => vec![What::Block],
    };
    let doc = LazyCell::new(|| {
        let text = read_text(&at).ok().flatten()?;
        Doc::parse(&copy.location, &text).ok()
    });
    let mut out: Vec<Piece> = whats
        .into_iter()
        .map(|what| {
            let path = match &what {
                What::File(rel) => at.join(rel),
                _ => at.clone(),
            };
            let resolved = real(&path);
            let marked = matches!(&what, What::Entry(e) if e.found);
            let mut piece = Piece {
                what,
                fate: Fate::Gone,
                found: String::new(),
                value: None,
            };
            let is_old = || is_old_file(run, m, now, name, copy, &piece.what, &path);
            piece.fate = if marked || now.uses(run, &piece.what, &path, &resolved) {
                Fate::Used
            } else if piece.what == What::Block
                && now.without_text.as_ref() == Some(&resolved)
                && has_own_text(run, &path)
            {
                Fate::OnlyText
            } else if held && !is_old() {
                Fate::Held
            } else if !path.exists() {
                Fate::Gone
            } else if let Some(limit) =
                limit_of(run, m, now, name, (copy, &piece.what), (&path, &resolved))
            {
                match look(run, copy, &path, &doc, &mut piece) {
                    Fate::Gone => Fate::Gone,
                    _ => Fate::Outside(limit),
                }
            } else if has_places
                && !now.unread_agents.contains(&resolved)
                && is_behind(run, copy, &piece.what, &resolved)
            {
                Fate::Behind
            } else if is_old() {
                Fate::Old
            } else {
                look(run, copy, &path, &doc, &mut piece)
            };
            if piece.fate == Fate::Unread && !m.declines(name) {
                piece.fate = Fate::Changed;
            }
            if piece.fate == Fate::Changed && is_vouched_for(run, &piece, has_places, &resolved) {
                piece.fate = Fate::Clean;
            }
            // An earlier version also recorded a file of the user's when the
            // file already had the text that the version would write. So an
            // unforced run removes such a file only when the source still has
            // an agent with the same text.
            if piece.fate == Fate::Clean
                && now.unread_agents.contains(&resolved)
                && !run.repeats_an_agent(&piece.found)
            {
                piece.fate = Fate::Changed;
            }
            piece
        })
        .collect();
    keep_whole(m, name, &mut out);
    let written = run.record.written(&m.table, name);
    if written.is_some_and(|w| w.forgotten.as_ref() == Some(copy)) {
        out.retain(|p| matches!(p.fate, Fate::Clean | Fate::Old | Fate::Outside(_)));
    }
    let changed: Vec<What> = out
        .iter()
        .filter(|p| p.fate == Fate::Changed)
        .map(|p| p.what.clone())
        .collect();
    for piece in out.iter_mut().filter(|p| p.fate == Fate::Clean) {
        let needs = |what: &What| match (&piece.what, what) {
            (What::Entry(member), What::Entry(entry)) => member.is_needed_by(entry),
            _ => false,
        };
        if changed.iter().any(needs) {
            piece.fate = Fate::Needed;
        }
    }
    out
}

/// Whether an operation of the part `e` for a hook event that the tool no
/// longer uses removes all of the entry `what`, because the operation's own
/// match finds everything that the match in the record finds. The record can
/// come from someone else, so a match that only the record has doesn't count.
pub(super) fn is_removed_by(e: &Examined<'_>, what: &What) -> bool {
    let What::Entry(entry) = what else {
        return false;
    };
    let mut unused = e.merged.write.iter().filter(|op| op.expects_nothing());
    unused.any(|op| Entry::of(op).same_place(entry) && entry.widen(op) == *op)
}

/// Why the library doesn't remove `piece`, a leftover of a copy of the part
/// `name` of `m`, given with that copy. The leftover is at `path`, which leads
/// to `place` when its symbolic links are resolved. `None` when the library can
/// remove the leftover. A place outside the folders from which the library
/// removes leftovers gives [`Limit::Folders`], even for a local file.
fn limit_of(
    run: &Run,
    m: &Member,
    now: &Now,
    name: &str,
    piece: (&PartCopy, &What),
    (path, place): (&Path, &PathBuf),
) -> Option<Limit> {
    if !is_inside(run, m, now, piece, place) && !is_declined_place(run, m, name, place) {
        return Some(Limit::Folders);
    }
    let limit = run.limit_at(path, place);
    limit.filter(|_| !is_in_the_items_folder(run, m, name, piece, place))
}

impl Run {
    /// Why content that only the record gives as the tool's can be the user's
    /// own, in the file at `path`, which leads to `place` when its symbolic links
    /// are resolved. `None` when the record is enough, which is so at the user
    /// scope, where the record is the user's own, and in each file of the
    /// project's repository except, at the project scope, one for the user's own
    /// local settings ([`is_local`]).
    pub(in crate::harness) fn limit_at(&self, path: &Path, place: &Path) -> Option<Limit> {
        let is_inside = place.starts_with(real(&self.cx.root))
            || self.limit().is_none_or(|b| b.contains(place));
        if !is_inside {
            Some(Limit::Folders)
        } else if self.cx.scope == Scope::Project && is_local(path, place) {
            Some(Limit::Local)
        } else {
            None
        }
    }

    /// Why the file `rel` of the file part `name` at `location` can be the user's
    /// own, whatever the record lists ([`Run::limit_at`]). The name of a file in
    /// the folder of an item is no such reason ([`is_in_folder`]).
    pub(in crate::harness) fn limit_of_file(
        &self,
        name: &str,
        location: &str,
        rel: &str,
    ) -> Option<Limit> {
        let path = self.file(location, rel);
        let place = resolved(&path);
        let limit = self.limit_at(&path, &place);
        limit
            .filter(|_| name.parse::<Item>().is_err() || !is_in_folder(self, location, rel, &place))
    }
}

/// Whether `place` is the file `rel` in the folder at `location`, with no
/// symbolic link below the root on the way to the file.
fn is_in_folder(run: &Run, location: &str, rel: &str, place: &Path) -> bool {
    place == real(&run.cx.root).join(location).join(rel)
}

/// Whether the file at `path`, which leads to `place` when its symbolic links
/// are resolved, is for the user's own local settings. Git normally ignores
/// such a file, so its entries can be the user's own, and a record in a clone
/// could list one of them. The function recognises the file by its name, such
/// as `settings.local.json`, even when only `path`, or a link to which `path`
/// leads, has such a name. A record can give the local file of any agent in any
/// directory, so a list of locations would leave some out.
fn is_local(path: &Path, place: &Path) -> bool {
    let has_name = |path: &Path| {
        // Some file systems ignore the case of a name.
        let name = path.file_name().unwrap_or_default().to_ascii_lowercase();
        name.to_string_lossy().contains(".local.")
    };
    // On Windows, `path` can have a short name, such as `SETTIN~1.JSO`, and
    // only `place` then has the whole name.
    has_name(path) || has_name(place) || link_chain(path).iter().any(|link| has_name(link))
}

/// Whether `what`, a leftover of `copy` at `place`, is a file in the folder in
/// which the harness of `m` has the item `name`, such as a file of a skill. An
/// agent has no settings there, so the name of the file says nothing. `false`
/// when a symbolic link below the root is on the way to the file, because the
/// link can lead out of the folder.
fn is_in_the_items_folder(
    run: &Run,
    m: &Member,
    name: &str,
    (copy, what): (&PartCopy, &What),
    place: &Path,
) -> bool {
    let (What::File(rel), Ok(item)) = (what, name.parse::<Item>()) else {
        return false;
    };
    is_in_folder(run, &copy.location, rel, place)
        && usual_part(run, m, item).is_some_and(|p| p.location() == copy.location)
}

/// Whether `place` is where the harness of `m` would have its part `name`, which
/// the user declined. The harness then gives the place, and not only the record,
/// but the limit of a project's config still applies.
fn is_declined_place(run: &Run, m: &Member, name: &str, place: &Path) -> bool {
    let part = m.profile.part(name).filter(|_| m.declines(name));
    part.is_some_and(|p| place.starts_with(real(&run.cx.path(&p.location()))))
        && run.limit().is_none_or(|b| b.contains(place))
}

/// Whether the library can remove `what`, a leftover of `copy` in the harness of
/// `m`, at `path`, whose symbolic links are resolved. At the project and the
/// local scope, the record and the links can come from someone else, so a place
/// outside the root must be in the project's repository, and the tool must have
/// a part there now. At the user scope, the record and the links are the user's
/// own, so a path without a `..` below the home directory, or below a folder
/// that a variable gives, can lead anywhere.
fn is_inside(
    run: &Run,
    m: &Member,
    now: &Now,
    (copy, what): (&PartCopy, &What),
    path: &PathBuf,
) -> bool {
    if path.starts_with(real(&run.cx.root)) {
        return true;
    }
    let is_used = now.is_at(path) || now.in_place.contains(path);
    if run.cx.scope != Scope::User {
        return is_used && run.limit().is_none_or(|b| b.contains(path));
    }
    let mut given = run.cx.given_path(&copy.location);
    if let What::File(rel) = what {
        given.push(rel);
    }
    let is_below = |dir: &Path| {
        path.starts_with(real(dir))
            || (given.starts_with(dir) && !given.components().any(|c| c == Component::ParentDir))
    };
    is_used || is_below(&run.cx.root) || m.folders.given().any(is_below)
}

/// Whether the tool's block in the file at `path` contains text other than a
/// harness's reference to a source of the instructions, either the present
/// source or a former one ([`is_reference`]). `false` when the library can't
/// read the file or finds no block in it.
fn has_own_text(run: &Run, path: &Path) -> bool {
    let text = read_text(path).ok().flatten();
    let Some(block) = text.and_then(|t| run.markers.find(&t)) else {
        return false;
    };
    let block = block.trim();
    !block.is_empty()
        && !run
            .members
            .iter()
            .any(|m| is_reference(run, m, path, block))
}

/// Whether `text` has the form of the line with which the harness of `m` refers
/// to a source of the instructions, such as `@AGENTS.md`, whichever file the
/// source is. The function compares `text` with the line that the harness
/// renders for an example of a source. Where that line has the example's path,
/// `text` can have any path without whitespace. `false` when the harness
/// doesn't write such a line to the file at `path`, because the same line is
/// then the user's text.
fn is_reference(run: &Run, m: &Member, path: &Path, text: &str) -> bool {
    const EXAMPLE: &str = "example.md";
    let integration = Integration::instructions_in(run.cx.root.join(EXAMPLE));
    let rendered = profile(m.harness.as_ref(), &integration, &run.context(m));
    let Ok((profile, _)) = rendered else {
        return false;
    };
    let line = profile.part(Item::Instructions.as_str()).and_then(|part| {
        let is_here = real(&run.cx.path(&part.location())) == real(path);
        match &part.kind {
            Kind::Region { block, .. } if is_here => block.trim().split_once(EXAMPLE),
            _ => None,
        }
    });
    let source = line.and_then(|(before, after)| {
        let rest = text.strip_prefix(before)?;
        rest.strip_suffix(after)
    });
    source.is_some_and(|s| !s.is_empty() && !s.contains(char::is_whitespace))
}

/// The fate of `piece`, a piece of `copy`, from what the file at `path`
/// contains: gone, clean, changed, or unread. Puts the text and the value found
/// in `piece`. `doc` is the parsed file of a merge part, which is read only when the
/// piece is an entry.
fn look(
    run: &Run,
    copy: &PartCopy,
    path: &Path,
    doc: &LazyCell<Option<Doc>, impl FnOnce() -> Option<Doc>>,
    piece: &mut Piece,
) -> Fate {
    let is = |recorded: &str, print: &same_same::Fingerprint| {
        if meaning::vouch(recorded, print, None) == Vouch::Holds {
            Fate::Clean
        } else {
            Fate::Changed
        }
    };
    match (&piece.what, &copy.value) {
        (What::File(rel), Recorded::Files(files)) => match read_text(path) {
            Ok(Some(text)) => {
                let fate = is(&files[rel], &meaning::file(rel, &text));
                piece.found = text;
                fate
            }
            Ok(None) => Fate::Gone,
            Err(_) => Fate::Unread,
        },
        (What::Block, Recorded::One(value)) => match read_text(path) {
            Ok(text) => match text.and_then(|t| run.markers.find(&t)) {
                Some(block) => {
                    let fate = is(value, &meaning::block(&copy.location, &block));
                    piece.found = block;
                    fate
                }
                None => Fate::Gone,
            },
            Err(_) => Fate::Unread,
        },
        (What::Entry(entry), _) => {
            let Some(doc) = &**doc else {
                return Fate::Unread;
            };
            let Some(value) = entry.find(doc) else {
                return Fate::Gone;
            };
            let fate = if entry.matches(&value) {
                Fate::Clean
            } else {
                Fate::Changed
            };
            piece.found = serde_json::to_string_pretty(&value).unwrap_or_default() + "\n";
            piece.value = Some(value);
            fate
        }
        _ => Fate::Gone,
    }
}

/// The path, in the part, of the file that contains `what`.
fn file_of(what: &What) -> &str {
    match what {
        What::File(rel) => rel,
        _ => WHOLE,
    }
}

/// Whether the path of `what`, a file or an MCP server of `copy`, leads through
/// a link to `place`, and no table of the record lists `what` there.
fn is_behind(run: &Run, copy: &PartCopy, what: &What, place: &Path) -> bool {
    let is_elsewhere = run.linked(&copy.location, file_of(what)).is_some()
        && !run.is_listed(copy, file_of(what), place);
    is_elsewhere
        && match what {
            What::File(_) => run.files_listed_at(place).next().is_none(),
            What::Entry(entry) => !any_copy(run, |c| {
                let mut entries = c.entries.iter().filter(|e| !e.found);
                matches!(c.value, Recorded::One(_))
                    && entries.any(|e| e.same_place(entry))
                    && run.is_listed(c, WHOLE, place)
            }),
            What::Block | What::External => true,
        }
}

/// The copies that the tables of the record list. When the tool no longer
/// declares a part, a table with only a value for it, from a version up to
/// 0.7.1, gives no copy, because the record doesn't give the part's place.
pub(in crate::harness) fn every_copy(run: &Run) -> impl Iterator<Item = PartCopy> {
    run.record.harnesses.iter().flat_map(move |(table, parts)| {
        let member = run.members.iter().find(|m| m.table == *table);
        parts.iter().flat_map(move |(name, value)| {
            let part: Option<&Part> = member.and_then(|m| m.profile.part(name));
            copies(run, table, name, value, part)
        })
    })
}

/// Whether a copy listed by any table of the record passes `test`
/// ([`every_copy`]).
pub(super) fn any_copy(run: &Run, test: impl Fn(&PartCopy) -> bool) -> bool {
    every_copy(run).any(|copy| test(&copy))
}

/// Whether any table of the record vouches for what the run found of `piece`.
/// `path` is the path of the piece's file, whose symbolic links are resolved.
/// An install into another harness can have written the piece last, and only
/// that harness's table then has the value of the present content.
/// `has_places` says whether the record gives the places of the files of the
/// piece's part ([`has_places`]).
fn is_vouched_for(run: &Run, piece: &Piece, has_places: bool, path: &Path) -> bool {
    let holds =
        |recorded: &str, print: &Fingerprint| meaning::vouch(recorded, print, None) == Vouch::Holds;
    // No table vouches for an empty text, because the text is also empty when
    // the run couldn't read the file.
    if piece.found.is_empty() {
        return false;
    }
    if matches!(piece.what, What::File(_)) {
        return run.files_listed_at(path).any(|f| f.has(&piece.found));
    }
    let vouches = |copy: &PartCopy| {
        let at = run.cx.path(&copy.location);
        match (&piece.what, &copy.value) {
            (What::Block, Recorded::One(value)) => {
                copy.kind == CopyKind::Region
                    && real(&at) == path
                    && holds(value, &meaning::block(&copy.location, &piece.found))
            }
            (What::Entry(entry), _) => {
                let same = |e: &&Entry| e.same_place(entry) && !e.found;
                let matches = |e: &Entry| piece.value.as_ref().is_some_and(|v| e.matches(v));
                let is_here = if has_places {
                    run.is_listed(copy, WHOLE, path)
                } else {
                    real(&at) == path
                };
                is_here && copy.entries.iter().filter(same).any(matches)
            }
            _ => false,
        }
    };
    any_copy(run, vouches)
}
