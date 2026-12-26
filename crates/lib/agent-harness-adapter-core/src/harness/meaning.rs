//! The comparison of a part's content by its meaning, through the crate
//! `same-same`: one comparer for the whole process, the fingerprints kept by
//! the record, the plain hashes used by the record and the loop guard, and
//! what a recorded value says about a fingerprint found. No type of
//! `same-same` is public outside the crate.

use std::{fmt::Write as _, sync::OnceLock};

use same_same::{
    Cache, Comparer, Detail, Fingerprint, Format, Input, Method, Named, NamedSet, Verdict,
    WhyUnknown,
};

// sokf:begin formats
// sokf-implements: KIT-3_AC-2
// sokf-implements: KIT-3_AC-3
// sokf-implements: KIT-3_AC-5
/// The formats that the adapter compares by meaning: every format of its
/// parts, and the scripts of JavaScript and TypeScript that a skill can
/// contain.
const FORMATS: [Format; 10] = [
    Format::Markdown,
    Format::Json,
    Format::Jsonc,
    Format::Toml,
    Format::Yaml,
    Format::JavaScript,
    Format::Jsx,
    Format::TypeScript,
    Format::Tsx,
    Format::TypeScriptDeclaration,
];

// sokf-implements: KIT-3_AC-4
/// The formats in which the comparer reads a Markdown fence, chosen by the
/// fence's tag. The comparer reads a fence tagged `json` as JSON with
/// comments.
const FENCES: [Format; 8] = [
    Format::Markdown,
    Format::Jsonc,
    Format::Toml,
    Format::Yaml,
    Format::JavaScript,
    Format::Jsx,
    Format::TypeScript,
    Format::Tsx,
];
// sokf:end formats

/// The number of entries in the comparer's cache in memory. The number is
/// far more than the texts read by a run of the adapter, so that a run reads
/// each text once. A long-lived process, such as a binding's, keeps
/// two maps of 2,048 slots of about 112 bytes each, under half a megabyte.
const CACHED: usize = 2048;

/// The comparer shared by the whole process, built once with [`FORMATS`] and
/// [`FENCES`].
fn comparer() -> &'static Comparer {
    static COMPARER: OnceLock<Comparer> = OnceLock::new();
    COMPARER.get_or_init(|| {
        Comparer::builder()
            .formats(FORMATS)
            .fences(FENCES)
            .cache(Cache::memory_of(CACHED))
            .build()
            .expect("the crate's features compile every format that it names")
    })
}

fn fingerprint(input: &Input<'_>) -> Fingerprint {
    comparer().fingerprint(input)
}

/// The fingerprint of a file's text, in the format chosen by the file's
/// name, the last component of `path`.
// sokf-implements: KIT-3_AC-2
pub(crate) fn file(path: &str, text: &str) -> Fingerprint {
    fingerprint(&Input::bytes(text.as_bytes(), name(path)))
}

/// The name that chooses a format: the last component of `path`.
fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The fingerprint of a region's block, in the format chosen by its file's
/// name. The comparer reads the block as a fragment with its own
/// indentation, never as a range of the whole file, whose named thing
/// `region-indent` the adapter doesn't read (D-90 of issue 021). The
/// fragment has no front matter, so that a leading `---` is a thematic
/// break, and keeps every line as written, so that the block's indentation
/// counts as it does at the top level of a file.
// sokf-implements: KIT-3_AC-6
pub(crate) fn block(file: &str, block: &str) -> Fingerprint {
    fingerprint(&Input::bytes(block.as_bytes(), name(file)).fragment_as_written())
}

/// The fingerprint of an external part's text, which has no known format,
/// so the comparer reads its bytes.
pub(crate) fn text(text: &str) -> Fingerprint {
    fingerprint(&Input::bytes(text.as_bytes(), ""))
}

/// Whether `plain`, written as a plain scalar of YAML, reads back as the
/// same text as `quoted`, its double-quoted form, both under YAML 1.2 and
/// for a YAML 1.1 reader. `same-same` compares two texts of one pair each,
/// and only the verdict `Same` by meaning counts as the same text. A value
/// that either reader takes as something other than text, such as `no`,
/// `~`, or `010`, therefore doesn't read as text.
// sokf-implements: KIT-17_AC-11
pub(crate) fn reads_as_text(plain: &str, quoted: &str) -> bool {
    // A separate comparer with no cache, so that these values take no
    // entries in the cache used for the parts.
    static YAML: OnceLock<Comparer> = OnceLock::new();
    let a = format!("v: {plain}\n");
    let b = format!("v: {quoted}\n");
    let yaml = YAML.get_or_init(|| {
        Comparer::builder()
            .formats([Format::Yaml])
            .cache(Cache::none())
            .build()
            .expect("the crate's features compile YAML")
    });
    let answer = yaml.compare(
        &Input::bytes(a.as_bytes(), "front.yaml"),
        &Input::bytes(b.as_bytes(), "front.yaml"),
        Detail::Verdict,
    );
    answer.verdict == Verdict::Same && matches!(answer.method, Method::Meaning { .. })
}

