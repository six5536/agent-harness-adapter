//! The command rules of OpenCode and Kilo Code: the tool's allowed and denied
//! commands as ordered rules, and the remarks about the conflicts with other
//! rules that no place in the file resolves.
//!
//! The library only warns about these conflicts, because each fix would do more
//! harm:
//!
//! - An allowed command of a project can undo a rule in the user's own settings.
//!   The library still writes the command, because the project's file would
//!   otherwise depend on who ran the install.
//! - In Kilo Code, a member after `bash` can undo a denied command. The library
//!   doesn't move `bash`, because the user's own rules could then allow more.
//!
//! One conflict gets no warning. Kilo Code merges the settings files by key, so
//! a project's denied command takes the place of the user's rule with the same
//! pattern, and a later broad rule of the user's can undo it.

use std::collections::BTreeSet;

use serde_json::Value;

use super::plugin::Layout;
use crate::{
    fs::{read_text, shown_from_home},
    harness::{
        ArrayRules, Context, Effect, Lists, MergeOp, ObjectRules, PartResult, Remarks, Rule, Scope,
        State, rule,
    },
    integration::{Integration, Item},
    jsonc,
};

/// The member of the settings that has the rules of each action.
const PERMISSION: &str = "permission";

/// The rules of `permission.bash`, in an agent whose action for a shell
/// command is `action`.
pub(crate) const fn bash_rules(action: &'static str) -> ObjectRules {
    ObjectRules {
        path: &[PERMISSION],
        key: "bash",
        action,
    }
}

/// A command prefix as the pattern of a permission rule.
fn bash_pattern(prefix: &str) -> String {
    format!("{prefix} *")
}

/// A command prefix as the resource of a policy.
fn policy_resource(prefix: &str) -> String {
    format!("shell:{}", bash_pattern(prefix))
}

/// The ordered rules of the array `array` alone.
fn alone(array: ArrayRules) -> Lists {
    Lists {
        object: None,
        array: Some(array),
    }
}

/// The value of `text`, or `None` for a file that is absent or doesn't parse.
fn parsed(text: Option<String>) -> Option<Value> {
    jsonc::parse(&text?).ok()
}

/// Whether Kilo Code refuses a settings file with the value `doc`, because it
/// has the key `permissions` of OpenCode 2, at the top level or for one agent.
pub(crate) fn has_permissions_list(doc: &Value) -> bool {
    let agents = ["agents", "agent", "mode"].map(|key| doc[key].as_object());
    let agents = agents.into_iter().flatten().flat_map(|a| a.values());
    let mut all = std::iter::once(doc).chain(agents);
    all.any(|v| v.get("permissions").is_some())
}

impl Layout {
    /// The operations for the allowed and the denied commands of
    /// `integration`: the allowed commands that aren't denied, the denied
    /// commands in `permission.bash`, and then the denied commands in the
    /// policies, in an agent that has them. The record of a version up to
    /// 0.7.1 is a hash of the first two in this order.
    pub(super) fn command_rules(&self, integration: &Integration) -> Vec<MergeOp> {
        let denied = integration.denied_commands();
        let members = Lists {
            array: None,
            ..self.rules
        };
        let allowed = integration.allowed_commands().iter();
        let allowed = allowed
            .filter(|p| !denied.contains(p))
            .map(|p| MergeOp::rule(self.rules, bash_pattern(p), Effect::Allow));
        let in_bash = denied
            .iter()
            .map(|p| MergeOp::rule(members, bash_pattern(p), Effect::Deny));
        let in_policies = self.policies.iter().flat_map(|policies| {
            let resources = denied.iter().map(|p| policy_resource(p));
            resources.map(|r| MergeOp::rule(alone(*policies), r, Effect::Deny))
        });
        allowed.chain(in_bash).chain(in_policies).collect()
    }

    /// The notes and the warnings about the command rules after an install.
    /// `parts` are the results of the harness's parts, and `after` gives the
    /// text of a file as the install leaves it.
    pub(crate) fn remarks(
        &self,
        cx: &Context,
        integration: &Integration,
        parts: &[PartResult],
        after: &dyn Fn(&str) -> Option<String>,
    ) -> Remarks {
        let mut out = Remarks::default();
        let part = parts.iter().find(|p| p.part == Item::Permissions.as_str());
        let Some(part) = part.filter(|p| {
            // A part that the install left as it was, because the user declined
            // or edited it, gets no remarks.
            p.state != State::Skipped && (p.state != State::Edited || p.wrote())
        }) else {
            return out;
        };
        let Some(doc) = parsed(after(&part.path)) else {
            return out;
        };
        let ops = self.command_rules(integration);
        let rules: Vec<&Rule> = ops.iter().filter_map(MergeOp::as_rule).collect();
        let allowed = rule::allowed_patterns(&rules);
        for rule in rules.iter().filter(|r| r.effect == Effect::Allow) {
            out.notes
                .extend(self.obstacle_note(&doc, &part.path, rule, &allowed));
        }
        if cx.scope == Scope::Project {
            let user = UserRules::read(self, cx, after);
            for rule in rules.iter().filter(|r| r.effect == Effect::Allow) {
                out.warnings.extend(user.warnings(self, rule, &allowed));
            }
        }
        if self.policies.is_none() {
            for command in integration.denied_commands() {
                let undoing = rule::undoing(&doc, &self.rules, &bash_pattern(command));
                out.warnings.extend(undoing.iter().map(|seen| {
                    let member = &seen.action;
                    format!(
                        "{}: the rule {} of `{PERMISSION}.{member}` in {} undoes the denied command `{command}`, because `{PERMISSION}.{member}` comes after `{PERMISSION}.bash`. Move `{member}` before `bash`",
                        self.harness,
                        seen.shown(),
                        part.path
                    )
                }));
            }
        }
        out
    }

