//! The record: for each installed harness, the fingerprint of each part
//! that the tool wrote, in the text form of `same-same`, and, in separate
//! tables, where the part is and how to find its entries. The record is a
//! TOML file, and the tool gives its path and its header line.
//!
//! A project commits its record, and the value of an entry can be a secret, so
//! the record contains only the hash of the value and what finds the entry.
//!
//! Version 0.7.1 must still be able to use the record. It keeps a table of a
//! harness that it doesn't know, but refuses a value that isn't a text and a
//! third level of tables. Put new data only in the `written:` tables, as texts.

use std::{
    collections::{BTreeMap, BTreeSet, btree_map},
    fmt::Write as _,
    path::Path,
};

use serde_json::{Value, json};
use toml_edit::Item;

use crate::{Error, Result, fs::read_text, harness::merge::Entry, parse};

/// The prefix of the name of a table with the [`Written`] data of a
/// harness's parts. The name of the harness's own table follows it. Version
/// 0.7.1 reads such a table as that of a harness that it doesn't know, and
/// keeps it.
const WRITTEN: &str = "written:";

/// The record: the recorded value of each part, by harness name and part
/// name, and where the tool wrote it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Record {
    /// One table for each installed harness.
    pub(crate) harnesses: BTreeMap<String, BTreeMap<String, Recorded>>,
    /// Where each part is, by the same table names and part names. A part
    /// written by a version up to 0.7.1 is only in `harnesses`, and each
    /// part here is also in `harnesses`.
    written: BTreeMap<String, BTreeMap<String, Written>>,
}

/// A part's recorded value: one fingerprint for a region, merge, or
/// external part, and one for each file of a file part, by its path in the
/// part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Recorded {
    /// A region's, a merge's, or an external part's.
    One(String),
    /// A file part's, by each file's path in the part.
    Files(BTreeMap<String, String>),
}

/// The kind of a recorded copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopyKind {
    Files,
    Region,
    Merge,
    External,
}

impl CopyKind {
    fn as_str(self) -> &'static str {
        match self {
            CopyKind::Files => "files",
            CopyKind::Region => "region",
            CopyKind::Merge => "merge",
            CopyKind::External => "external",
        }
    }

    fn of(text: &str) -> Option<Self> {
        [
            CopyKind::Files,
            CopyKind::Region,
            CopyKind::Merge,
            CopyKind::External,
        ]
        .into_iter()
        .find(|k| k.as_str() == text)
    }
}

/// What the tool wrote for a part at one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PartCopy {
    pub(crate) kind: CopyKind,
    /// The part's place, as the result gives it.
    pub(crate) location: String,
    /// The recorded value of the content.
    pub(crate) value: Recorded,
    /// A merge part's entries.
    pub(crate) entries: Vec<Entry>,
    /// The place of each file whose path leads through a symbolic link,
    /// relative to the scope's resolved root. The key is the file's path in the
    /// part, or an empty path for the file of the MCP servers.
    pub(crate) places: BTreeMap<String, String>,
    /// The files of a file part, by their paths in the part, that a version up
    /// to 0.7.1 might have recorded after the last run of a later version, so
    /// that they can be the user's.
    pub(crate) older: BTreeSet<String>,
    /// The marks: the fingerprint of the content that the library last wrote to
    /// a file of `places`, by the same keys. Only a file that the library
    /// created at its place has a mark. [`Run::mark_written`] sets the marks at
    /// the end of a run, so during a run only those of the run's old record are
    /// right.
    ///
    /// [`Run::mark_written`]: crate::harness::install::Run::mark_written
    pub(crate) wrote: BTreeMap<String, String>,
    /// The marks of the files that the library only found: the files of a file
    /// part, by their paths in the part, that already had the tool's text
    /// before the library recorded them, at a path without a link, or behind a
    /// link to a place that `places` leaves out.
    /// [`Run::mark_found`] sets the marks at the end of a run, so during a run
    /// only those of the run's old record are right.
    ///
    /// [`Run::mark_found`]: crate::harness::install::Run::mark_found
    pub(crate) found: BTreeSet<String>,
}

