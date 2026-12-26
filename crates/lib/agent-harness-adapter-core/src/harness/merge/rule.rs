//! The ordered rules of a harness's settings file: the command rules of a list
//! in which the last rule that matches takes effect. The module compares the
//! patterns of the rules, and finds the change that a rule of the tool needs,
//! such as a move to another place, so that every denied command stays denied,
//! and every rule by which the user protects a command keeps its effect.
//!
//! The harness gives the shape of its lists as [`Lists`], so the module
//! contains no harness's format.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use super::{json::get, op::MergeOp};

/// What a rule does with the commands that it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    Allow,
    Ask,
    Deny,
}

impl Effect {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Effect::Allow => "allow",
            Effect::Ask => "ask",
            Effect::Deny => "deny",
        }
    }

    /// The effect that `value` gives, or `None` for a value that the harness
    /// ignores.
    fn of(value: &Value) -> Option<Self> {
        [Effect::Allow, Effect::Ask, Effect::Deny]
            .into_iter()
            .find(|e| value.as_str() == Some(e.as_str()))
    }
}

// sokf:begin rule-lists
/// Where a harness's file has the ordered rules for a command. The harness
/// reads the rules of the object first, and then those of the array.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lists {
    pub(crate) object: Option<ObjectRules>,
    pub(crate) array: Option<ArrayRules>,
}

/// Rules as the members of an object, `{<pattern>: <effect>}`. An outer object
/// has such an object for each action. When the file has an effect instead of
/// either object, that effect is a rule for the pattern `*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ObjectRules {
    /// The path of the outer object.
    pub(crate) path: &'static [&'static str],
    /// The key of the outer object's member with the tool's rules.
    pub(crate) key: &'static str,
    /// The name of the action for a command. Another member of the outer
    /// object also applies to commands when its key, as a pattern, matches
    /// this name.
    pub(crate) action: &'static str,
}

/// Rules as the objects of an array. Each has an action, a pattern, and an
/// effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArrayRules {
    /// The path of the array.
    pub(crate) path: &'static [&'static str],
    /// The key of the member with the action, and the action for a command.
    pub(crate) action: (&'static str, &'static str),
    /// Whether the harness compares the action as plain text, not as a
    /// pattern.
    pub(crate) exact: bool,
    /// The key of the member with the pattern.
    pub(crate) pattern: &'static str,
    /// The key of the member with the effect.
    pub(crate) effect: &'static str,
}
// sokf:end rule-lists

fn strings(path: &[&str]) -> Vec<String> {
    path.iter().map(ToString::to_string).collect()
}

impl ObjectRules {
    /// The path of the object with the tool's rules.
    pub(super) fn path(&self) -> Vec<String> {
        strings(self.path)
            .into_iter()
            .chain([self.key.into()])
            .collect()
    }
}

impl ArrayRules {
    pub(super) fn path(&self) -> Vec<String> {
        strings(self.path)
    }

    /// The array's entry for the rule `pattern` with `effect`.
    pub(super) fn entry(&self, pattern: &str, effect: Effect) -> Value {
        let (key, action) = self.action;
        json!({ (key): action, (self.pattern): pattern, (self.effect): effect.as_str() })
    }
}

/// One of the two containers of [`Lists`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum In {
    Object,
    Array,
}

/// One rule of the tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rule {
    pub(crate) lists: Lists,
    pub(crate) pattern: String,
    pub(crate) effect: Effect,
    /// The path of the first container that the rule can be in, for when
    /// nothing in the file decides between two.
    pub(super) path: Vec<String>,
    /// The rule's value in that container.
    pub(super) value: Value,
    /// The container in which the tool itself wrote the rule, if any. The
    /// merge moves and removes an allowed command only there.
    pub(crate) own: Option<In>,
    /// Whether the tool itself wrote the rule that the object has for this
    /// pattern with another effect, such as a deny for a command that the tool
    /// now allows. The merge then gives that rule the new effect.
    pub(crate) replaces: bool,
}

impl Rule {
    pub(super) fn new(lists: Lists, pattern: String, effect: Effect) -> Self {
        let mut rule = Rule {
            lists,
            pattern,
            effect,
            path: Vec::new(),
            value: Value::Null,
            own: None,
            replaces: false,
        };
        let first = rule.containers().first().copied();
        if let Some((path, value)) = first.and_then(|within| rule.entry_in(within)) {
            (rule.path, rule.value) = (path, value);
        }
        rule
    }

