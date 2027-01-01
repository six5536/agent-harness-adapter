//! The harnesses that find an item's source through a symbolic link, such as
//! `.claude/skills` that leads to `.agents/skills`. The library writes no file
//! that such a harness finds in the source, and never treats the user's files
//! behind the link as copies that it wrote. The module also finds the files that
//! are their own sources, and takes them out of the record.

use std::path::{Path, PathBuf};

use crate::{
    eol::normalise,
    fs::{one_line, place, read_text, real, shown},
    harness::{
        Context, Harness, Part, Reads, State,
        examine::Examined,
        install::{Covered, Run},
        merge::Entry,
        part::Kind,
        record::{PartCopy, Record, Recorded},
        write::Plan,
    },
    integration::{DISPATCH, HOOKS, Integration, Item, SERVERS, SourceFile, SourceFiles},
    jsonc::without_mark,
};

/// Whether the harness of `cx` finds the source's file `rel` of `item` under
/// one of the names `names` in its directory `dir`: the directory leads to the
/// source, or the file there leads to the source's file.
pub(crate) fn finds(
    integration: &Integration,
    cx: &Context,
    (item, rel): (Item, &str),
    dir: &str,
    names: &[&str],
) -> bool {
    let Some(source) = integration.source(item) else {
        return false;
    };
    let at = cx.path(dir);
    let mut files = integration.source_files().iter();
    files
        .find(|f| f.item == item && f.rel == rel && f.is_used)
        .is_some_and(|f| {
            real(&at) == real(&source.path) || names.iter().any(|n| real(&at.join(n)) == f.path)
        })
}

/// `part` without each file that the harness finds in a source of
/// `integration` ([`finds`]). When the harness finds every file there, the part
/// has no files left. Also leaves out each skill, agent, or other file whose
/// place leads through a link to the wrong place in a source ([`wrong_link`]),
/// and returns these links.
pub(super) fn without_source_files(
    mut part: Part,
    integration: &Integration,
    cx: &Context,
) -> (Part, Vec<String>) {
    let item = part.name().parse::<Item>().ok();
    let (Kind::Files { dir, files }, Some(item)) = (&mut part.kind, item) else {
        return (part, Vec::new());
    };
    files.retain(|(rel, _)| !finds(integration, cx, (item, rel), dir, &[rel]));
    let own = integration.source(item);
    let is_own = own.is_some_and(|s| real(&cx.path(dir)) == real(&s.path));
    // A skill is a directory, and an agent a file.
    let first = |rel: &str| rel.split('/').next().unwrap_or(rel).to_string();
    let read = integration.source_files();
    let skill_of = |rel: &str| {
        let mut files = read.iter().filter(|f| f.item == item && f.is_used);
        files.find(|f| f.rel == rel)?.skill.as_deref()
    };
    let mut others = Vec::new();
    let mut links = Vec::new();
    for (rel, _) in files.iter() {
        let file = format!("{dir}/{rel}");
        if let Some(link) = wrong_link(integration, cx, &file, is_own, skill_of(rel)) {
            others.push(first(rel));
            if !links.contains(&link) {
                links.push(link);
            }
        }
    }
    files.retain(|(rel, _)| !others.contains(&first(rel)));
    (part, links)
}

/// The link through which `file`, a file of a part, leads to the wrong place in
/// a source: to a file of the source, into a skill, or to a place where the
/// library would read the file as a skill or an agent of the user's. In the
/// last two cases, only a link from outside the skill or the source counts,
/// because a skill or a source can contain the whole project. When the part's
/// directory leads to the part's own source (`is_own`), the place of a new
/// skill or agent there isn't wrong. A link to a place in `skill`, the
/// directory of the file's own skill, always counts, because the next run would
/// read the copy there as part of the skill, and copy it again.
fn wrong_link(
    integration: &Integration,
    cx: &Context,
    file: &str,
    is_own: bool,
    skill: Option<&Path>,
) -> Option<String> {
    let path = cx.path(file);
    let links: Vec<(&str, PathBuf)> = file
        .match_indices('/')
        .map(|(i, _)| &file[..i])
        .chain([file])
        .filter(|at| !at.is_empty() && cx.path(at).is_symlink())
        .filter_map(|at| Some((at, real(cx.path(at).parent()?))))
        .collect();
    let last = links.last()?;
    // Follows a link whose target doesn't exist too.
    let to = place(&path)?;
    let read = integration.source_files();
    let roots = std::slice::from_ref(&cx.root);
    let is_in_itself = skill.is_some_and(|dir| to.starts_with(dir));
    if is_in_itself || read.iter().any(|f| f.is_at(roots, &path, &to)) {
        return Some(last.0.to_string());
    }
    let mut around: Vec<PathBuf> = read.iter().filter_map(|f| f.skill.clone()).collect();
    around.dedup();
    if let Some(source) = integration.source(Item::Skills).filter(|_| !is_own) {
        let source = real(&source.path);
        let skill = to.parent().filter(|_| to.ends_with("SKILL.md"));
        if skill.and_then(Path::parent) == Some(&source) {
            around.push(source);
        }
    }
    if let Some(source) = integration.source(Item::Agents).filter(|_| !is_own) {
        let source = real(&source.path);
        if to.extension().is_some_and(|e| e == "md") && to.parent() == Some(&source) {
            around.push(source);
        }
    }
    around
        .iter()
        .filter(|dir| to.starts_with(dir))
        .find_map(|dir| {
            let mut from_outside = links.iter().rev().filter(|(_, at)| !at.starts_with(dir));
            from_outside.next().map(|(at, _)| (*at).to_string())
        })
}