/// Where the tool wrote a part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Written {
    /// The last copy written. The harness's own table has the same value,
    /// unless a version up to 0.7.1 wrote the part later, or
    /// [`Record::renew`] recorded another value.
    pub(crate) copy: PartCopy,
    /// The copies at the part's earlier places that stay, such as those that
    /// someone changed.
    pub(crate) earlier: Vec<PartCopy>,
    /// The files that the last copy of a file part had, and that a version up to
    /// 0.7.1 then took out of the harness's own table. The record lists them,
    /// but they aren't among [`copies`](Written::copies), because the files at
    /// their paths can be the user's now.
    pub(crate) forgotten: Option<PartCopy>,
}

impl PartCopy {
    /// Adds each file and each entry of `other`, a copy at the same location,
    /// that this copy doesn't have. When the two copies have their MCP servers
    /// at different places, adds no server.
    pub(crate) fn join(&mut self, mut other: PartCopy) {
        if let (Recorded::Files(files), Recorded::Files(more)) = (&mut self.value, other.value) {
            for (rel, value) in more {
                if let btree_map::Entry::Vacant(new) = files.entry(rel) {
                    if let Some(place) = other.places.remove(new.key()) {
                        self.places.insert(new.key().clone(), place);
                    }
                    if let Some(rel) = other.older.take(new.key()) {
                        self.older.insert(rel);
                    }
                    new.insert(value);
                }
            }
            return;
        }
        if self.places != other.places {
            return;
        }
        for entry in other.entries {
            if !self.entries.iter().any(|e| e.same_place(&entry)) {
                self.entries.push(entry);
            }
        }
    }

    /// The copy as an object in the JSON array of the key `earlier`. It
    /// doesn't show which files are in [`older`](PartCopy::older).
    fn to_value(&self) -> Value {
        let mut out = json!({ "kind": self.kind.as_str(), "location": self.location });
        match &self.value {
            Recorded::One(value) => out["value"] = json!(value),
            Recorded::Files(files) => out["files"] = json!(files),
        }
        if self.kind == CopyKind::Merge {
            out["entries"] = Entry::list_value(&self.entries);
        }
        if !self.places.is_empty() {
            out["places"] = json!(self.places);
        }
        if !self.wrote.is_empty() {
            out["wrote"] = json!(self.wrote);
        }
        if !self.found.is_empty() {
            out["found"] = json!(self.found);
        }
        out
    }

    /// Takes out what the copy says about files that it no longer has.
    fn prune(&mut self) {
        if let Recorded::Files(files) = &self.value {
            self.places.retain(|rel, _| files.contains_key(rel));
            self.older.retain(|rel| files.contains_key(rel));
            self.wrote.retain(|rel, _| files.contains_key(rel));
            self.found.retain(|rel| files.contains_key(rel));
        }
    }

    /// The copy from an object in the JSON array of the key `earlier`, or
    /// `None` when `value` has another form.
    fn from_value(value: &Value) -> Option<Self> {
        let recorded = match value.get("files") {
            Some(files) => Recorded::Files(serde_json::from_value(files.clone()).ok()?),
            None => Recorded::One(value.get("value")?.as_str()?.to_string()),
        };
        let entries = match value.get("entries") {
            Some(list) => Some(Entry::list_of(list)?),
            None => None,
        };
        let copy = PartCopy::new(
            value.get("kind")?.as_str()?,
            value.get("location")?.as_str()?,
            recorded,
            entries,
        )?;
        let copy = copy.with_places(value.get("places"))?;
        Some(copy.with_marks(value.get("wrote"), value.get("found")))
    }

    /// A copy of the kind `kind`, or `None` when the kind is unknown or
    /// `value` and `entries` don't fit it.
    fn new(
        kind: &str,
        location: &str,
        value: Recorded,
        entries: Option<Vec<Entry>>,
    ) -> Option<Self> {
        let kind = CopyKind::of(kind)?;
        let fits = matches!(value, Recorded::Files(_)) == (kind == CopyKind::Files)
            && entries.is_some() == (kind == CopyKind::Merge);
        fits.then(|| PartCopy {
            kind,
            location: location.to_string(),
            value,
            entries: entries.unwrap_or_default(),
            places: BTreeMap::new(),
            older: BTreeSet::new(),
            wrote: BTreeMap::new(),
            found: BTreeSet::new(),
        })
    }

