//! The adapter for any agent that reads `AGENTS.md` (<https://agents.md>)
//! and the shared skills directory `.agents/skills`.

use crate::{
    Error, Result,
    common::{parts, protocol},
    harness::{Context, Harness, Part, Reads, Scope},
    hook::{Answer, Event, HookInput, Output},
    integration::{Integration, Item},
};

/// The generic `AGENTS.md` agent (`agents`). It renders only skills, and the
/// instructions at the project scope.
#[derive(Debug, Clone, Copy, Default)]
pub struct AgentsMd;

const ID: &str = "agents";

fn location(item: Item, cx: &Context) -> Option<&'static str> {
    match item {
        Item::Instructions if cx.scope == Scope::Project => Some("AGENTS.md"),
        Item::Skills => Some(".agents/skills"),
        _ => None,
    }
}

impl Harness for AgentsMd {
    fn id(&self) -> &str {
        ID
    }

    // sokf-implements: HAR-8_AC-1
    fn scopes(&self) -> &[Scope] {
        &[Scope::Project, Scope::User]
    }

    // sokf-implements: HAR-16_AC-2
    fn used(&self, cx: &Context) -> bool {
        crate::common::used::used(cx, &["AGENTS.md"], &[])
    }

    // sokf-implements: HAR-8_AC-2
    // sokf-implements: HAR-8_AC-3
    fn render(&self, integration: &Integration, cx: &Context) -> Result<Vec<Part>> {
        let mut out = Vec::new();
        if let (Some(at), Some(block)) = (
            location(Item::Instructions, cx),
            integration.instructions_block(),
        ) {
            out.push(parts::instructions(at, block));
        }
        if !integration.skills().is_empty() {
            out.push(parts::skills(".agents/skills", integration));
        }
        Ok(out)
    }

    fn hook_events(&self) -> &[Event] {
        &[]
    }

    fn reads(&self, item: Item, cx: &Context) -> Result<Reads> {
        Ok(Reads::always(location(item, cx)))
    }

    /// The harness runs no hooks, so this reads no field of the input. It
    /// keeps a JSON object as the raw input, reads any other JSON value as an
    /// empty object, and returns an error for text that isn't JSON.
    fn parse_hook(&self, event: Event, text: &str) -> serde_json::Result<HookInput> {
        Ok(HookInput::new(ID, event, protocol::raw_object(text)?))
    }

    fn answer(&self, _event: Event, _answer: &Answer) -> Result<Output> {
        Err(Error::Unsupported {
            harness: ID.into(),
            what: "run hooks".into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integration::{Hook, Skill};

    // sokf-tests: HAR-8_AC-1
    // sokf-tests: HAR-8_AC-2
    // sokf-tests: HAR-8_AC-3
    #[test]
    fn instructions_and_skills_only() {
        let i = Integration::new()
            .instructions("x\n")
            .skill(Skill::new("t", "d", "b"))
            .hook(Hook::new(Event::Stop, "t {event}"));
        let cx = Context::new("t", Scope::Project, "/nowhere", None);
        let names: Vec<_> = AgentsMd
            .render(&i, &cx)
            .unwrap()
            .iter()
            .map(|p| format!("{} {}", p.name(), p.location()))
            .collect();
        assert_eq!(names, ["instructions AGENTS.md", "skills .agents/skills"]);
        let user = Context::new("t", Scope::User, "/nowhere", None);
        assert_eq!(AgentsMd.render(&i, &user).unwrap().len(), 1);
        assert_eq!(
            AgentsMd.reads(Item::Instructions, &user).unwrap(),
            Reads::default()
        );
        assert_eq!(AgentsMd.scopes().len(), 2);
        let events = AgentsMd.hook_events();
        assert!(events.is_empty(), "{events:?}");
        assert_eq!(crate::claude::Claude.hook_events().len(), 9);
        assert_eq!(
            AgentsMd.parse_hook(Event::Stop, "{}").unwrap().harness,
            "agents"
        );
        assert!(
            AgentsMd
                .answer(Event::Stop, &Answer::Allow { stderr: None })
                .is_err()
        );
    }
}