    /// The path of the container of `spot`, and the rule's value there, or
    /// `None` for a place in which the library writes no rule.
    pub(super) fn entry_at(&self, spot: Spot) -> Option<(Vec<String>, Value)> {
        self.entry_in(spot.container()?)
    }

    /// The path of the container `within`, and the rule's value there, or
    /// `None` when the rule's lists don't include the container.
    pub(super) fn entry_in(&self, within: In) -> Option<(Vec<String>, Value)> {
        Some(match within {
            In::Object => (self.lists.object?.path(), self.effect.as_str().into()),
            In::Array => {
                let array = self.lists.array?;
                (array.path(), array.entry(&self.pattern, self.effect))
            }
        })
    }

    /// An op that removes the rule from the container `within`, but only while
    /// the file has the rule there with its effect.
    // sokf-implements: KIT-22_AC-16
    pub(crate) fn removal(&self, within: In) -> Option<MergeOp> {
        let (path, value) = self.entry_in(within)?;
        Some(match within {
            In::Object => MergeOp::exact_member(path, &self.pattern, value),
            In::Array => MergeOp::array_entry(path, value),
        })
    }

    /// An op that removes the object's rule for the pattern, but only while
    /// that rule has `effect`.
    pub(crate) fn member_removal(&self, effect: &Value) -> Option<MergeOp> {
        let path = self.lists.object?.path();
        Some(MergeOp::exact_member(path, &self.pattern, effect.clone()))
    }

    /// The containers in which the rule can be. A denied command has one, so
    /// that its place depends on the rules of that container alone.
    pub(crate) fn containers(&self) -> Vec<In> {
        let object = self.lists.object.map(|_| In::Object);
        let array = self.lists.array.map(|_| In::Array);
        object.into_iter().chain(array).collect()
    }

    /// The container in which `doc` has the rule with its effect. When both
    /// have it, this is the one in which the tool wrote the rule, or else the
    /// one that the harness reads last.
    pub(crate) fn found_in(&self, doc: &Value) -> Option<In> {
        let found = self.all_in(doc);
        let own = self.own.filter(|own| found.contains(own));
        own.or_else(|| found.last().copied())
    }

    /// Every container in which `doc` has the rule with its effect, in the
    /// order in which the harness reads them.
    pub(crate) fn all_in(&self, doc: &Value) -> Vec<In> {
        let mut found: Vec<In> = sequence(doc, &self.lists)
            .iter()
            .filter(|s| s.pattern == self.pattern && s.effect == self.effect)
            .filter_map(|s| s.spot.container())
            .collect();
        found.dedup();
        found
    }

    /// The rule that `doc` has for exactly this pattern, with any effect, in a
    /// container in which the tool's rule can be. The rule of the object comes
    /// first.
    fn seen(&self, doc: &Value) -> Option<Seen> {
        let mut all = sequence(doc, &self.lists).into_iter();
        all.find(|s| s.pattern == self.pattern && s.spot.container().is_some())
    }

    /// Whether `doc` has a rule for exactly this pattern, with any effect, in
    /// a container in which the tool's rule can be.
    pub(crate) fn is_present(&self, doc: &Value) -> bool {
        self.seen(doc).is_some()
    }

    /// The value of the rule that `doc` has for exactly this pattern, with the
    /// effect that it has there. For a denied command, a rule of an array with
    /// another effect gives `None`, because the merge leaves that rule, and
    /// adds the tool's rule beside it.
    pub(crate) fn as_found(&self, doc: &Value) -> Option<Value> {
        let (within, effect) = if let Some(within) = self.found_in(doc) {
            (within, self.effect)
        } else {
            let seen = self.seen(doc)?;
            let within = seen.spot.container()?;
            if self.effect == Effect::Deny && within == In::Array {
                return None;
            }
            (within, seen.effect)
        };
        let (_, value) = Rule {
            effect,
            ..self.clone()
        }
        .entry_in(within)?;
        Some(value)
    }

    /// The value that the object with the tool's rules has for the pattern in
    /// `doc`.
    pub(crate) fn member<'a>(&self, doc: &'a Value) -> Option<&'a Value> {
        get(doc, &self.lists.object?.path())?.get(&self.pattern)
    }
}

/// The place of a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Spot {
    /// The index of a member of the object with the tool's rules.
    Object(usize),
    /// The index of an entry of the array.
    Array(usize),
    /// In a member of the outer object before the one with the tool's rules, or
    /// anywhere in an outer object that doesn't have that member.
    Before,
    /// In a member of the outer object after the one with the tool's rules.
    After,
}