    /// The copy with the places in `places`, or `None` when `places` isn't an
    /// object of texts.
    fn with_places(mut self, places: Option<&Value>) -> Option<Self> {
        if let Some(places) = places {
            self.places = serde_json::from_value(places.clone()).ok()?;
        }
        Some(self)
    }

    /// The copy with the marks in `wrote` and in `found`. A value of another
    /// form counts as absent.
    fn with_marks(mut self, wrote: Option<&Value>, found: Option<&Value>) -> Self {
        let wrote = wrote.and_then(|w| serde_json::from_value(w.clone()).ok());
        self.wrote = wrote.unwrap_or_default();
        let found = found.and_then(|f| serde_json::from_value(f.clone()).ok());
        self.found = found.unwrap_or_default();
        self
    }
}

impl Written {
    /// The data of a part from `texts`, the part's table under
    /// `written:<harness>`, and `own`, the part's value in the harness's own
    /// table. `None` for a form that this version doesn't know, so that the
    /// library treats the part as one written by a version up to 0.7.1.
    ///
    /// The last copy of a file part has the files in `own`. A file is in
    /// [`PartCopy::older`] when `texts` has another value for it, or none. When
    /// `texts` has no list of the files, as in a record of an unreleased build,
    /// every file is in it. The files that only `texts` lists are
    /// [`forgotten`](Written::forgotten).
    fn of(texts: &BTreeMap<String, String>, own: &Recorded) -> Option<Self> {
        let parsed = |key: &str| match texts.get(key) {
            None => Some(None),
            Some(text) => serde_json::from_str::<Value>(text).ok().map(Some),
        };
        let mut older = BTreeSet::new();
        let mut forgotten: BTreeMap<String, String> = BTreeMap::new();
        let value = match (own, texts.get("value")) {
            (Recorded::One(_), Some(value)) => Recorded::One(value.clone()),
            (Recorded::Files(files), None) => {
                if let Some(last) = parsed("files")? {
                    forgotten = serde_json::from_value(last).ok()?;
                }
                let is_older = |rel: &&String| forgotten.get(*rel) != files.get(*rel);
                older.extend(files.keys().filter(is_older).cloned());
                forgotten.retain(|rel, _| !files.contains_key(rel));
                own.clone()
            }
            _ => return None,
        };
        let entries = match parsed("entries")? {
            Some(list) => Some(Entry::list_of(&list)?),
            None => None,
        };
        let earlier = match parsed("earlier")? {
            Some(list) => list
                .as_array()?
                .iter()
                .map(PartCopy::from_value)
                .collect::<Option<Vec<_>>>()?,
            None => Vec::new(),
        };
        let copy = PartCopy::new(texts.get("kind")?, texts.get("location")?, value, entries)?;
        let (wrote, found) = (parsed("wrote").flatten(), parsed("found").flatten());
        let copy = copy.with_places(parsed("places")?.as_ref())?;
        let mut copy = copy.with_marks(wrote.as_ref(), found.as_ref());
        let forgotten = (!forgotten.is_empty()).then(|| PartCopy {
            older: forgotten.keys().cloned().collect(),
            value: Recorded::Files(forgotten),
            ..copy.clone()
        });
        // A mark is about the content that `texts` lists, so it doesn't count
        // for a file with another value in `own`.
        copy.found.retain(|rel| !older.contains(rel));
        copy.older = older;
        let mut written = Written {
            copy,
            earlier,
            forgotten,
        };
        written.all_mut().for_each(PartCopy::prune);
        Some(written)
    }