/// A location from which a member of a run loads an item.
pub(super) struct Loaded {
    pub(super) member: usize,
    pub(super) location: String,
    /// Whether the member writes files there.
    pub(super) is_written: bool,
    /// Whether the location comes from the choice of the shared locations,
    /// which also gives the warnings about two such locations.
    pub(super) is_chosen: bool,
    /// The location of the member's own file, for hooks that are in place
    /// because the file is a link to their source. Another harness that loads
    /// this file runs the hooks of the source from it.
    pub(super) link: Option<String>,
}

impl Loaded {
    /// Where `member` loads `part`: from the place in `covered`, or else from
    /// the member's own files.
    pub(super) fn new(
        member: usize,
        part: &Part,
        covered: Option<&Covered>,
        is_chosen: bool,
    ) -> Self {
        Loaded {
            member,
            location: covered.map_or_else(|| part.location(), |c| c.location.clone()),
            is_written: covered.is_none(),
            is_chosen,
            link: None,
        }
    }
}

/// Whether two texts are the same apart from the line ends and a byte order mark
/// at the start, which the library leaves out of a copy.
fn has_same_lines(a: &str, b: &str) -> bool {
    normalise(without_mark(a)) == normalise(without_mark(b))
}

/// What [`Run::is_own_source`] gives for `integration`.
fn is_own_source(
    integration: &Integration,
    harness: &str,
    part: &str,
    (rel, text): (&str, &str),
    path: &Path,
) -> bool {
    let place = real(path);
    let files = integration.text_files(harness, part, Some(rel));
    files.iter().any(|f| real(&f.path) == place)
        && read_text(path).is_ok_and(|there| there.is_some_and(|t| has_same_lines(&t, text)))
}

/// What [`Run::own_sources`] gives for `integration`, with the paths of `cx`.
pub(super) fn own_sources(
    integration: &Integration,
    cx: &Context,
    harness: &str,
    part: &Part,
) -> Vec<String> {
    let Kind::Files { dir, files } = &part.kind else {
        return Vec::new();
    };
    let at = cx.path(dir);
    let own = files.iter().filter(|(rel, text)| {
        is_own_source(
            integration,
            harness,
            part.name(),
            (rel, text),
            &at.join(rel),
        )
    });
    own.map(|(rel, _)| rel.clone()).collect()
}

