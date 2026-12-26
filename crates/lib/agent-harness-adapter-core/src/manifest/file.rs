//! The shapes of a manifest file, as serde reads them. An unknown key is an
//! error. The same shapes give the manifest's JSON Schema.

use std::{fmt, marker::PhantomData};

use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, Visitor},
};
use serde_json::Value;

use crate::{
    hook::{Event, ToolKind},
    integration::BlockOrder,
};

/// The version alone, read first, so that a manifest of another version is
/// refused for its version, not for its other keys.
#[derive(Debug, Deserialize)]
pub(crate) struct VersionOnly {
    pub version: u64,
}

/// A text value: the text itself, the contents of a file relative to the
/// manifest's directory, or, for the instructions only, their source.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(untagged))]
#[derive(Debug, Clone)]
pub(crate) enum Text {
    /// The text itself.
    Inline(String),
    /// The contents of a file, copied.
    File(FileRef),
    /// The source from which the item is read, for the instructions only.
    From(FromRef),
}

/// `{ from = "<path>" }`: an item's source, relative to the manifest's
/// directory.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FromRef {
    /// The path, relative to the manifest's directory.
    pub from: String,
}

/// A list of items, or `{ from = "<path>" }`, their source.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(untagged))]
#[derive(Debug, Clone)]
pub(crate) enum Many<T> {
    /// The items.
    List(Vec<T>),
    /// The source from which the items are read.
    From(FromRef),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Many<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = Many<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a list or { from = \"<path>\" }")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, seq: A) -> Result<Many<T>, A::Error> {
                Vec::deserialize(de::value::SeqAccessDeserializer::new(seq)).map(Many::List)
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Many<T>, A::Error> {
                FromRef::deserialize(de::value::MapAccessDeserializer::new(map)).map(Many::From)
            }
        }
        d.deserialize_any(V(PhantomData))
    }
}

/// `{ file = "<path>" }`: a file relative to the manifest's directory.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileRef {
    /// The path, relative to the manifest's directory.
    pub file: String,
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Text;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string, { file = \"<path>\" }, or { from = \"<path>\" }")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Text, E> {
                Ok(Text::Inline(s.to_string()))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Text, A::Error> {
                let key: String = map
                    .next_key()?
                    .ok_or_else(|| de::Error::custom("expected `file` or `from`"))?;
                let path: String = map.next_value()?;
                if let Some(other) = map.next_key::<String>()? {
                    return Err(de::Error::custom(format!("unknown field `{other}`")));
                }
                match key.as_str() {
                    "file" => Ok(Text::File(FileRef { file: path })),
                    "from" => Ok(Text::From(FromRef { from: path })),
                    k => Err(de::Error::unknown_field(k, &["file", "from"])),
                }
            }
        }
        d.deserialize_any(V)
    }
}

impl<'de> Deserialize<'de> for Harnesses {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Harnesses;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("\"all\" or a list of harness ids")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Harnesses, E> {
                Ok(Harnesses::All(s.to_string()))
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, seq: A) -> Result<Harnesses, A::Error> {
                Vec::deserialize(de::value::SeqAccessDeserializer::new(seq)).map(Harnesses::List)
            }
        }
        d.deserialize_any(V)
    }
}

/// A map that keeps its keys in the order written.
#[derive(Debug, Clone)]
pub(crate) struct Ordered<V>(pub Vec<(String, V)>);

impl<'de, V: Deserialize<'de>> Deserialize<'de> for Ordered<V> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Pairs<V>(PhantomData<V>);
        impl<'de, V: Deserialize<'de>> Visitor<'de> for Pairs<V> {
            type Value = Ordered<V>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a table")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(kv) = map.next_entry::<String, V>()? {
                    out.push(kv);
                }
                Ok(Ordered(out))
            }
        }
        d.deserialize_map(Pairs(PhantomData))
    }
}

#[cfg(feature = "schemars")]
impl<V: schemars::JsonSchema> schemars::JsonSchema for Ordered<V> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("Ordered_{}", V::schema_name()).into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        <std::collections::BTreeMap<String, V>>::json_schema(generator)
    }
}

/// `"all"`, or harness ids in the order the tool prefers them.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(untagged))]
#[derive(Debug, Clone)]
pub(crate) enum Harnesses {
    /// `"all"`: every built-in harness.
    All(String),
    /// The listed harnesses.
    List(Vec<String>),
}

/// Which hook entries are the tool's: `{ prefix = ".." }`,
/// `{ contains = ".." }`, or `{ any = [..] }`.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Match {
    /// The command starts with the text.
    Prefix(String),
    /// The command contains the text.
    Contains(String),
    /// The command matches one of the listed matches.
    Any(Vec<Match>),
}