    /// The note about the rule of `doc`, the file at `path`, that keeps the
    /// allowed command `rule` from taking effect.
    fn obstacle_note(
        &self,
        doc: &Value,
        path: &str,
        rule: &Rule,
        allowed: &BTreeSet<&str>,
    ) -> Option<String> {
        let policies = self.policies.map(alone);
        let resource = format!("shell:{}", rule.pattern);
        let policy = policies.and_then(|lists| rule::denial(doc, &lists, &resource));
        let seen = policy.or_else(|| rule::obstacle(doc, rule, allowed))?;
        Some(format!(
            "the rule {} in {path} keeps the allowed command `{}` from taking effect",
            seen.shown(),
            command(rule)
        ))
    }
}

/// The command prefix of `rule`, a permission rule.
fn command(rule: &Rule) -> &str {
    rule.pattern.strip_suffix(" *").unwrap_or(&rule.pattern)
}

/// The user's own settings of an agent, and the settings of a project.
struct UserRules {
    /// The user's settings files, in the order in which the agent reads them,
    /// each with its path as a message shows it.
    files: Vec<(String, Value)>,
    /// The project's settings files, in the order in which the agent reads
    /// them.
    project: Vec<Value>,
}

impl UserRules {
    /// The settings of the agent of `layout`. A file that can't be read or
    /// parsed counts as absent.
    fn read(layout: &Layout, cx: &Context, after: &dyn Fn(&str) -> Option<String>) -> Self {
        let files = layout.user_config.iter().filter_map(|name| {
            let path = cx.user_path(&format!("{}/{name}", layout.user_dir))?;
            let doc = parsed(read_text(&path).ok().flatten())?;
            let home = cx.user_root.as_deref().unwrap_or(&cx.root);
            Some((shown_from_home(home, &path), doc))
        });
        let project = std::iter::once(&layout.config).chain(layout.also_config);
        UserRules {
            files: files.collect(),
            project: project.filter_map(|name| parsed(after(name))).collect(),
        }
    }

    /// The warnings about the rules of the user's settings that the allowed
    /// command `rule` of the project undoes.
    fn warnings(&self, layout: &Layout, rule: &Rule, allowed: &BTreeSet<&str>) -> Vec<String> {
        if !self.project.iter().any(|doc| rule.found_in(doc).is_some()) {
            return Vec::new();
        }
        let lists = &rule.lists;
        let docs = self.files.iter().map(|(_, doc)| doc);
        let (user, all) = if layout.merges_files {
            let merge = |base, doc| rule::merged(base, doc);
            let user = docs.fold(Value::Object(serde_json::Map::new()), merge);
            let all = self.project.iter().fold(user.clone(), merge);
            (rule::sequence(&user, lists), rule::sequence(&all, lists))
        } else {
            let rules = |doc| rule::sequence(doc, lists);
            let user: Vec<_> = docs.flat_map(rules).collect();
            let project = self.project.iter().flat_map(rules);
            let all = user.iter().cloned().chain(project).collect();
            (user, all)
        };
        let mut out = Vec::new();
        for guard in rule::undone(&user, &all, &rule.pattern, allowed) {
            let resource = format!("shell:{}", guard.pattern);
            let docs = || self.files.iter().map(|(_, doc)| doc).chain(&self.project);
            let is_denied = layout.policies.is_some_and(|policies| {
                docs().any(|doc| rule::denial(doc, &alone(policies), &resource).is_some())
            });
            let has = |(_, doc): &&(String, Value)| {
                let mut seen = rule::sequence(doc, lists).into_iter();
                seen.any(|s| s.is_same_rule(guard))
            };
            if let Some((path, _)) = self.files.iter().rfind(has).filter(|_| !is_denied) {
                out.push(format!(
                    "{}: the allowed command `{}` of the project undoes the rule {} of your own settings in {path}",
                    layout.harness,
                    command(rule),
                    guard.shown(),
                ));
            }
        }
        out
    }
}
