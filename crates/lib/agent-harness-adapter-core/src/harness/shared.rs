//! The choice of shared locations: for each item, the fewest locations such
//! that every harness in the set loads one of them, so that the library
//! writes shared content once.

use std::collections::BTreeSet;

use crate::{
    Error, Result,
    harness::{Part, Reads},
};

// sokf:begin roles
/// One harness's part for an item.
#[derive(Debug, Clone)]
pub(crate) struct Candidate<'a> {
    /// The harness's id.
    pub(crate) harness: &'a str,
    /// Whether the user named the harness. A harness that isn't named is in
    /// the set because of the record. A named harness writes a location in
    /// preference to one that isn't named.
    pub(crate) named: bool,
    /// The harness's part for the item.
    pub(crate) part: &'a Part,
    /// Where the harness loads the item.
    pub(crate) reads: &'a Reads,
}

/// What a candidate does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Role {
    /// The harness writes its part.
    Write,
    /// The part's content is in `location`, which the harness `by` writes.
    Shared { location: String, by: String },
    /// The harness loads the item's source, `location`, where it is, so
    /// nothing is written for it.
    InPlace { location: String },
}

/// The choice for one item: a role for each candidate, in the order of the
/// input, and the warnings about content loaded twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) roles: Vec<Role>,
    pub(crate) warnings: Vec<String>,
}
// sokf:end roles

/// The largest number of distinct locations that the search for the
/// smallest cover takes. With more, which never happens for the built-in
/// harnesses, every harness keeps its own location.
const MAX_SEARCH: usize = 16;