/// An agent skill: `dir`, or `name`, `description`, and `body`, with any
/// `files`.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SkillFile {
    /// A skill directory, relative to the manifest's directory: its
    /// `SKILL.md`, written as it is, and every other file in it except
    /// hidden ones. A skill with `dir` has no other field.
    #[serde(default)]
    pub dir: Option<String>,
    /// The skill's name, of lowercase letters, digits, and `-`.
    #[serde(default)]
    pub name: Option<String>,
    /// When the agent should use the skill.
    #[serde(default)]
    pub description: Option<String>,
    /// The body after the frontmatter.
    #[serde(default)]
    pub body: Option<Text>,
    /// Extra files beside `SKILL.md`, as a map from path to text.
    #[serde(default)]
    pub files: Option<Ordered<Text>>,
}

/// A hook: `command`, a template run by the harness, or `run`, a command run
/// by `agent-harness-adapter hook` with the hook contract, but not both.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HookFile {
    /// The event.
    pub event: Event,
    /// A hook command template, in which the library fills in `{harness}`
    /// and `{event}`.
    #[serde(default)]
    pub command: Option<String>,
    /// A command bridged through `agent-harness-adapter hook`, which reads
    /// the hook input on stdin and writes an answer on stdout.
    #[serde(default)]
    pub run: Option<String>,
    /// The kind of tool call to which the hook is limited, at pre tool and
    /// post tool.
    #[serde(default)]
    pub tools: Option<ToolKind>,
    /// The tool, named as Claude Code names it, such as `SubagentHandback`,
    /// to which the hook is limited, at pre tool and post tool, instead of
    /// a kind. A harness without a matcher for the tool leaves the hook out.
    #[serde(default)]
    #[cfg_attr(feature = "schemars", schemars(length(min = 1)))]
    pub tool_name: Option<String>,
    /// A timeout in seconds.
    #[serde(default)]
    pub timeout: Option<u64>,
    /// Whether the hook runs in the background, while the agent continues its
    /// work. A harness without background hooks leaves the hook out.
    #[serde(default, rename = "async")]
    pub run_async: Option<bool>,
    /// Whether the hook runs in the background, and also wakes the agent when
    /// its command exits with the code 2. A harness that can't wake the agent
    /// leaves the hook out.
    #[serde(default)]
    pub async_rewake: Option<bool>,
    /// The command templates for single harnesses, as a map from harness id
    /// to template.
    #[serde(default)]
    pub commands: Option<Ordered<String>>,
    /// Which entries in a harness's file are this hook's.
    #[serde(default)]
    pub owned: Option<Match>,
}

/// An MCP server: `command`, with `args` and `env`, or `url`, with
/// `headers`.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct McpFile {
    /// The server's name.
    pub name: String,
    /// The program of a local server.
    #[serde(default)]
    pub command: Option<String>,
    /// The local server's arguments.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// The local server's environment variables.
    #[serde(default)]
    pub env: Option<Ordered<String>>,
    /// The URL of a remote server.
    #[serde(default)]
    pub url: Option<String>,
    /// The remote server's HTTP headers.
    #[serde(default)]
    pub headers: Option<Ordered<String>>,
}

/// A tool of an MCP server that the agent can call without asking.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct McpToolFile {
    /// The server's name.
    pub server: String,
    /// The tool's name.
    pub tool: String,
}

/// A subagent or a slash command.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PromptFile {
    /// The name.
    pub name: String,
    /// The description.
    pub description: String,
    /// The prompt, in which a command's `$ARGUMENTS` means the text typed by
    /// the user.
    pub prompt: Text,
}

/// A raw part for one harness.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum PartFile {
    /// Whole files under a directory.
    File {
        /// The harness id.
        harness: String,
        /// The part's name.
        name: String,
        /// The directory, relative to the root.
        dir: String,
        /// The files, as a map from a path relative to `dir` to a text.
        files: Ordered<Text>,
    },
    /// The block between the tool's markers in a file.
    Region {
        /// The harness id.
        harness: String,
        /// The part's name.
        name: String,
        /// The file, relative to the root.
        file: String,
        /// The block.
        block: Text,
    },
    /// Entries in a JSON file, or members in a TOML file, whose name ends in
    /// `.toml`.
    Merge {
        /// The harness id.
        harness: String,
        /// The part's name.
        name: String,
        /// The file, relative to the root.
        file: String,
        /// The merge operations.
        ops: Vec<OpFile>,
    },
}

/// One merge operation on the file's JSON or TOML.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum OpFile {
    /// `value`, once, in the array at `path`.
    ArrayEntry {
        /// The path's keys, from the top level.
        path: Vec<String>,
        /// The entry.
        value: Value,
    },
    /// The member `key`, with the value `value`, in the object at `path`.
    ObjectMember {
        /// The path's keys, from the top level.
        path: Vec<String>,
        /// The member's key.
        key: String,
        /// The member's value.
        value: Value,
    },
    /// The tool's entries, found by `field`, in the array at `path`.
    OwnedEntries {
        /// The path's keys, from the top level.
        path: Vec<String>,
        /// The field that marks an entry as the tool's.
        field: String,
        /// Which values of the field are the tool's.
        owned: Match,
        /// The tool's entries.
        entries: Vec<Value>,
    },
    /// The tool's entries in the groups of the array at `path`.
    GroupEntries {
        /// The path's keys, from the top level.
        path: Vec<String>,
        /// The key of a group's entries.
        entries: String,
        /// The field that marks an entry as the tool's.
        field: String,
        /// Which values of the field are the tool's.
        owned: Match,
        /// The groups, each with the tool's entries under the key `entries`.
        groups: Vec<Value>,
    },
}