impl Spot {
    pub(super) fn container(self) -> Option<In> {
        match self {
            Spot::Object(_) => Some(In::Object),
            Spot::Array(_) => Some(In::Array),
            Spot::Before | Spot::After => None,
        }
    }
}

/// One rule of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(super) spot: Spot,
    /// The rule's action: the key of its member of the outer object, or the
    /// action of the array's entry.
    pub(crate) action: String,
    pub(crate) pattern: String,
    pub(crate) effect: Effect,
}

impl Seen {
    /// Whether the rule is for every command, such as `"*": "ask"`.
    fn is_for_all(&self) -> bool {
        self.pattern == "*"
    }

    /// Whether both rules have the same action, pattern, and effect.
    pub(crate) fn is_same_rule(&self, other: &Seen) -> bool {
        (&self.action, &self.pattern, self.effect) == (&other.action, &other.pattern, other.effect)
    }

    /// The rule as a message shows it.
    pub(crate) fn shown(&self) -> String {
        let pattern = Value::from(self.pattern.as_str());
        format!("`{pattern}: \"{}\"`", self.effect.as_str())
    }
}

/// The rules of `doc` for a command, in the order in which the harness reads
/// them.
pub(crate) fn sequence(doc: &Value, lists: &Lists) -> Vec<Seen> {
    let mut out = Vec::new();
    if let Some(object) = &lists.object
        && let Some(outer) = get(doc, &strings(object.path))
    {
        members(object, outer, &mut out);
    }
    if let Some(array) = &lists.array {
        let entries = get(doc, &array.path()).and_then(Value::as_array);
        let (key, name) = array.action;
        for (i, entry) in entries.into_iter().flatten().enumerate() {
            let action = entry[key].as_str().unwrap_or_default();
            let applies = action == name || (!array.exact && covers(action, name));
            if let (true, Some(pattern), Some(effect)) = (
                applies,
                entry[array.pattern].as_str(),
                Effect::of(&entry[array.effect]),
            ) {
                out.push(Seen {
                    spot: Spot::Array(i),
                    action: action.into(),
                    pattern: pattern.into(),
                    effect,
                });
            }
        }
    }
    out
}

/// Adds to `out` the rules for a command in `outer`, which is the outer object
/// or an effect in its place.
fn members(object: &ObjectRules, outer: &Value, out: &mut Vec<Seen>) {
    let mut add = |spot, action: &str, pattern: &str, value: &Value| {
        out.extend(Effect::of(value).map(|effect| Seen {
            spot,
            action: action.into(),
            pattern: pattern.into(),
            effect,
        }));
    };
    let Some(actions) = outer.as_object() else {
        add(Spot::Before, "*", "*", outer);
        return;
    };
    let own = actions.keys().position(|k| k == object.key);
    for (at, (action, rules)) in actions.iter().enumerate() {
        let is_own = Some(at) == own;
        if !is_own && !covers(action, object.action) {
            continue;
        }
        let spot = |i| match own {
            _ if is_own => Spot::Object(i),
            Some(own) if own < at => Spot::After,
            _ => Spot::Before,
        };
        match rules.as_object() {
            Some(rules) => {
                for (i, (pattern, effect)) in rules.iter().enumerate() {
                    add(spot(i), action, pattern, effect);
                }
            }
            None => add(spot(0), action, "*", rules),
        }
    }
}

/// What a merge has to do for one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    /// The rule is in the file, in a place where it can stay.
    Nothing,
    /// The member at the index gets the rule's effect.
    Effect(usize),
    /// The rule isn't in the file, and goes to the place.
    Add(Spot),
    /// The rule moves from the first place to the second, whose index counts
    /// the container's entries without the rule itself.
    Move(Spot, Spot),
    /// The merge removes the tool's rule at the place, because the rule gives
    /// way to another rule, or because the file already has the same rule in
    /// the container to which the tool's rule would move.
    Remove(Spot),
    /// The rule isn't in the file, and gives way to another rule.
    GivesWay,
}

/// The number of entries of the container `within` of `lists` in `doc`.
fn len(doc: &Value, lists: &Lists, within: In) -> usize {
    let path = match within {
        In::Object => lists.object.map(|o| o.path()),
        In::Array => lists.array.map(|a| a.path()),
    };
    match path.and_then(|path| get(doc, &path)) {
        Some(Value::Object(members)) => members.len(),
        Some(Value::Array(entries)) => entries.len(),
        // A single effect counts as the rule for every command.
        Some(Value::String(_)) => 1,
        _ => 0,
    }
}