impl Run {
    /// The location of the source of `item`, as the result shows it, when the
    /// harness with `part` for the item finds the source through a link. The
    /// link is at the part's own location or at one of the locations that the
    /// harness always loads, which `reads` gives. For the skills and the
    /// agents, the source must also have each file of the part under the same
    /// name. For the hooks, the part's entries must be where the library reads
    /// the source ([`Run::is_in_hooks_source`]), whether or not the harness can
    /// run the hooks in the source's form ([`Run::source_warning`]), because a
    /// dispatch hook in the source would start itself.
    /// `None` for the MCP servers, because most harnesses need a format other
    /// than the source's.
    pub(super) fn linked_source(&self, item: Item, part: &Part, reads: &Reads) -> Option<String> {
        match item {
            Item::Instructions | Item::Skills | Item::Agents => {}
            Item::Hooks if self.is_in_hooks_source(part) => {}
            _ => return None,
        }
        let source = &self.integration.source(item)?.path;
        let at = shown(&self.cx.root, source);
        let place = real(source);
        // The choice of the shared locations handles a harness that loads the
        // source by the source's own path.
        let leads_there = |l: &String| *l != at && real(&self.cx.path(l)) == place;
        let loads = || reads.always.iter().any(leads_there);
        let finds_each = |files: &[(String, String)]| {
            let has =
                |l: &str, rel: &str| finds(&self.integration, &self.cx, (item, rel), l, &[rel]);
            let mut always = reads.always.iter().filter(|l| **l != at);
            always.any(|l| files.iter().all(|(rel, _)| has(l, rel)))
        };
        let is_found = match &part.kind {
            // `without_source_files` took out every file, because the harness
            // finds each one in the source.
            Kind::Files { dir, files } if files.is_empty() => *dir != at,
            Kind::Files { files, .. } => finds_each(files),
            Kind::Region { file, .. } => leads_there(file) || loads(),
            Kind::Merge { .. } => loads(),
            Kind::External(_) => false,
        };
        is_found.then_some(at)
    }

    /// The warnings about `item` for the harnesses named by the user: one for
    /// each harness that might load two of the locations `loaded`, at least one
    /// of which the choice of the shared locations didn't give, or that writes
    /// its own hooks and might also load another harness's link to their source,
    /// and one for each link of a harness that leads to the wrong place in a
    /// source.
    pub(super) fn link_warnings(&self, item: Item, loaded: &[Loaded]) -> Vec<String> {
        let mut out = Vec::new();
        for own in loaded.iter().filter(|l| self.members[l.member].named) {
            let m = &self.members[own.member];
            let is_second = |l: &&Loaded| {
                l.is_written
                    && !(l.is_chosen && own.is_chosen)
                    && l.location != own.location
                    && m.reads[&item].may_load(&l.location)
            };
            let mut places = vec![own.location.as_str()];
            for l in loaded.iter().filter(is_second) {
                if !places.contains(&l.location.as_str()) {
                    places.push(&l.location);
                }
            }
            let links = loaded.iter().filter_map(|l| l.link.as_deref());
            places.extend(links.filter(|l| own.is_written && m.reads[&item].may_load(l)));
            if places.len() > 1 {
                let (id, places) = (m.harness.id(), places.join(", "));
                out.push(format!("{id} might load the {item} twice: {places}"));
            }
        }
        for m in self.members.iter().filter(|m| m.named) {
            for (part, link) in m.profile.other_links() {
                if part == item.as_str() && !m.declined.contains(part) {
                    let (id, link) = (m.harness.id(), one_line(link));
                    out.push(format!(
                        "{id}: {link} ({item}) leads to the wrong place in your sources, so nothing is written there; delete the link by hand, and install again"
                    ));
                }
            }
        }
        out
    }

    /// The files from which the library reads the items and their texts, and the
    /// documents beside the agents, which are the user's own too. Leaves out a
    /// source of the instructions that gives no text, because the library reads
    /// nothing from it, and each file of a raw part, because the tool writes the
    /// file.
    pub(super) fn source_files(&self) -> SourceFiles {
        let integration = &self.integration;
        let has_text = integration.instructions_block().is_some();
        let files = integration.source_files().iter().cloned();
        let mut raw = Vec::new();
        for part in self.members.iter().flat_map(|m| m.profile.parts()) {
            if let (Kind::Files { dir, files }, Err(())) = (&part.kind, part.name().parse::<Item>())
            {
                let at = self.cx.path(dir);
                raw.extend(files.iter().map(|(rel, _)| real(&at.join(rel))));
            }
        }
        [Item::Instructions, Item::Hooks, Item::Mcp]
            .into_iter()
            .filter(|i| *i != Item::Instructions || has_text)
            .filter_map(|i| Some(SourceFile::whole(i, &integration.source(i)?.path)))
            .chain(files)
            .chain(integration.documents().iter().cloned())
            .chain(integration.given_files())
            .filter(|f| !raw.contains(&f.path))
            .collect()
    }

    /// Whether `text` is the text of an agent read by the library, as the
    /// library writes it for a harness that takes the agent's file unchanged.
    /// The comparison is that of [`has_same_lines`].
    pub(super) fn repeats_an_agent(&self, text: &str) -> bool {
        let mut agents = self.integration.agents().iter();
        agents.any(|a| has_same_lines(&a.to_markdown(&[]), text))
    }