/// Declares the item fields once, for the top level and for each scope
/// table, which both contain them, and for [`Items`], which borrows them.
macro_rules! with_items {
    ($($(#[doc = $doc:literal])* $field:ident: $ty:ty,)*) => {
        /// The items of a manifest or of one scope table, borrowed.
        #[derive(Debug, Default, Clone, Copy)]
        pub(crate) struct Items<'a> {
            $(pub $field: Option<&'a $ty>,)*
        }

        impl<'a> Items<'a> {
            /// These items, each replaced by the item of `scope` when `scope`
            /// sets it.
            pub fn with(self, scope: Items<'a>) -> Items<'a> {
                Items { $($field: scope.$field.or(self.$field),)* }
            }
        }

        /// A manifest file of version 1.
        #[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
        #[cfg_attr(feature = "schemars", schemars(title = "AHA manifest"))]
        #[derive(Debug, Clone, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub(crate) struct ManifestFile {
            /// The manifest format's version: 1.
            pub version: u64,
            /// The tool's name, of letters, digits, `-`, `_`, and `.`, but
            /// not of dots alone.
            pub name: String,
            /// `"all"`, the default, or harness ids in the tool's order of
            /// preference. In the project's config, the ids are the list of
            /// the harnesses that the project uses.
            #[serde(default)]
            pub harnesses: Option<Harnesses>,
            /// The command run by bridged hooks and dispatch hooks:
            /// `agent-harness-adapter` by default.
            #[serde(default)]
            pub adapter: Option<String>,
            /// The record file at the project and user scopes, relative to
            /// the scope's root.
            #[serde(default)]
            pub record: Option<String>,
            /// The file of the declined parts, relative to the scope's root.
            #[serde(default)]
            pub declined: Option<String>,
            $($(#[doc = $doc])* #[serde(default)] pub $field: Option<$ty>,)*
            /// For each scope, the items and the paths that replace the top
            /// level's.
            #[serde(default)]
            pub scopes: Option<ScopesFile>,
        }

        /// The items and the paths that one scope replaces.
        #[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
        #[derive(Debug, Clone, Default, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub(crate) struct ScopeFile {
            /// The record file at this scope.
            #[serde(default)]
            pub record: Option<String>,
            /// The file of the declined parts at this scope.
            #[serde(default)]
            pub declined: Option<String>,
            $($(#[doc = $doc])* #[serde(default)] pub $field: Option<$ty>,)*
        }

        impl ManifestFile {
            pub fn items(&self) -> Items<'_> {
                Items { $($field: self.$field.as_ref(),)* }
            }
        }

        impl ScopeFile {
            pub fn items(&self) -> Items<'_> {
                Items { $($field: self.$field.as_ref(),)* }
            }
        }
    };
}

// sokf:begin items
with_items! {
    /// The instructions block, placed by the library between the tool's
    /// markers in the file read by each harness.
    instructions: Text,
    /// Which hook entries are the tool's, for hooks without `owned`.
    hook_match: Match,
    /// The place of the tool's blocks among the blocks of other tools in a
    /// file: `"installed"`, the default, or `"last"`, after the blocks of
    /// every other tool.
    block_order: BlockOrder,
    /// Agent skills, or `{ from = "<dir>" }`.
    skills: Many<SkillFile>,
    /// Hooks, or `{ from = "<hooks file>" }`.
    hooks: Many<HookFile>,
    /// MCP servers, or `{ from = "<MCP JSON file>" }`.
    mcp_servers: Many<McpFile>,
    /// The prefixes of the commands that the agent can run without asking.
    allow_commands: Vec<String>,
    /// The MCP tools that the agent can call without asking.
    allow_mcp_tools: Vec<McpToolFile>,
    /// The prefixes of the commands that the agent must not run. Only the
    /// harnesses that take deny rules write them.
    deny_commands: Vec<String>,
    /// Subagents, or `{ from = "<dir>" }`.
    agents: Many<PromptFile>,
    /// Slash commands.
    commands: Vec<PromptFile>,
    /// Raw parts for one harness.
    parts: Vec<PartFile>,
}
// sokf:end items

/// The scope tables.
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScopesFile {
    /// The table of the project scope.
    #[serde(default)]
    pub project: Option<ScopeFile>,
    /// The table of the user scope.
    #[serde(default)]
    pub user: Option<ScopeFile>,
    /// The table of the local scope.
    #[serde(default)]
    pub local: Option<ScopeFile>,
}