/// Chooses the locations for `item` among `candidates`, which are in the
/// tool's order of harnesses. When the item was read from `source`, its
/// location relative to the root, the source counts as a chosen location
/// that no part writes, a reference part is always written, and the other
/// candidates are covered as when there is no source. The design of the
/// sources describes the choice.
// sokf-implements: KIT-19_AC-8
// sokf-implements: KIT-23_AC-1
pub(crate) fn choose(
    item: &str,
    candidates: &[Candidate<'_>],
    source: Option<&str>,
) -> Result<Choice> {
    let Some(src) = source else {
        return cover(item, candidates);
    };
    let mut roles: Vec<Option<Role>> = vec![None; candidates.len()];
    let mut rest = Vec::new();
    for (i, c) in candidates.iter().enumerate() {
        if c.part.is_reference() {
            // The library writes a reference or a copy as a file, never as
            // a symbolic link.
            // sokf-implements: KIT-23_AC-3
            roles[i] = Some(Role::Write);
        } else if c.reads.loads(src) || c.part.location() == src {
            // sokf-implements: HAR-14_AC-4
            // sokf-implements: KIT-24_AC-3
            roles[i] = Some(Role::InPlace {
                location: src.to_string(),
            });
        } else {
            rest.push(i);
        }
    }
    let others: Vec<Candidate<'_>> = rest.iter().map(|&i| candidates[i].clone()).collect();
    let sub = cover(item, &others)?;
    let mut warnings = sub.warnings;
    for (k, role) in sub.roles.into_iter().enumerate() {
        roles[rest[k]] = Some(role);
    }
    let written: BTreeSet<String> = others
        .iter()
        .zip(&roles_of(&rest, &roles))
        .filter(|(_, r)| matches!(r, Role::Write))
        .map(|(c, _)| c.part.location())
        .collect();
    // A harness in place that might also load a written copy, or a harness
    // covered elsewhere that might also load the source, loads the item
    // twice.
    for (i, c) in candidates.iter().enumerate() {
        if !c.named || c.part.is_reference() {
            continue;
        }
        let twice: Vec<String> = match &roles[i] {
            Some(Role::InPlace { .. }) => written
                .iter()
                .filter(|l| c.reads.may_load(l))
                .cloned()
                .collect(),
            Some(Role::Shared { location, .. }) if c.reads.may_load(src) => vec![location.clone()],
            Some(Role::Write) if c.reads.may_load(src) => vec![c.part.location()],
            _ => Vec::new(),
        };
        if !twice.is_empty() {
            warnings.push(format!(
                "{} may load the {item} twice: {src}, {}",
                c.harness,
                twice.join(", ")
            ));
        }
    }
    Ok(Choice {
        roles: roles
            .into_iter()
            .map(|r| r.expect("every candidate has a role"))
            .collect(),
        warnings,
    })
}

/// The roles of the candidates at the indexes `idx`.
fn roles_of(idx: &[usize], roles: &[Option<Role>]) -> Vec<Role> {
    idx.iter()
        .map(|&i| roles[i].clone().expect("covered"))
        .collect()
}

/// Chooses the locations by the set cover that the design of the harness
/// core describes.
// sokf-implements: KIT-19_AC-2
// sokf-implements: KIT-19_AC-3
// sokf-implements: KIT-19_AC-4
// sokf-implements: KIT-19_AC-5
// sokf-implements: KIT-19_AC-7
fn cover(item: &str, candidates: &[Candidate<'_>]) -> Result<Choice> {
    // The distinct locations, in the order first seen. Parts at the same
    // location must have the same content.
    let mut locations: Vec<String> = Vec::new();
    for (i, c) in candidates.iter().enumerate() {
        let at = c.part.location();
        if let Some(first) = candidates[..i].iter().find(|o| o.part.location() == at) {
            if !first.part.same_content(c.part) {
                return Err(Error::Internal(format!(
                    "harnesses `{}` and `{}` write different {item} to {at}",
                    first.harness, c.harness
                )));
            }
        } else {
            locations.push(at);
        }
    }
    // A location covers a harness when the harness always loads it, or when
    // it is the harness's own location.
    let covers = |c: &Candidate<'_>, l: &str| c.reads.loads(l) || c.part.location() == l;
    let may = |c: &Candidate<'_>, l: &str| c.reads.may_load(l) || c.part.location() == l;
    let n = locations.len();
    let chosen: Vec<usize> = if n > MAX_SEARCH {
        (0..n).collect()
    } else {
        let mut best: Option<(usize, usize, Vec<usize>)> = None;
        for mask in 1u32..(1 << n) {
            let set: Vec<usize> = (0..n).filter(|i| mask & (1 << i) != 0).collect();
            if !candidates
                .iter()
                .all(|c| set.iter().any(|&l| covers(c, &locations[l])))
            {
                continue;
            }
            let loads: usize = set
                .iter()
                .map(|&l| candidates.iter().filter(|c| may(c, &locations[l])).count())
                .sum();
            let better = match &best {
                None => true,
                Some((size, score, order)) => {
                    (set.len(), std::cmp::Reverse(loads), &set)
                        < (*size, std::cmp::Reverse(*score), order)
                }
            };
            if better {
                best = Some((set.len(), loads, set));
            }
        }
        best.map(|(_, _, s)| s).unwrap_or_default()
    };
    // The writer of each chosen location: the earliest named harness whose
    // part is at the location, or else the earliest harness whose part is
    // there.
    let writer = |l: &str| -> usize {
        let at = |c: &&Candidate<'_>| c.part.location() == l;
        candidates
            .iter()
            .position(|c| c.named && at(&c))
            .or_else(|| candidates.iter().position(|c| at(&c)))
            .expect("a chosen location has a candidate")
    };
    let mut roles = Vec::with_capacity(candidates.len());
    let mut warnings = Vec::new();
    for (i, c) in candidates.iter().enumerate() {
        let own = c.part.location();
        if chosen.iter().any(|&l| locations[l] == own) && writer(&own) == i {
            roles.push(Role::Write);
        } else {
            let l = chosen
                .iter()
                .map(|&l| &locations[l])
                .find(|l| covers(c, l))
                .expect("every candidate is covered");
            roles.push(Role::Shared {
                location: l.clone(),
                by: candidates[writer(l)].harness.to_string(),
            });
        }
        let loaded: BTreeSet<&str> = chosen
            .iter()
            .map(|&l| locations[l].as_str())
            .filter(|l| may(c, l))
            .collect();
        // Warn only about the harnesses named, because the run is only for
        // them.
        if c.named && loaded.len() > 1 {
            let list: Vec<&str> = chosen
                .iter()
                .map(|&l| locations[l].as_str())
                .filter(|l| loaded.contains(l))
                .collect();
            warnings.push(format!(
                "{} may load the {item} twice: {}",
                c.harness,
                list.join(", ")
            ));
        }
    }
    Ok(Choice { roles, warnings })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn region(file: &str) -> Part {
        Part::region("instructions", file, "b\n")
    }

    fn cand<'a>(harness: &'a str, part: &'a Part, reads: &'a Reads) -> Candidate<'a> {
        Candidate {
            harness,
            named: true,
            part,
            reads,
        }
    }

    // sokf-tests: KIT-19_AC-2
    // sokf-tests: KIT-19_AC-3
    #[test]
    fn two_harnesses_reading_agents_md_share_one_copy() {
        let agents = region("AGENTS.md");
        let r = Reads::always(["AGENTS.md"]);
        let c = choose(
            "instructions",
            &[cand("codex", &agents, &r), cand("pi", &agents, &r)],
            None,
        )
        .unwrap();
        assert_eq!(
            c.roles,
            [
                Role::Write,
                Role::Shared {
                    location: "AGENTS.md".into(),
                    by: "codex".into()
                }
            ]
        );
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    }

    // A harness that also loads another's location is covered by it.
    #[test]
    fn a_cross_read_covers_a_harness() {
        let claude_md = region("CLAUDE.md");
        let agents = region("AGENTS.md");
        let claude = Reads::always(["CLAUDE.md"]);
        let copilot = Reads::always(["AGENTS.md", "CLAUDE.md"]);
        let codex = Reads::always(["AGENTS.md"]);
        let c = choose(
            "instructions",
            &[
                cand("claude", &claude_md, &claude),
                cand("copilot", &agents, &copilot),
            ],
            None,
        )
        .unwrap();
        assert_eq!(c.roles[0], Role::Write);
        assert_eq!(
            c.roles[1],
            Role::Shared {
                location: "CLAUDE.md".into(),
                by: "claude".into()
            }
        );
        // With codex too, both files are needed and copilot loads both.
        // sokf-tests: KIT-19_AC-4
        let c = choose(
            "instructions",
            &[
                cand("claude", &claude_md, &claude),
                cand("codex", &agents, &codex),
                cand("copilot", &agents, &copilot),
            ],
            None,
        )
        .unwrap();
        assert_eq!(c.roles[..2], [Role::Write, Role::Write]);
        assert_eq!(
            c.roles[2],
            Role::Shared {
                location: "CLAUDE.md".into(),
                by: "claude".into()
            }
        );
        assert_eq!(
            c.warnings,
            ["copilot may load the instructions twice: CLAUDE.md, AGENTS.md"]
        );
    }

    #[test]
    fn a_maybe_read_warns_but_does_not_cover() {
        let claude = Part::merge("hooks", ".claude/settings.json", vec![]);
        let cursor = Part::merge("hooks", ".cursor/hooks.json", vec![]);
        let rc = Reads::always([".claude/settings.json"]);
        let ru = Reads::always([".cursor/hooks.json"]).maybe([".claude/settings.json"]);
        let c = choose(
            "hooks",
            &[cand("claude", &claude, &rc), cand("cursor", &cursor, &ru)],
            None,
        )
        .unwrap();
        assert_eq!(c.roles, [Role::Write, Role::Write]);
        assert_eq!(
            c.warnings,
            ["cursor may load the hooks twice: .claude/settings.json, .cursor/hooks.json"]
        );
    }

    // sokf-tests: KIT-19_AC-5
    #[test]
    fn different_parts_at_one_location_are_refused() {
        let a = Part::region("instructions", "AGENTS.md", "a\n");
        let b = Part::region("instructions", "AGENTS.md", "b\n");
        let r = Reads::always(["AGENTS.md"]);
        let e = choose(
            "instructions",
            &[cand("codex", &a, &r), cand("pi", &b, &r)],
            None,
        )
        .unwrap_err();
        assert!(matches!(e, Error::Internal(_)), "{e}");
    }

    #[test]
    fn harnesses_not_named_are_not_warned_about() {
        let claude = Part::merge("hooks", ".claude/settings.json", vec![]);
        let cursor = Part::merge("hooks", ".cursor/hooks.json", vec![]);
        let rc = Reads::always([".claude/settings.json"]);
        let ru = Reads::always([".cursor/hooks.json"]).maybe([".claude/settings.json"]);
        let mut unnamed = cand("cursor", &cursor, &ru);
        unnamed.named = false;
        let c = choose("hooks", &[cand("claude", &claude, &rc), unnamed], None).unwrap();
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    }

    // A named harness writes a location in preference to a harness that is
    // only in the record.
    #[test]
    fn a_named_harness_writes() {
        let agents = region("AGENTS.md");
        let r = Reads::always(["AGENTS.md"]);
        let mut first = cand("codex", &agents, &r);
        first.named = false;
        let c = choose("instructions", &[first, cand("pi", &agents, &r)], None).unwrap();
        assert_eq!(
            c.roles,
            [
                Role::Shared {
                    location: "AGENTS.md".into(),
                    by: "pi".into()
                },
                Role::Write
            ]
        );
    }

    #[test]
    fn too_many_locations_keep_their_own() {
        let parts: Vec<Part> = (0..=MAX_SEARCH)
            .map(|i| region(&format!("F{i}.md")))
            .collect();
        let reads: Vec<Reads> = (0..=MAX_SEARCH)
            .map(|i| Reads::always([format!("F{i}.md")]))
            .collect();
        let names: Vec<String> = (0..=MAX_SEARCH).map(|i| format!("h{i}")).collect();
        let cands: Vec<Candidate<'_>> = (0..=MAX_SEARCH)
            .map(|i| cand(&names[i], &parts[i], &reads[i]))
            .collect();
        let c = choose("instructions", &cands, None).unwrap();
        assert!(c.roles.iter().all(|r| *r == Role::Write));
    }

    const FILES: [&str; 4] = ["A", "B", "C", "D"];

    /// For each harness: its own location, and the other locations that it
    /// always loads or might load.
    fn arb_world() -> impl Strategy<Value = Vec<(usize, Vec<usize>, Vec<usize>)>> {
        prop::collection::vec(
            (
                0usize..4,
                prop::collection::vec(0usize..4, 0..3),
                prop::collection::vec(0usize..4, 0..2),
            ),
            1..6,
        )
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        // sokf-tests: KIT_P-9
        // sokf-tests: KIT_P-10
        #[test]
        fn minimal_cover(world in arb_world()) {
            let names: Vec<String> = (0..world.len()).map(|i| format!("h{i}")).collect();
            let parts: Vec<Part> = world.iter().map(|(own, _, _)| region(FILES[*own])).collect();
            let reads: Vec<Reads> = world
                .iter()
                .map(|(own, always, maybe)| {
                    let mut a = vec![FILES[*own]];
                    a.extend(always.iter().map(|i| FILES[*i]));
                    Reads::always(a).maybe(maybe.iter().map(|i| FILES[*i]))
                })
                .collect();
            let cands: Vec<Candidate<'_>> = (0..world.len()).map(|i| cand(&names[i], &parts[i], &reads[i])).collect();
            let c = choose("instructions", &cands, None).unwrap();
            let chosen: BTreeSet<String> = c.roles.iter().zip(&cands).map(|(r, cd)| match r {
                Role::Write => cd.part.location(),
                Role::Shared { location, .. } | Role::InPlace { location } => location.clone(),
            }).collect();
            // Every harness is covered, and each chosen location has one writer.
            for (r, cd) in c.roles.iter().zip(&cands) {
                if let Role::Shared { location, by } = r {
                    prop_assert!(cd.reads.loads(location));
                    let w = cands.iter().zip(&c.roles).find(|(o, _)| o.harness == by).unwrap();
                    prop_assert_eq!(w.1, &Role::Write);
                    prop_assert_eq!(&w.0.part.location(), location);
                }
            }
            for l in &chosen {
                let writers = cands.iter().zip(&c.roles).filter(|(cd, r)| **r == Role::Write && &cd.part.location() == l).count();
                prop_assert_eq!(writers, 1);
            }
            // No smaller set of locations covers every harness.
            let all: Vec<&str> = FILES.to_vec();
            for mask in 1u32..16 {
                let set: Vec<&str> = (0..4).filter(|i| mask & (1 << i) != 0).map(|i| all[i]).collect();
                if set.len() >= chosen.len() { continue; }
                let offered = set.iter().all(|l| cands.iter().any(|cd| cd.part.location() == *l));
                let covers = cands.iter().all(|cd| set.iter().any(|l| cd.reads.loads(l)));
                prop_assert!(!(offered && covers), "{set:?} is smaller than {chosen:?}");
            }
            // A warning for exactly each harness that might load two chosen
            // locations.
            for cd in &cands {
                let n = chosen.iter().filter(|l| cd.reads.may_load(l)).count();
                let warned = c.warnings.iter().any(|w| w.starts_with(&format!("{} ", cd.harness)));
                prop_assert_eq!(warned, n > 1);
            }
        }
    }
}
