---
title: Harnesses
description: What each built-in harness installs, item by item.
---

This page lists where each built-in harness installs each item. To choose
harnesses, pass their ids, or `all`, to `--harness`. The table on
[Hooks](/agent-harness-adapter/write-once/hooks/#what-each-agent-can-do)
shows what each harness does with hooks.

Each harness installs the items in these places:

| Harness | Id | Instructions | Hooks | Skills | MCP | Allowed commands | Agents | Commands |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Claude Code | `claude` | `CLAUDE.md` or `AGENTS.md` | `.claude/settings.json` | `.claude/skills` | `.mcp.json` | yes | yes | yes |
| OpenAI Codex | `codex` | `AGENTS.md` | `.codex/hooks.json` | `.agents/skills` | `.codex/config.toml` | – | yes | – |
| Factory Droid | `factory` | `AGENTS.md` | `.factory/hooks.json` | `.agents/skills` | `.factory/mcp.json` | – | yes | yes |
| Gemini CLI | `gemini` | `GEMINI.md`, or `AGENTS.md` when configured | `.gemini/settings.json` | `.agents/skills` | `.gemini/settings.json` | yes | yes | yes |
| GitHub Copilot | `copilot` | `AGENTS.md` | `.github/hooks/<tool>.json` | `.agents/skills` | `.mcp.json` | – | yes | – |
| Cursor | `cursor` | `AGENTS.md` | `.cursor/hooks.json` | `.agents/skills` | `.cursor/mcp.json` | yes | yes | yes |
| Pi | `pi` | `AGENTS.md` (first of `AGENTS.override.md`, `AGENTS.md`, `CLAUDE.md`) | a generated extension, `.pi/extensions/<tool>.ts` | `.agents/skills` | `.pi/mcp.json` | – | – | yes |
| OpenCode | `opencode` | `AGENTS.md` (first of `AGENTS.md`, `CLAUDE.md`), or your source's path in `opencode.json` | a generated plugin, `.opencode/plugins/<tool>.ts` | `.agents/skills` | `opencode.json` | yes | yes | yes |
| Kilo Code | `kilo` | as OpenCode, but with `kilo.json` | a generated plugin, `.kilo/plugins/<tool>.ts` | `.agents/skills` | `kilo.json` (or a shared `opencode.json`) | yes | yes | yes |
| Qwen Code | `qwen` | `AGENTS.md` (or the first file listed in `context.fileName`) | `.qwen/settings.json` | `.agents/skills` | `.qwen/settings.json` | yes | yes | yes |
| Devin CLI and Devin Local | `devin` | `AGENTS.md` | `.devin/hooks.v1.json` | `.agents/skills` | `.devin/mcp_config.json` | yes | yes | – |
| Any `AGENTS.md` agent | `agents` | `AGENTS.md` | – | `.agents/skills` | – | – | – | – |

The paths are those of project scope. At user scope, each harness uses its
directory under the home directory, and at `local` scope (Claude Code and
Copilot), its git-ignored settings file.

A dash means that the harness has no file for the item, or that the format
of its file is not yet confirmed. `install` then lists the item as
`unsupported`.

A tool's own instructions go to `AGENTS.md` for Claude Code when `CLAUDE.md`
has the line `@AGENTS.md` and doesn't already contain the tool's block. They
also go there when there is no `CLAUDE.md`, and either `AGENTS.md` exists or
the same install writes it for another agent. In that second case, `install`
also creates `CLAUDE.md` with only the line `@AGENTS.md`, because Claude Code
loads `AGENTS.md` only through that import. No tool owns that file, so
`uninstall` leaves it. With the config, whose instructions come from
`AGENTS.md`, `install` instead writes `@AGENTS.md` for Claude Code between the
adapter's markers in `CLAUDE.md`, and `uninstall` removes it.

When several harnesses read one location, `install` writes the content there
once, and reports it as `shared` for the other harnesses. These are the
locations read by several harnesses:

- `AGENTS.md`, `.agents/skills`, and `.mcp.json`
- Claude Code's skills and agents, which Cursor and Copilot also read
- Claude Code's files, which Devin also reads
- OpenCode's `opencode.json`, which Kilo Code also reads

## Programs

When `install` asks which agents to install, it selects at the start each
agent whose program is on `PATH`:
`claude`, `codex`, `droid` (Factory Droid), `gemini`, `copilot`,
`cursor-agent`, `pi`, `opencode`, `kilo`, `qwen`, and `devin`.

## After installing

Some agents need a step after an install before they load the new files, and
`install` prints a note about the step:

| Agent | Step after an install |
| --- | --- |
| Codex | Trust the project, approve the new hooks in `/hooks`, and restart. |
| Gemini CLI, Qwen Code | Trust the folder, when folder trust is on. Qwen Code also asks you to approve the project's MCP servers. Restart Qwen Code. |
| Copilot | The repository's hooks run only in a trusted folder. |
| Pi | Trust the project, and run `/reload`. |
| OpenCode | Restart. The hooks need OpenCode 2. |
| Kilo Code | Restart. |
| Devin | Trust the folder. A new session loads the changes. |

The facts about each harness, such as its event names, its input fields, its
answers, and which of them are not yet confirmed, come from the project's
harness requirements, a specification kept with the project's development.
