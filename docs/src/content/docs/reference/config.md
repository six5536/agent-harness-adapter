---
title: The config and the manifest
description: .agents/agent-harness-adapter.toml and a tool's manifest, key by key.
---

The config and a tool's manifest share one format: TOML, or JSON when the
file name ends in `.json`. `agent-harness-adapter schema manifest` prints its
[JSON Schema](/agent-harness-adapter/schema/manifest.v1.json).

## The config

The first `install` writes `.agents/agent-harness-adapter.toml` (at user
scope `~/.agents/agent-harness-adapter.toml`):

```toml title=".agents/agent-harness-adapter.toml"
version = 1
name = "agents"

instructions = { from = "AGENTS.md" }
skills       = { from = ".agents/skills" }
hooks        = { from = ".agents/hooks.json" }
mcp_servers  = { from = ".mcp.json" }
agents       = { from = ".agents/agents" }
```

The commands look for the config from the working directory upwards to the
repository's root, or, outside git, to the first `.agents`, and never at or
above the home directory. The config's paths are relative to the directory
that contains its `.agents`.

To keep a file elsewhere, change its source. To declare more, add any key
from the table below, for example `commands` or `allow_commands`.

The `agents` key means subagents, and `name = "agents"` is only the name of
your setup's markers and record.

## Keys

The config and a manifest take these keys:

| Key | Value |
| --- | --- |
| `version` | `1` |
| `name` | The tool's name. The region markers are `<!-- <name>:harness -->`. |
| `harnesses` | `"all"` (default), or ids in order of preference. The earliest writes a file shared by several harnesses. |
| `adapter` | The command run by bridged and dispatched hooks (default `agent-harness-adapter`), for example an absolute path. |
| `record`, `declined` | Paths under the scope's root (defaults `.<name>/harness.toml`, `.<name>/harness.local.toml` at local scope, and `.<name>/config.toml`). |
| `instructions` | Text placed between the tool's markers in each harness's instructions file, or `{ from = "<file>" }`, a source. |
| `skills` | Each `dir` (a skill directory: its `SKILL.md` as it is, and every other file in it but the hidden ones), or `name`, `description`, `body`, and `files` (path → text). Or `{ from = "<dir>" }`, every skill directory in it. |
| `hooks` | Each `event`, then `run` (bridged) or `command` (a template), `tools` or `tool_name`, `timeout` (seconds), `commands` (harness → template), and `owned`. Or `{ from = "<hooks file>" }`. |
| `hook_match` | Which hook entries are the tool's: `{ prefix }`, `{ contains }`, or `{ any = [..] }`. |
| `block_order` | `"installed"` (default) or `"last"`, which puts the tool's blocks after every other tool's in a shared file, with the opening marker `<!-- <name>:harness last -->`. |
| `mcp_servers` | Each `name`, then `command`, `args`, and `env`, or `url` and `headers`. Or `{ from = "<MCP JSON file>" }`. |
| `allow_commands`, `allow_mcp_tools` | What the agent may run without asking: command prefixes for `allow_commands`, and `{ server, tool }` for `allow_mcp_tools`. |
| `deny_commands` | Command prefixes that the agent must not run, written only for the harnesses that take a deny rule. |
| `agents`, `commands` | Each `name`, `description`, and `prompt`. For agents, also `{ from = "<dir>" }`, with each `<name>.md` kept as written. |
| `parts` | Raw `file`, `region`, or `merge` parts for one harness. |
| `scopes.<scope>` | Items, `record`, and `declined`, which replace those of the top level at that scope. |

Any text is a string, or `{ file = "<path>" }`, from which the adapter
copies the file's contents. The path is relative to the manifest.

The adapter reads an item given as `{ from = "<path>" }` from that source.
It writes nothing for an agent that loads the source where it is
(`shared … (…, in place)`). It points Claude Code at an instructions source
under the root, at the project and user scopes. At the project scope, it also
points Gemini CLI and Qwen Code at an instructions source that is a file at the
root and isn't one of their default context files. Every other agent and item
gets a copy, except the hooks of a hooks file, which every agent runs through
the adapter's dispatcher. The adapter leaves every tool's block, such as sokf's,
out of a copy of the instructions, because each tool writes its own block into
each agent.

A missing source installs nothing, and the result lists it as
`missing source`. The `--json` output lists every missing source. The text
output lists one only when it isn't the config's standard source for its item,
because you might not use that item.

## Hooks

A hook's `event` is one of `session-start`, `session-end`, `prompt-submit`,
`pre-tool`, `post-tool`, `stop`, `pre-compact`, `subagent-start`, or
`subagent-stop`. Only Claude Code and Codex run the last two. Its `tools` is
one of `shell`, `read`, `write`, or `mcp`, and limits only a `pre-tool` or
`post-tool` hook. Instead of `tools`, `tool_name` limits such a hook to one
tool, by Claude Code's name for it, such as `SubagentHandback`. Only Claude
Code installs that hook, and only if the name has only letters. Every other
agent leaves the hook out, and the install says so in a note.

A hook gives its command in one of two ways:

- `run = "<command>"`: bridged. The harness runs
  `agent-harness-adapter hook --tool <name> <harness> <event> -- <command>`,
  and your command uses [the hook contract](/agent-harness-adapter/reference/hook-contract/).
- `command = "<template>"`: run as it is, in the harness's own protocol.
  The adapter fills in `{harness}` and `{event}`, and `{{` and `}}` are
  literal braces.

## Versioning

The manifest's `version` changes only in a release that says so. Before 1.0,
a minor release can contain breaking changes.