    /// The part's table under `written:<harness>`. The list `files` leaves out
    /// the files in [`PartCopy::older`], and includes those that are
    /// [`forgotten`](Written::forgotten), so that the next run finds the same
    /// differences from the harness's own table.
    fn texts(&self) -> BTreeMap<&'static str, String> {
        let mut out = BTreeMap::from([
            ("kind", self.copy.kind.as_str().to_string()),
            ("location", self.copy.location.clone()),
        ]);
        match &self.copy.value {
            Recorded::One(value) => {
                out.insert("value", value.clone());
            }
            Recorded::Files(files) => {
                let mut last = files.clone();
                last.retain(|rel, _| !self.copy.older.contains(rel));
                let forgotten = self.forgotten.as_ref().map(|c| &c.value);
                if let Some(Recorded::Files(forgotten)) = forgotten {
                    let gone = forgotten
                        .iter()
                        .filter(|(rel, _)| !files.contains_key(*rel));
                    last.extend(gone.map(|(rel, value)| (rel.clone(), value.clone())));
                }
                out.insert("files", json!(last).to_string());
            }
        }
        if self.copy.kind == CopyKind::Merge {
            out.insert("entries", Entry::list_value(&self.copy.entries).to_string());
        }
        let mut places = self.copy.places.clone();
        places.extend(self.forgotten.iter().flat_map(|c| c.places.clone()));
        if !places.is_empty() {
            out.insert("places", json!(places).to_string());
        }
        if !self.copy.wrote.is_empty() {
            out.insert("wrote", json!(self.copy.wrote).to_string());
        }
        let mut found = self.copy.found.clone();
        found.extend(self.forgotten.iter().flat_map(|c| c.found.clone()));
        if !found.is_empty() {
            out.insert("found", json!(found).to_string());
        }
        if !self.earlier.is_empty() {
            let list = self.earlier.iter().map(PartCopy::to_value).collect();
            out.insert("earlier", Value::Array(list).to_string());
        }
        out
    }

    /// Every copy: the last one written, then the earlier ones.
    pub(crate) fn copies(&self) -> impl Iterator<Item = &PartCopy> {
        std::iter::once(&self.copy).chain(&self.earlier)
    }

    /// Every copy, and [`forgotten`](Written::forgotten).
    pub(crate) fn all_mut(&mut self) -> impl Iterator<Item = &mut PartCopy> {
        let copies = std::iter::once(&mut self.copy).chain(&mut self.earlier);
        copies.chain(&mut self.forgotten)
    }
}

impl Record {
    /// The recorded value of `part` in `table`.
    pub(crate) fn value(&self, table: &str, part: &str) -> Option<&Recorded> {
        self.harnesses.get(table)?.get(part)
    }

    /// Where the tool wrote `part` for the harness of `table`.
    pub(crate) fn written(&self, table: &str, part: &str) -> Option<&Written> {
        self.written.get(table)?.get(part)
    }

    /// Where the tool wrote each part, for every harness.
    pub(crate) fn all_written(&self) -> impl Iterator<Item = &Written> {
        self.written.values().flat_map(BTreeMap::values)
    }

    /// Records `copies` for `part` in `table`: the first as the part's last
    /// written copy, and the rest as its earlier ones, with the copies of one
    /// kind at the same place joined into one. When `copies` is empty,
    /// removes the part from the record. No file stays
    /// [`forgotten`](Written::forgotten).
    pub(crate) fn put(&mut self, table: &str, part: &str, copies: Vec<PartCopy>) {
        let mut places: Vec<PartCopy> = Vec::new();
        for mut copy in copies {
            copy.prune();
            let same = |p: &&mut PartCopy| p.kind == copy.kind && p.location == copy.location;
            match places.iter_mut().find(same) {
                Some(place) => place.join(copy),
                None => places.push(copy),
            }
        }
        let mut copies = places.into_iter();
        let Some(copy) = copies.next() else {
            self.forget(table, part);
            return;
        };
        self.put_value(table, part, copy.value.clone());
        let written = Written {
            copy,
            earlier: copies.collect(),
            forgotten: None,
        };
        self.written
            .entry(table.to_string())
            .or_default()
            .insert(part.to_string(), written);
    }

    /// Records `copies` as [`put`](Record::put) does, but keeps the value that
    /// [`Record::later`] gives, even when `copies` is empty. Also keeps the
    /// [`forgotten`](Written::forgotten) files, but only when `copies` isn't
    /// empty.
    pub(crate) fn replace(&mut self, table: &str, part: &str, copies: Vec<PartCopy>) {
        let later = self.later(table, part).cloned();
        let forgotten = self.written(table, part).and_then(|w| w.forgotten.clone());
        self.put(table, part, copies);
        self.change(table, part, |w| w.forgotten = forgotten);
        if let Some(value) = later {
            self.renew(table, part, value);
        }
    }