    /// Whether the file `rel` of the file part `part` of `harness` is its own
    /// source: whether the setup takes the file's text from the file at `path`
    /// itself, and that file already contains `text`, the text that the library
    /// would write there, by the comparison of [`has_same_lines`].
    pub(super) fn is_own_source(
        &self,
        harness: &str,
        part: &str,
        file: (&str, &str),
        path: &Path,
    ) -> bool {
        is_own_source(&self.integration, harness, part, file, path)
    }

    /// The files of `part`, a part of `harness`, that are their own sources
    /// ([`Run::is_own_source`]), by their paths in the part.
    pub(super) fn own_sources(&self, harness: &str, part: &Part) -> Vec<String> {
        own_sources(&self.integration, &self.cx, harness, part)
    }

    /// Takes each file that is its own source, and each file from which the
    /// library reads an item or its text, out of every table of `record`.
    /// Otherwise, a run would remove the file after the setup no longer gives
    /// it, although the file can be the user's only copy. A run calls this
    /// function after every other change to the record, because several
    /// functions add files to the record.
    pub(super) fn forget_own_sources(&self, plan: &Plan, record: &mut Record) {
        let members = self.members.iter();
        let members = members.map(|m| (m.harness.id(), &m.table, Some(&m.profile)));
        let elsewhere = self.elsewhere.iter();
        let elsewhere = elsewhere.map(|e| (e.harness.as_str(), &e.table, e.profile.as_ref()));
        let users: Vec<_> = members.chain(elsewhere).collect();
        let mut own = Vec::new();
        for (harness, _, profile) in &users {
            for part in profile.iter().flat_map(|p| p.parts()) {
                let at = self.cx.path(&part.location());
                let files = self.own_sources(harness, part).into_iter();
                own.extend(files.map(|rel| real(&at.join(rel))));
            }
        }
        let is_own = |location: &str, rel: &str| {
            let path = self.cx.path(location).join(rel);
            own.contains(&real(&path)) || plan.is_source_file(&path)
        };
        let listed: Vec<(String, String)> = record
            .harnesses
            .iter()
            .flat_map(|(table, parts)| parts.keys().map(|p| (table.clone(), p.clone())))
            .collect();
        for (table, name) in listed {
            if let Some(written) = record.written(&table, &name) {
                let copies: Vec<PartCopy> = written.copies().cloned().collect();
                let left = copies.iter().cloned().filter_map(|mut copy| {
                    let Recorded::Files(files) = &mut copy.value else {
                        return Some(copy);
                    };
                    files.retain(|rel, _| !is_own(&copy.location, rel));
                    (!files.is_empty()).then_some(copy)
                });
                let left: Vec<PartCopy> = left.collect();
                if left != copies {
                    record.replace(&table, &name, left);
                }
                record.drop_forgotten(&table, &name, is_own);
                continue;
            }
            // A value of a version up to 0.7.1 has no location, so the files
            // are where the harness has the part now.
            let user = users.iter().find(|(_, t, _)| **t == table);
            let part = user.and_then(|(.., profile)| profile.as_ref()?.part(&name));
            let Some(Recorded::Files(files)) = record.value(&table, &name) else {
                continue;
            };
            let Some(part) = part else { continue };
            let (at, mut left) = (part.location(), files.clone());
            left.retain(|rel, _| !is_own(&at, rel));
            if left.is_empty() {
                record.forget(&table, &name);
            } else if left.len() < files.len() {
                record.put_value(&table, &name, Recorded::Files(left));
            }
        }
    }

