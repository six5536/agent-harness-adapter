---
title: Coming from Claude Code
description: Move CLAUDE.md, .claude/skills, Claude Code's hooks, and .claude/agents into the standard sources, and keep Claude Code working.
---

The first `agent-harness-adapter install` in a repository with a Claude Code
setup offers to move the setup into the standard sources, where every agent
can use it.

Claude Code keeps working: `CLAUDE.md` gets the line `@AGENTS.md`, skills
and subagents are copied back into `.claude/`, and Claude Code's settings get
one entry for each event, which runs your hooks from `.agents/hooks.json`.

```sh
agent-harness-adapter install                     # asks first (answer no to leave the setup where it is)
agent-harness-adapter install --migrate           # moves without asking
```

When `install` runs without a terminal, as in CI or from a script, it doesn't
ask and moves nothing. Instead, it lists the moves that it would make, with a
note. Run `install --migrate` at any time to move what is still in Claude
Code's places.

## What moves

The migration makes these moves:

| From | To | Claude Code then gets |
| --- | --- | --- |
| `CLAUDE.md`'s own text | `AGENTS.md` (under `## From CLAUDE.md` when `AGENTS.md` already has text) | `@AGENTS.md` in `CLAUDE.md` |
| `.claude/skills/<name>` | `.agents/skills/<name>` | a copy in `.claude/skills` |
| hooks in `.claude/settings.json` | `.agents/hooks.json` | one entry per event that runs them ([Hooks](/agent-harness-adapter/write-once/hooks/#how-it-runs)) |
| `.claude/agents/<name>.md` | `.agents/agents/<name>.md` | a copy in `.claude/agents` |

The hooks that move are command hooks on the nine events that the adapter knows
(`SessionStart`, `SessionEnd`, `UserPromptSubmit`, `PreToolUse`,
`PostToolUse`, `Stop`, `PreCompact`, `SubagentStart`, and `SubagentStop`).

## What stays

- Text between a tool's markers in `CLAUDE.md` (`<!-- mytool:harness -->` …).
- Hooks on other events, hooks of a type other than `command`, and hooks that
  already run `agent-harness-adapter`.
- Permissions, slash commands (`.claude/commands`), `.claude/settings.local.json`,
  and every other setting. They have no standard source yet, so keep them in
  `.claude/`.
- `.mcp.json`: it is already the standard source of the MCP servers.

`install` lists each of them as `not migrated: …` before it moves anything.

## Safety

- If the standard sources already contain a file with the same content, the
  migration leaves the file in both places.
- If the standard sources already contain a file with different content, the
  migration stops and reports both files. The first install notes the conflict
  and installs without migrating. `install --migrate` refuses until you merge
  the two files.
- At project scope, files with changes git has not committed stop the
  migration (`--allow-dirty` moves them anyway), so `git diff` shows exactly what moved.
- At user scope (`--scope user`), the migration moves `~/.claude/CLAUDE.md`,
  `~/.claude/skills`, `~/.claude/settings.json`'s hooks, and `~/.claude/agents`
  into `~/.agents/`, after backing them up to `~/.agents/backup-<time>/`.

## After migrating

`uninstall` removes only what the adapter wrote: the `@AGENTS.md` line,
the copies, and the hook entries. The moved text, skills, hooks, and
subagents stay in `AGENTS.md` and `.agents/`.

## Undo the migration

At project scope, `git restore .` brings back the files that moved. Then
delete the new, untracked files listed by `git status`. At user scope, copy
the backup back.