    /// The value of `part` in the harness's own table, when it differs from
    /// the value of the last copy, because a version up to 0.7.1 wrote the
    /// part after that copy, or [`Record::renew`] recorded the value. `None`
    /// when the two are equal, or when `table` lists no copy.
    pub(crate) fn later(&self, table: &str, part: &str) -> Option<&Recorded> {
        let last = &self.written(table, part)?.copy.value;
        self.value(table, part).filter(|v| *v != last)
    }

    /// Records only `value` for `part` in `table`, as a version up to 0.7.1
    /// does.
    pub(crate) fn put_value(&mut self, table: &str, part: &str, value: Recorded) {
        self.renew(table, part, value);
        self.clear(table, part);
    }

    /// Records `value` for `part` in `table`, and keeps the copies that the
    /// table lists. When `value` differs from the last copy's value, a later
    /// run treats the part as one that a version up to 0.7.1 wrote after that
    /// copy.
    pub(crate) fn renew(&mut self, table: &str, part: &str, value: Recorded) {
        self.harnesses
            .entry(table.to_string())
            .or_default()
            .insert(part.to_string(), value);
    }

    /// Drops from the [`forgotten`](Written::forgotten) files of `part` in
    /// `table` each file for which `is_gone` returns `true`. The arguments of
    /// `is_gone` are the part's location and the file's path in the part.
    pub(crate) fn drop_forgotten(
        &mut self,
        table: &str,
        part: &str,
        is_gone: impl Fn(&str, &str) -> bool,
    ) {
        self.change(table, part, |w| {
            w.forgotten = w.forgotten.take().and_then(|mut copy| {
                let Recorded::Files(files) = &mut copy.value else {
                    return None;
                };
                files.retain(|rel, _| !is_gone(&copy.location, rel));
                (!files.is_empty()).then_some(copy)
            });
        });
    }

    /// Every copy of every part, to change their marks ([`PartCopy::wrote`] and
    /// [`PartCopy::found`]).
    pub(crate) fn copies_mut(&mut self) -> impl Iterator<Item = &mut PartCopy> {
        let written = self.written.values_mut().flat_map(BTreeMap::values_mut);
        written.flat_map(|w| std::iter::once(&mut w.copy).chain(&mut w.earlier))
    }

    /// Changes the copies of `part` in `table` with `change`. The value in
    /// the harness's own table stays as it is, except that a file part gets
    /// the files of the changed copy.
    pub(crate) fn change(&mut self, table: &str, part: &str, change: impl FnOnce(&mut Written)) {
        let Some(written) = self.written.get_mut(table).and_then(|t| t.get_mut(part)) else {
            return;
        };
        change(written);
        written.all_mut().for_each(PartCopy::prune);
        if let files @ Recorded::Files(_) = &written.copy.value {
            let files = files.clone();
            if let Some(own) = self.harnesses.get_mut(table).and_then(|t| t.get_mut(part)) {
                *own = files;
            }
        }
    }

    /// Removes the [`Written`] data of `part` in `table`, but not the part's
    /// value.
    fn clear(&mut self, table: &str, part: &str) {
        if let Some(parts) = self.written.get_mut(table) {
            parts.remove(part);
            if parts.is_empty() {
                self.written.remove(table);
            }
        }
    }

    /// Removes the value and the [`Written`] data of `part` from `table`. The
    /// table itself stays, even when it is empty.
    pub(crate) fn forget(&mut self, table: &str, part: &str) {
        if let Some(parts) = self.harnesses.get_mut(table) {
            parts.remove(part);
        }
        self.clear(table, part);
    }

    /// Removes the harness's table `table`, and the [`Written`] data of its
    /// parts.
    pub(crate) fn remove(&mut self, table: &str) {
        self.harnesses.remove(table);
        self.written.remove(table);
    }
}