    /// The Markdown files in the agents' source from which the library reads no
    /// agent, usually because another file gives the same agent. Each path has
    /// every link resolved. An earlier version wrote such a copy through a
    /// link. Leaves out the documents, because no version wrote one as a copy.
    pub(super) fn unread_agents(&self) -> Vec<PathBuf> {
        let Some(source) = self.integration.source(Item::Agents) else {
            return Vec::new();
        };
        let read = self.source_files();
        let entries = std::fs::read_dir(&source.path).into_iter().flatten();
        entries
            .filter_map(|e| Some(real(&e.ok()?.path())))
            .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "md"))
            .filter(|p| !read.has(p))
            .collect()
    }

    /// Whether `part` is the MCP servers of a harness, in the object from which
    /// the library reads the servers, so that every entry of the part is the
    /// user's. `false` for a harness that has its servers in another object of
    /// the same file, such as `mcp` in OpenCode, because the entries there are
    /// copies written by the library.
    pub(super) fn is_in_servers_source(&self, part: &Part) -> bool {
        let Kind::Merge { ops, .. } = &part.kind else {
            return false;
        };
        let mut entries = ops.iter().map(Entry::of);
        entries.any(|e| e.is_in_object(SERVERS))
            && self.is_servers_source(part.name(), &part.location())
    }

    /// Whether the library reads `entry`, an entry of the file at `path`, as a
    /// hook or an MCP server of the user's, or as a part of one. This is so when
    /// the file is the source of the hooks or of the servers, and the entry is
    /// the object from which the library reads them, or is in that object at any
    /// depth. `false` for every other entry of a source, such as a permission in
    /// a `.claude/settings.json` that is the source of the hooks. Also `false`
    /// for the dispatch hooks, which an earlier version wrote to the source
    /// through a link, and which would start themselves there, and for the
    /// tool's other hooks with the same entry in the record. `path` has every
    /// symbolic link resolved.
    pub(super) fn is_read_entry(&self, entry: &Entry, path: &Path) -> bool {
        let is_source = |item| {
            let source = self.integration.source(item);
            source.is_some_and(|s| real(&s.path) == path)
        };
        (entry.is_in_member(HOOKS) && is_source(Item::Hooks) && !entry.is_dispatch())
            || (entry.is_in_member(SERVERS) && is_source(Item::Mcp))
    }

    /// Whether `name` is the name of the MCP servers' part, and `location`
    /// leads to the file from which the library reads the servers.
    pub(super) fn is_servers_source(&self, name: &str, location: &str) -> bool {
        let source = self.integration.source(Item::Mcp);
        name == Item::Mcp.as_str()
            && source.is_some_and(|s| real(&s.path) == real(&self.cx.path(location)))
    }

    /// Whether `part` is the hooks of a harness, in the object from which the
    /// library reads the hooks. `false` for a harness that has its events
    /// elsewhere in the same file, such as at the top in Factory Droid's
    /// `.factory/hooks.json`, because the library doesn't read the hooks there.
    fn is_in_hooks_source(&self, part: &Part) -> bool {
        let Kind::Merge { ops, .. } = &part.kind else {
            return false;
        };
        let source = self.integration.source(Item::Hooks);
        part.name() == Item::Hooks.as_str()
            && ops.iter().any(|op| Entry::of(op).is_in_member(HOOKS))
            && source.is_some_and(|s| real(&s.path) == real(&self.cx.path(&part.location())))
    }

    /// Whether the setup gives `harness` items of the kind `item` that the
    /// item's source doesn't have, such as those that the tool declares itself.
    /// Leaves out each hook that the harness's files never get, because a note
    /// says so ([`Missed`](crate::harness::missed::Missed)). `false` for the
    /// instructions, which are one text.
    fn has_items_beside_source(&self, harness: &dyn Harness, item: Item) -> bool {
        let integration = &self.integration;
        let lacks = |name: &str| !integration.is_in_source(item, name);
        match item {
            Item::Hooks => integration.hooks().iter().any(|h| {
                !h.template().contains(DISPATCH)
                    && harness.hook_events().contains(&h.event())
                    && !h.left_out_by(harness)
                    && !integration.has_hook_in_source(h.event(), &h.command(harness.id()))
            }),
            Item::Mcp => integration.mcp_servers().iter().any(|s| lacks(s.name())),
            Item::Skills => integration.skills().iter().any(|s| lacks(s.name())),
            Item::Agents => integration.agents().iter().any(|a| lacks(a.name())),
            _ => false,
        }
    }

    /// What the harness of `e` lacks when its own file for `item`, the hooks or
    /// the MCP servers, is the source under another path: the setup's items that
    /// the source doesn't have, or else a form of the items that the harness can
    /// read or run. A harness can run the hooks of the source when it has Claude
    /// Code's names for the tools, which the matchers there have. `None` when it
    /// lacks nothing, and for every other part.
    fn lack_behind_link(&self, e: &Examined<'_>) -> Option<(Item, String)> {
        const TOOL: &str = "Bash";
        let harness = self.members[e.member].harness.as_ref();
        let id = harness.id();
        let (item, can_read, form) =
            if e.state == State::Edited && self.is_in_servers_source(e.part) {
                (Item::Mcp, false, "read the servers in this form")
            } else if e.in_place
                && self.is_in_hooks_source(e.part)
                && self.sources.get(&Item::Hooks) != Some(&e.part.location())
            {
                let can_run = harness.tool_matcher(TOOL).as_deref() == Some(TOOL);
                (Item::Hooks, can_run, "run the hooks in this form")
            } else {
                return None;
            };
        if self.has_items_beside_source(harness, item) {
            return Some((item, self.lack_of_items(id, item)));
        }
        (!can_read).then(|| (item, format!("{id} might not be able to {form}")))
    }

    /// The text that the harness `id` lacks the setup's items of the kind `item`
    /// that the source doesn't have.
    fn lack_of_items(&self, id: &str, item: Item) -> String {
        let items = plural(item);
        format!("{id} doesn't get the other {items} of {}", self.cx.tool)
    }

    /// The warnings about `item` for the harnesses named by the user: one for
    /// each harness that loads the source by the source's own path, and so lacks
    /// the setup's items that the source doesn't have. An install can't add them
    /// for that harness, because the library would then read them as the user's.
    /// A harness lacks nothing when another harness writes the items to a
    /// location that the harness always loads, or as files through a link into
    /// the source. `loaded` is where each harness loads the item.
    pub(super) fn beside_source_warnings(&self, item: Item, loaded: &[Loaded]) -> Vec<String> {
        let (Some(source), Some(at)) = (self.sources.get(&item), self.integration.source(item))
        else {
            return Vec::new();
        };
        let place = real(&at.path);
        let is_files = matches!(item, Item::Skills | Item::Agents);
        let gets = |own: &Loaded| {
            let reads = &self.members[own.member].reads[&item];
            loaded.iter().filter(|l| l.is_written).any(|l| {
                // No run adds a hook or an MCP server to the source.
                let is_source = real(&self.cx.path(&l.location)) == place;
                (is_source && is_files) || (!is_source && reads.loads(&l.location))
            })
        };
        let is_named = |l: &&Loaded| self.members[l.member].named;
        let in_source = loaded.iter().filter(is_named).filter(|l| {
            let m = &self.members[l.member];
            l.link.is_none()
                && !l.is_written
                && l.location == *source
                && self.has_items_beside_source(m.harness.as_ref(), item)
                && !gets(l)
        });
        let (items, source) = (plural(item), one_line(source));
        let place = if is_files { "directory" } else { "file" };
        in_source
            .map(|l| {
                let id = self.members[l.member].harness.id();
                let lack = self.lack_of_items(id, item);
                format!(
                    "{id}: {source} ({item}) is the source of your {items}, so nothing is written there, even with --force, and {lack}: move your {items} to a {place} that {id} doesn't load, use that {place} as the source, and install again"
                )
            })
            .collect()
    }

    /// The warning about `e` when its harness's own file is the source of the
    /// part's item under another path, and the harness lacks something
    /// ([`Run::lack_behind_link`]). An install writes nothing there, so the
    /// warning says how the user can give the harness and the source separate
    /// files. `None` for every other part.
    pub(super) fn source_warning(&self, e: &Examined<'_>) -> Option<String> {
        let location = e.part.location();
        let (item, lack) = self.lack_behind_link(e)?;
        let source = self.sources.get(&item)?;
        let (id, part) = (self.members[e.member].harness.id(), e.part.name());
        let (source, items) = (one_line(source), plural(item));
        // The path of a part in place is the source's.
        let path = one_line(&location);
        let at = &self.integration.source(item)?.path;
        // The deletion of a link through which the source's path leads would
        // leave the setup without a source.
        let (leads, remedy) = match self.link_apart_from(&location, at) {
            Some(link) => (
                format!("{path} ({part}) leads to {source}, the source of your {items}"),
                format!(
                    "delete the link {} by hand, and install again",
                    one_line(&shown(&self.cx.root, &link))
                ),
            ),
            None => (
                format!("{path} ({part}) and {source}, the source of your {items}, are one file"),
                // In a copy of the file, the harness would run the user's hooks
                // itself, and a second time through the dispatch hook.
                if item == Item::Hooks {
                    "move the hooks to a separate file, use that file as the source, and install again".to_string()
                } else {
                    format!(
                        "use a separate copy of the file as the source, and run install --force {part}"
                    )
                },
            ),
        };
        Some(format!(
            "{id}: {leads}, so nothing is written there, even with --force, and {lack}: {remedy}"
        ))
    }
}

/// The items of the kind `item`, as a warning calls them.
fn plural(item: Item) -> &'static str {
    match item {
        Item::Mcp => "MCP servers",
        _ => item.as_str(),
    }
}