/// The patterns of the allowed commands of `rules`.
pub(crate) fn allowed_patterns<'a>(rules: &[&'a Rule]) -> BTreeSet<&'a str> {
    let allowed = rules.iter().filter(|r| r.effect == Effect::Allow);
    allowed.map(|r| r.pattern.as_str()).collect()
}

/// What a merge has to do for `rule` in `doc`. `allowed` has the patterns of
/// all the allowed commands of the tool.
// sokf-implements: KIT-10_AC-13
// sokf-implements: KIT-10_AC-14
// sokf-implements: KIT-10_AC-15
// sokf-implements: KIT-10_AC-16
// sokf-implements: KIT-10_AC-20
pub(crate) fn change(doc: &Value, rule: &Rule, allowed: &BTreeSet<&str>) -> Change {
    let seen = sequence(doc, &rule.lists);
    if rule.effect == Effect::Allow {
        allow_change(doc, rule, &seen, allowed)
    } else {
        deny_change(doc, rule, &seen)
    }
}

fn deny_change(doc: &Value, rule: &Rule, seen: &[Seen]) -> Change {
    let Some(&within) = rule.containers().first() else {
        return Change::Nothing;
    };
    let list: Vec<&Seen> = seen
        .iter()
        .filter(|s| s.spot.container() == Some(within))
        .collect();
    // Only a member is found by its pattern alone, because an array can have
    // several entries for one pattern.
    let is_rule =
        |s: &&Seen| s.pattern == rule.pattern && (within == In::Object || s.effect == rule.effect);
    let len = len(doc, &rule.lists, within);
    let end = |len| match within {
        In::Object => Spot::Object(len),
        In::Array => Spot::Array(len),
    };
    let Some(at) = list.iter().rposition(is_rule) else {
        return Change::Add(end(len));
    };
    let found = list[at];
    if let (Spot::Object(i), true) = (found.spot, found.effect != rule.effect) {
        return Change::Effect(i);
    }
    let undoes = |s: &&Seen| {
        s.is_for_all() || (s.effect != Effect::Deny && overlap(&s.pattern, &rule.pattern))
    };
    if list[at + 1..].iter().any(undoes) {
        Change::Move(found.spot, end(len - 1))
    } else {
        Change::Nothing
    }
}

/// The index of the last base rule of `seen` for the allowed command
/// `pattern`: a broader rule that allows, or that is for every command. The
/// rules of `allowed` are the tool's own, and so aren't base rules.
fn last_base(seen: &[Seen], pattern: &str, allowed: &BTreeSet<&str>) -> Option<usize> {
    seen.iter().rposition(|s| {
        let is_own = s.effect == Effect::Allow && allowed.contains(s.pattern.as_str());
        let is_broad = s.is_for_all() || s.effect == Effect::Allow;
        !is_own && is_broad && broader(&s.pattern, pattern)
    })
}

/// The guards of `seen`, each with its index. The allowed command `pattern`
/// must not undo them. They are the rules after the last base rule that ask
/// about or deny some of the commands that `pattern` matches.
fn guards<'a>(
    seen: &'a [Seen],
    pattern: &'a str,
    allowed: &BTreeSet<&str>,
) -> impl Iterator<Item = (usize, &'a Seen)> {
    let after = last_base(seen, pattern, allowed).map_or(0, |at| at + 1);
    let is_guard = move |s: &Seen| s.effect != Effect::Allow && overlap(&s.pattern, pattern);
    let rest = seen.iter().enumerate().skip(after);
    rest.filter(move |(_, s)| is_guard(s))
}