/// Reads the record at `path`. Returns an empty record when the file is
/// absent. Returns a refusal about the file, shown as `display`, when the
/// file doesn't parse, when a top-level item isn't a table, or when the
/// value of a part is neither a string nor a table of strings. Leaves out
/// the [`Written`] data of a part when it has a form that this version
/// doesn't know, or when the harness's own table has no value for the part,
/// as after an uninstall by 0.7.1.
pub(crate) fn read_record(path: &Path, display: &str) -> Result<Record> {
    let Some(text) = read_text(path)? else {
        return Ok(Record::default());
    };
    let refused = |message| Error::file(display, message);
    let doc = parse::toml_document(&text).map_err(refused)?;
    let mut harnesses = BTreeMap::new();
    let mut data = Vec::new();
    for (name, item) in doc.iter() {
        let parts = read_table(item)
            .map_err(|(at, what)| refused(parse::toml_message(&text, at.span(), what)))?;
        match name.strip_prefix(WRITTEN) {
            Some(table) => data.push((table.to_string(), parts)),
            None => {
                harnesses.insert(name.to_string(), parts);
            }
        }
    }
    let mut record = Record {
        harnesses,
        written: BTreeMap::new(),
    };
    for (table, parts) in data {
        let kept: BTreeMap<String, Written> = parts
            .into_iter()
            .filter_map(|(part, texts)| {
                let Recorded::Files(texts) = texts else {
                    return None;
                };
                let written = Written::of(&texts, record.value(&table, &part)?)?;
                Some((part, written))
            })
            .collect();
        if !kept.is_empty() {
            record.written.insert(table, kept);
        }
    }
    Ok(record)
}

/// The values of the table `item` of a record, by part, or the value that is
/// wrong, and why.
fn read_table(
    item: &Item,
) -> std::result::Result<BTreeMap<String, Recorded>, (&Item, &'static str)> {
    let table = item
        .as_table_like()
        .ok_or((item, "a value that isn't a table"))?;
    let mut parts = BTreeMap::new();
    for (part, value) in table.iter() {
        let recorded = if let Some(value) = value.as_str() {
            Recorded::One(value.to_string())
        } else if let Some(files) = value.as_table_like() {
            let mut out = BTreeMap::new();
            for (file, value) in files.iter() {
                let value = value
                    .as_str()
                    .ok_or((value, "a value that isn't a string"))?;
                out.insert(file.to_string(), value.to_string());
            }
            Recorded::Files(out)
        } else {
            return Err((value, "a value that is neither a string nor a table"));
        };
        parts.insert(part.to_string(), recorded);
    }
    Ok(parts)
}

/// `key` as a TOML key: bare when possible, else a string on one line. The
/// function doesn't use `toml_edit::Value`, because that type can give a
/// multi-line string, which TOML doesn't allow as a key.
fn key(key: &str) -> String {
    toml_edit::Key::new(key).to_string()
}

/// Adds the line `<name> = <value>` to `out`.
fn line(out: &mut String, name: &str, value: &str) {
    let _ = writeln!(out, "{} = {}", key(name), toml_edit::Value::from(value));
}

/// The text of the record file, with LF line endings: `header`, then one
/// table for each harness in name order. Each table contains the values of
/// the harness's region, merge, and external parts in name order, and is
/// followed by a subtable for each file part, with the values of the
/// part's files in path order. A harness with no value, because every part
/// is shared or declined, still has an empty table, which keeps the
/// installed harness in the set. After the harnesses' tables comes one table
/// for each part with [`Written`] data.
pub(crate) fn render_record(record: &Record, header: &str) -> String {
    let mut out = format!("{header}\n");
    for (name, parts) in &record.harnesses {
        let _ = writeln!(out, "\n[{}]", key(name));
        for (part, recorded) in parts {
            if let Recorded::One(value) = recorded {
                line(&mut out, part, value);
            }
        }
        for (part, recorded) in parts {
            if let Recorded::Files(files) = recorded {
                let _ = writeln!(out, "\n[{}.{}]", key(name), key(part));
                for (file, value) in files {
                    line(&mut out, file, value);
                }
            }
        }
    }
    for (name, parts) in &record.written {
        for (part, written) in parts {
            let table = format!("{WRITTEN}{name}");
            let _ = writeln!(out, "\n[{}.{}]", key(&table), key(part));
            for (name, text) in written.texts() {
                line(&mut out, name, &text);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