/// The plain hash of `bytes`: the fingerprint of the bytes by `same-same`.
pub(crate) fn plain(bytes: &[u8]) -> Fingerprint {
    Fingerprint::of_bytes(bytes)
}

/// The 32 hexadecimal digits of the plain hash of `bytes` with nothing
/// folded, so that every byte counts, each CRLF and a byte order mark among
/// them.
pub(crate) fn digits(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(32);
    for byte in plain(bytes).folded(NamedSet::new()).value() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Whether a verdict means the same for the adapter: `Same`, or the same
/// apart from named things other than how a YAML 1.1 reader takes a value.
// sokf-implements: KIT-3_AC-7
// sokf-implements: KIT-3_AC-8
fn is_same(verdict: &Verdict) -> bool {
    match verdict {
        Verdict::Same => true,
        Verdict::SameApartFrom(named) => !named.contains(Named::Yaml11Value),
        _ => false,
    }
}

/// Whether two fingerprints of the same rules mean the same for the adapter.
pub(crate) fn same(a: &Fingerprint, b: &Fingerprint) -> bool {
    is_same(&a.compare(b))
}

/// Why a recorded value can't show whether the content found is an edit or
/// what the tool wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unusable {
    /// The value doesn't have the record's form, such as a hash written by
    /// 0.4.0.
    Old,
    /// The value has the record's form but not the part's shape: a table for
    /// a part of one content, or one value for a file part.
    Shape,
    /// The fingerprint contains named things of a later release of
    /// `same-same`.
    Later,
    /// The recorded fingerprint and the one found come from different rules,
    /// or different methods, of `same-same`, and their values differ.
    Rules,
}

/// What a user can do about an edited part for which the record can't vouch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Remedy {
    /// A forced install, which writes the tool's version.
    ForcedInstall,
    /// A forced uninstall, which removes the part.
    ForcedUninstall,
    /// A deletion by hand, because the uninstall also takes the harness out of
    /// the record, after which no later uninstall removes the part.
    ByHand,
}

impl Unusable {
    /// The warning about the part `part` of `harness` in `path`, which gives
    /// the user the remedy `remedy`.
    // sokf-implements: KIT-3_AC-10
    pub(crate) fn warning(&self, harness: &str, part: &str, path: &str, remedy: Remedy) -> String {
        let why = match self {
            Unusable::Old => "its record is from an older version",
            Unusable::Later => "its record is from a later version",
            Unusable::Rules => "its record was made under other rules",
            Unusable::Shape => "its record doesn't fit the part",
        };
        let remedy = match remedy {
            Remedy::ForcedInstall => format!("install --force {part} writes the tool's version"),
            Remedy::ForcedUninstall => format!("a forced uninstall of {harness} removes it"),
            Remedy::ByHand => "delete it by hand if you don't need it".to_string(),
        };
        format!("{harness}: {part} in {path} may not be an edit, as {why}; {remedy}")
    }
}

/// What a recorded value says about the content found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Vouch {
    /// The record matches the content found: the tool wrote it.
    Holds,
    /// The content found differs from the record: an edit.
    Differs,
    /// The record can't show whether the content found is an edit.
    Unusable(Unusable),
}

/// What the recorded value `recorded` says about the fingerprint `found`.
/// `wanted` is the fingerprint of the tool's content, where there is one.
/// If the tool's content still reads by the record's method, a text found
/// by another method is an edit, not a change of rules.
// sokf-implements: KIT-3_AC-10
pub(crate) fn vouch(recorded: &str, found: &Fingerprint, wanted: Option<&Fingerprint>) -> Vouch {
    let Ok(recorded) = recorded.parse::<Fingerprint>() else {
        return Vouch::Unusable(Unusable::Old);
    };
    if is_same(&recorded.compare(found)) {
        return Vouch::Holds;
    }
    match recorded.why_unknown(found) {
        // A difference, including one between two texts compared by their
        // bytes.
        None | Some(WhyUnknown::Bytes) => Vouch::Differs,
        Some(WhyUnknown::LaterNamed) => Vouch::Unusable(Unusable::Later),
        // The tool's content still reads by the record's method, so only
        // the text found reads by another method: an edit.
        Some(_) if wanted.is_some_and(|w| w.method() == recorded.method()) => Vouch::Differs,
        Some(_) => Vouch::Unusable(Unusable::Rules),
    }
}

#[cfg(test)]
pub(crate) mod tests;