fn allow_change(doc: &Value, rule: &Rule, seen: &[Seen], allowed: &BTreeSet<&str>) -> Change {
    let same = |s: &Seen| s.pattern == rule.pattern;
    let mine = seen.iter().rposition(|s| {
        same(s) && s.effect == Effect::Allow && rule.own.is_some() && s.spot.container() == rule.own
    });
    let gives_way = mine.map_or(Change::GivesWay, |at| Change::Remove(seen[at].spot));
    let others = || seen.iter().filter(|s| same(s) && s.effect != Effect::Allow);
    if rule.replaces
        && let Some(Spot::Object(at)) = others()
            .map(|s| s.spot)
            .find(|s| s.container() == Some(In::Object))
    {
        return Change::Effect(at);
    }
    if others().next().is_some() {
        return gives_way;
    }
    let guard = guards(seen, &rule.pattern, allowed).next();
    let end = |within| len(doc, &rule.lists, within);
    let has_array = rule
        .lists
        .array
        .is_some_and(|a| get(doc, &a.path()).is_some_and(Value::is_array));
    let target = match guard.map(|(_, s)| s.spot) {
        // No place in a list with the tool's rules comes before the guard.
        Some(Spot::Before) => None,
        Some(Spot::After) => Some(Spot::Object(end(In::Object))),
        Some(spot) => Some(spot),
        None if has_array => Some(Spot::Array(end(In::Array))),
        None => Some(Spot::Object(end(In::Object))),
    };
    let there = |s: &Seen| same(s) && s.spot.container().is_some();
    match (mine, guard, target) {
        (Some(at), Some((first, _)), Some(to)) if first < at => {
            let mut others = seen
                .iter()
                .enumerate()
                .filter(|(i, s)| *i != at && there(s));
            if others.any(|(_, s)| s.spot.container() == to.container()) {
                Change::Remove(seen[at].spot)
            } else {
                Change::Move(seen[at].spot, to)
            }
        }
        (Some(at), Some((first, _)), None) if first < at => Change::Remove(seen[at].spot),
        _ if seen.iter().any(there) => Change::Nothing,
        (_, _, Some(to)) => Change::Add(to),
        (_, _, None) => Change::GivesWay,
    }
}

/// The rule of `doc` that keeps the allowed command `rule` from taking effect,
/// or `None` when the command takes effect.
// sokf-implements: HAR-10_AC-16
pub(crate) fn obstacle(doc: &Value, rule: &Rule, allowed: &BTreeSet<&str>) -> Option<Seen> {
    let mut seen = sequence(doc, &rule.lists);
    if change(doc, rule, allowed) == Change::GivesWay
        && !seen.iter().any(|s| s.pattern == rule.pattern)
    {
        let guard = guards(&seen, &rule.pattern, allowed).next();
        return guard.map(|(_, s)| s.clone());
    }
    let last = seen
        .iter()
        .rposition(|s| covers(&s.pattern, &rule.pattern))?;
    Some(seen.swap_remove(last)).filter(|s| s.effect != Effect::Allow)
}

/// The rules of `doc` that undo the denied command `pattern`, because they are
/// in a member after the one with the tool's rules.
// sokf-implements: HAR-12_AC-8
pub(crate) fn undoing(doc: &Value, lists: &Lists, pattern: &str) -> Vec<Seen> {
    let seen = sequence(doc, lists);
    let is_kept = |from: usize, by: &str| {
        let mut later = seen[from + 1..].iter();
        later.any(|s| {
            s.effect == Effect::Deny && (covers(&s.pattern, by) || covers(&s.pattern, pattern))
        })
    };
    seen.iter()
        .enumerate()
        .filter(|(i, s)| {
            s.spot == Spot::After
                && s.effect != Effect::Deny
                && overlap(&s.pattern, pattern)
                && !is_kept(*i, &s.pattern)
        })
        .map(|(_, s)| s.clone())
        .collect()
}

/// The guards in `user`, the rules of the user's own settings, that the
/// allowed command `pattern` of a project undoes. `all` has the rules that the
/// harness reads from the user's and the project's settings, and `allowed` the
/// patterns of all the tool's allowed commands. A guard doesn't count when
/// another rule of the project already undoes it, or when a later rule protects
/// its commands again.
// sokf-implements: HAR-10_AC-15
pub(crate) fn undone<'a>(
    user: &'a [Seen],
    all: &[Seen],
    pattern: &'a str,
    allowed: &BTreeSet<&str>,
) -> Vec<&'a Seen> {
    let is_allow = |s: &Seen| s.pattern == pattern && s.effect == Effect::Allow;
    let Some(mine) = all.iter().rposition(is_allow) else {
        return Vec::new();
    };
    let base = last_base(all, pattern, allowed);
    let is_undone = |(i, guard): &(usize, &Seen)| {
        // In a merged file, the project's rule for the same pattern has the
        // place of the user's.
        let same = |s: &Seen| s.action == guard.action && s.pattern == guard.pattern;
        let at = match all.get(*i) {
            Some(s) if s == *guard => Some(*i),
            _ => all.iter().position(same),
        };
        let protects = |s: &Seen| s.effect != Effect::Allow && covers(&s.pattern, &guard.pattern);
        at.is_some_and(|at| at <= mine && base.is_none_or(|base| base < at))
            && !all[mine + 1..].iter().any(protects)
    };
    guards(user, pattern, allowed)
        .filter(is_undone)
        .map(|(_, s)| s)
        .collect()
}

