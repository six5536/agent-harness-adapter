---
title: Coming from Claude Code
description: Move CLAUDE.md, .claude/skills, Claude Code's hooks, and .claude/agents into the standard sources, and keep Claude Code working.
---

The first `agent-harness-adapter install` in a repository with a Claude Code
setup offers to move the setup into the standard sources, where every agent
can use it.

Claude Code keeps working: `CLAUDE.md` gets the line `@AGENTS.md`, skills
and subagents are copied back into `.claude/`, and Claude Code's settings get
one entry for each event and one for each background hook, which run your hooks
from `.agents/hooks.json`.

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
| hooks in `.claude/settings.json` | `.agents/hooks.json` | one entry per event and one per background hook, which run them ([Hooks](/agent-harness-adapter/write-once/hooks/#how-it-runs)) |
| `.claude/agents/<name>.md` | `.agents/agents/<name>.md` | a copy in `.claude/agents` |

The hooks that move are command hooks on the nine events that the adapter knows
(`SessionStart`, `SessionEnd`, `UserPromptSubmit`, `PreToolUse`,
`PostToolUse`, `Stop`, `PreCompact`, `SubagentStart`, and `SubagentStop`).

A skill moves with its hidden files, such as macOS's `.DS_Store`. These files
don't have to be text, and the copy in `.claude/skills` doesn't contain them. Any
other file of a skill has to be UTF-8 text, and its name and the names of its
folders in the skill have to be valid UTF-8, or the migration stops before it
changes anything.

Each file of a skill or a subagent keeps its permissions when it moves, so a
script stays executable, and a file that only you can read stays private at its
new place. The backup of a file at user scope has the file's permissions too.

A new `AGENTS.md`, `.agents/hooks.json`, or `.claude/settings.json`, and the
copies that the same `install` writes in `.claude`, get the permissions of the
files from which their texts come. On Windows, they get the default permissions.

If `AGENTS.md` or `.agents/hooks.json` already exists, it keeps its own
permissions. When more users can read it than the file from which the text comes,
the list of moves says so.

The files that `install` writes for other agents, such as `~/.codex/AGENTS.md`,
get the default permissions. So does each file that a later `install` adds to
`.claude`, such as the copy of a new skill. To make such a file private, run
`chmod` on it one time, because later installs keep its permissions.

## What stays

- Text between a tool's markers in `CLAUDE.md` (`<!-- mytool:harness -->` …).
- The text of `CLAUDE.md`, if `CLAUDE.md` and `AGENTS.md` are one file through a
  link, because every agent already reads the text there.
- A document beside the subagents in `.claude/agents`, such as a `README.md`. A
  Markdown file whose first line isn't `---` has no frontmatter, so it is a
  document and not a subagent. Claude Code ignores it too.
- Hooks on other events, hooks of a type other than `command`, and hooks that
  already run `agent-harness-adapter`.
- Every hook in `.claude/settings.json`, if the file contains a comment,
  because the move would delete the file's comments. Move these hooks by hand.
- A skill that contains a git repository, such as a submodule or a clone,
  because only git can move a submodule, and a skill moved without its repository
  would get no more updates. Claude Code still loads the skill. To give a
  submodule to every agent, move it yourself, and then run `install`:

  ```sh
  mkdir -p .agents/skills
  git mv .claude/skills/a .agents/skills/a
  ```

  If one of the skill's files isn't text, such as an image, leave the skill where
  it is, because an install refuses such a skill in `.agents/skills`. An install
  ignores hidden files, such as `.git`.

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
- If a skill or a subagent is a link, or a skill contains one, the migration
  copies the text behind the link to the new place. It deletes only the link, and
  leaves the files behind it as they are.
- If a link leads two changes of the migration to one file, the migration stops
  before it moves anything and gives both paths. An example is a
  `.claude/settings.json` that contains more than hooks and is a link to
  `.agents/hooks.json`.
- At project scope, files with changes git has not committed stop the
  migration (`--allow-dirty` moves them anyway), so `git diff` shows exactly what moved.
  Such files also stop it if they are behind a link, in a submodule, or in a
  nested repository.
  The migration also stops if git fails in a repository, and gives git's message.
- In a project, the migration stops before it moves anything if a link would make
  it, or the install after it, change a file
  [outside the repository](/agent-harness-adapter/reference/config/#what-a-projects-config-can-change),
  or if a skill or a subagent is a link out of the repository, or a skill contains
  one.
- At user scope (`--scope user`), the migration moves `~/.claude/CLAUDE.md`,
  `~/.claude/skills`, `~/.claude/settings.json`'s hooks, and `~/.claude/agents`
  into `~/.agents/`, after backing them up to `~/.agents/backup-<time>/`.
  If `CLAUDE_CONFIG_DIR` is set, the migration moves them from the folder that
  the variable gives instead of `~/.claude` (see
  [Moved settings folders](/agent-harness-adapter/write-once/scopes/#moved-settings-folders)).

## After migrating

`uninstall` removes only what the adapter wrote: the `@AGENTS.md` line,
the copies, and the hook entries. The moved text, skills, hooks, and
subagents stay in `AGENTS.md` and `.agents/`.

## Undo the migration

At project scope, `git restore .` brings back the files that moved. Then
delete the new, untracked files listed by `git status`. If the migration moved
files from a submodule or a nested repository, run `git restore .` there too.

At user scope, copy the backup back to your home directory, without the
`moved` directory if the backup has one. Copy the files in `moved` to the
folder that `CLAUDE_CONFIG_DIR` gives. The backup of a link to a folder, or of a
link whose target doesn't exist, is a text file that contains the path in the
link. Replace each such file with a link to that path.
