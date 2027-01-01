# agent-harness-adapter

[![crates.io](https://img.shields.io/crates/v/agent-harness-adapter.svg)](https://crates.io/crates/agent-harness-adapter)

One agent setup, every coding agent. Write your instructions, skills, and
hooks once, in the standard sources (`AGENTS.md` and `.agents/`), and
`agent-harness-adapter` makes Claude Code, OpenAI Codex, Gemini CLI, GitHub
Copilot, Cursor, Factory Droid, Pi, OpenCode, Kilo Code, Qwen Code, Devin,
and any agent that reads `AGENTS.md` use them. You write each hook once, in
Claude Code's format, and it runs in every agent.

A tool in any language can also declare its integration in a manifest file,
and install it with the command. The command writes the integration into each
harness's files, puts shared content in one place, and never overwrites a
change made by the user.

- [Status](#status)
- [Install](#install)
- [Quick start: your own setup](#quick-start-your-own-setup)
- [Quick start: a tool's integration](#quick-start-a-tools-integration)
- [Commands](#commands)
- [Documentation](#documentation)
- [License](#license)

## Status

**Unstable.** `agent-harness-adapter` is at a 0.x version, and its commands, options, and file formats can change in any release.

## Install

```sh
npm install -g @six5536/agent-harness-adapter   # prebuilt binaries
cargo install agent-harness-adapter             # from source
```

Both install the `agent-harness-adapter` command. Rust tools can use the library
[`agent-harness-adapter-core`](https://crates.io/crates/agent-harness-adapter-core)
directly instead.

## Quick start: your own setup

```sh
cd my-repo
agent-harness-adapter install          # asks which agents you use; writes .agents/agent-harness-adapter.toml
```

If the repository is already set up for Claude Code, the first `install`
offers to move `CLAUDE.md`'s text, `.claude/skills`, Claude Code's hooks, and
`.claude/agents` into the standard sources, or, if your config gives other
sources, into those. With `--migrate`, `install` moves them without asking. After
the move, `install` gives Claude Code a reference to each source or a copy of it.
A file with uncommitted changes stops the move, unless you pass `--allow-dirty`.
At user scope, the move backs up the files first.

Then keep everything in the standard sources:

| What | Where | Each agent gets |
| --- | --- | --- |
| Instructions | `AGENTS.md` | read where it is, with `@AGENTS.md` in `CLAUDE.md` for Claude Code and a `context.fileName` entry for Gemini CLI |
| Skills | `.agents/skills/<name>/SKILL.md` | read where they are, with a copy in `.claude/skills` for Claude Code |
| Hooks | `.agents/hooks.json` (Claude Code's format) | in every agent, one entry for each event, which runs your hooks, and in an agent with background hooks, one entry for each of those |
| MCP servers | `.mcp.json` | read where it is, or copied into each agent's config |
| Subagents | `.agents/agents/<name>.md` (Claude Code's format) | copied into each agent's folder |

To refresh the installed agents, run `agent-harness-adapter install` again,
from anywhere in the repository. To add an agent, pass `--harness <id>`. To
remove one, run `agent-harness-adapter uninstall --harness <id>`. Both change
the list of agents in the config, `.agents/agent-harness-adapter.toml`. Commit
the config, so that every clone uses the same agents.

`agent-harness-adapter status` exits with 1 when a copy is out of date, so
that a CI job can check the copies.

For example, a hook in `.agents/hooks.json`:

```json
{"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "scripts/guard.sh"}]}]}}
```

In every agent, `scripts/guard.sh` gets Claude Code's hook input, and answers
as Claude Code reads an answer. For example, to block the tool call, it writes
a reason to stderr and exits with 2.

## Quick start: a tool's integration

A tool declares its integration in a manifest, such as `mytool.harness.toml`:

```toml
version = 1
name = "mytool"
instructions = { file = "agent/instructions.md" }
allow_commands = ["mytool"]

[[skills]]
name = "mytool"
description = "Use mytool to check the project."
body = { file = "agent/skill.md" }

[[skills]]
dir = "agent/skills/review"   # an existing skill directory, copied as it is

[[hooks]]
event = "pre-tool"
tools = "shell"
run = "mytool guard"          # bridged: mytool uses Claude Code's hook protocol

[[mcp_servers]]
name = "mytool"
command = "mytool"
args = ["mcp"]
```

To install the integration and then check it, run:

```sh
agent-harness-adapter install --manifest mytool.harness.toml --harness claude,codex
agent-harness-adapter status  --manifest mytool.harness.toml
```

## Commands

```text
agent-harness-adapter install    # the config, or --manifest <file>; --harness <ids|all>, --scope, --force <part|all>, --migrate
agent-harness-adapter status     # exit 1 when a copy is out of date
agent-harness-adapter disable    # turns parts off, such as the hooks: disable <part>...; --harness <ids|all>
agent-harness-adapter enable     # turns them on again
agent-harness-adapter diff       # how each part you edited differs from what install writes
agent-harness-adapter uninstall  # removes what it wrote, and leaves your sources
agent-harness-adapter hook ...   # the command that installed hooks run
agent-harness-adapter schema <manifest|hooks|hook-input|hook-answer|result>
```

## Documentation

The documentation is at <https://six5536.github.io/agent-harness-adapter/>.

- [Getting started](https://six5536.github.io/agent-harness-adapter/getting-started/) and [coming from Claude Code](https://six5536.github.io/agent-harness-adapter/claude-code/)
- [The command](https://six5536.github.io/agent-harness-adapter/use/command/): every option and exit code
- [The config and the manifest](https://six5536.github.io/agent-harness-adapter/reference/config/), key by key
- [The hook contract](https://six5536.github.io/agent-harness-adapter/reference/hook-contract/) and [what each agent can do](https://six5536.github.io/agent-harness-adapter/write-once/hooks/#what-each-agent-can-do)
- [Harnesses](https://six5536.github.io/agent-harness-adapter/reference/harnesses/): where each agent's files go

## License

MIT. See [LICENSE](https://github.com/six5536/agent-harness-adapter/blob/main/LICENSE).