/// `base` with `over` merged into it by key, as a harness merges two settings
/// files: a member that both have keeps its place, and a new one goes at the
/// end.
pub(crate) fn merged(base: Value, over: &Value) -> Value {
    match (base, over) {
        (Value::Object(mut out), Value::Object(new)) => {
            for (key, value) in new {
                let value = match out.get_mut(key) {
                    Some(old) => merged(old.take(), value),
                    None => value.clone(),
                };
                out.insert(key.clone(), value);
            }
            Value::Object(out)
        }
        (_, over) => over.clone(),
    }
}

/// The last rule of `lists` in `doc` that matches every command of `pattern`,
/// if that rule denies them.
pub(crate) fn denial(doc: &Value, lists: &Lists, pattern: &str) -> Option<Seen> {
    let mut seen = sequence(doc, lists).into_iter();
    let last = seen.rfind(|s| covers(&s.pattern, pattern));
    last.filter(|s| s.effect == Effect::Deny)
}

/// The object of rules that means the same as the effect `value` in its place,
/// or `None` when `value` isn't an effect.
// sokf-implements: KIT-10_AC-17
pub(super) fn as_object(value: &Value) -> Option<Value> {
    Effect::of(value)?;
    Some(Value::Object(Map::from_iter([("*".into(), value.clone())])))
}

/// The forms of `pattern` to compare: the whole pattern, and, when it ends in
/// ` *`, the pattern without that ending, because the ending also matches no
/// text. Each `\` becomes a `/`, as the harnesses read it.
fn forms(pattern: &str) -> Vec<Vec<char>> {
    let whole = pattern.replace('\\', "/");
    let short = whole.strip_suffix(" *").map(|p| p.chars().collect());
    std::iter::once(whole.chars().collect())
        .chain(short)
        .collect()
}

/// Whether some text matches both patterns, in which `*` is any text and `?`
/// is one character.
pub(super) fn overlap(a: &str, b: &str) -> bool {
    let meet = |a: &[char], b: &[char]| {
        // `reach[j]` says whether the patterns up to `i` and `j` can match the
        // same text.
        let mut reach = vec![false; b.len() + 1];
        for i in 0..=a.len() {
            let above = std::mem::replace(&mut reach, vec![false; b.len() + 1]);
            for j in 0..=b.len() {
                let (x, y) = (
                    i.checked_sub(1).map(|i| a[i]),
                    j.checked_sub(1).map(|j| b[j]),
                );
                reach[j] = match (x, y) {
                    (None, None) => true,
                    // A `*` matches nothing, or also what the other pattern
                    // matches next.
                    (Some('*'), _) if above[j] => true,
                    (_, Some('*')) if reach[j - 1] => true,
                    (Some('*'), Some(_)) => reach[j - 1],
                    (Some(_), Some('*')) => above[j],
                    (Some(x), Some(y)) => above[j - 1] && (x == y || x == '?' || y == '?'),
                    _ => false,
                };
            }
        }
        reach[b.len()]
    };
    let (a, b) = (forms(a), forms(b));
    a.iter().any(|a| b.iter().any(|b| meet(a, b)))
}

/// Whether `pattern` matches every text that `other` matches. The check treats
/// a `*` of `other` as a character that only a `*` matches, and a `?` as one
/// that only a `?` or a `*` matches. It can therefore give `false` for an
/// unusual pattern that matches every text, but never gives `true` for a
/// pattern that misses one.
pub(super) fn covers(pattern: &str, other: &str) -> bool {
    let whole = |p: &[char], t: &[char]| {
        let mut reach: Vec<bool> = (0..=t.len()).map(|j| j == 0).collect();
        for c in p {
            let above = std::mem::replace(&mut reach, vec![false; t.len() + 1]);
            for j in 0..=t.len() {
                reach[j] = if *c == '*' {
                    above[j] || (j > 0 && reach[j - 1])
                } else {
                    j > 0 && above[j - 1] && (*c == t[j - 1] || (*c == '?' && t[j - 1] != '*'))
                };
            }
        }
        reach[t.len()]
    };
    let forms_of = forms(pattern);
    forms(other)
        .iter()
        .all(|t| forms_of.iter().any(|p| whole(p, t)))
}

/// Whether `pattern` differs from `other`, and matches every text that `other`
/// matches.
fn broader(pattern: &str, other: &str) -> bool {
    pattern != other && covers(pattern, other)
}

#[cfg(test)]
mod tests;
