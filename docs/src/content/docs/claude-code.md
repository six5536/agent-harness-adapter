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

If your config gives an item
[another source](/agent-harness-adapter/reference/config/#the-config), such as
`agents = { from = "team/agents" }`, the migration moves the item into that source
instead, even if the source doesn't exist yet. `CLAUDE.md` then gets a reference to
the source of your instructions, such as `@TEAM.md`, or a copy of the source's text,
for example when the source's path contains a space.

The hooks that move are command hooks on the nine events supported by the adapter
(`SessionStart`, `SessionEnd`, `UserPromptSubmit`, `PreToolUse`,
`PostToolUse`, `Stop`, `PreCompact`, `SubagentStart`, and `SubagentStop`).

A skill moves with its hidden files, such as macOS's `.DS_Store`. These files
don't have to be text, and the copy in `.claude/skills` doesn't contain them. Any
other file of a skill has to be UTF-8 text, and its name and the names of its
folders in the skill have to be valid UTF-8, or the migration stops before it
changes anything.

Each file of a skill or a subagent keeps its permissions and its group when it
moves, so a script stays executable, and a file that only you or one group can
read stays private at its new place. The backup of a file at user scope has the
file's permissions and group too. On Linux, each of these files also keeps its
access control list (ACL), which `setfacl` sets. A file on macOS, on Windows, or
on an NFSv4 mount doesn't keep its list.

A new `AGENTS.md`, `.agents/hooks.json`, or `.claude/settings.json`, and the
copies that the same `install` writes in `.claude`, get the permissions and the
group of the files from which their texts come. On Windows, they get the default
permissions.

If you don't belong to the group of the original file, your system doesn't let
`install` give that group to the new file. The new file's group and all other
users then get only the permissions that both the original group and all other
users had. To let the original group read the file again, run `chgrp` and `chmod`
on the new file, which might need `sudo`.

Linux can also refuse to give the new file an access control list, for example in
a container where a user in the list doesn't exist. The new file then has no list,
and its group and all other users get only the permissions that the list gave both
to them and to every user and group in it.

If `AGENTS.md` or `.agents/hooks.json` already exists, it keeps its own
permissions and group. If more users can read it than can read the file from which
the text comes, the list of moves says so.

The files that `install` writes for other agents, such as `~/.codex/AGENTS.md`,
get the default permissions. So does each file that a later `install` adds to
`.claude`, such as the copy of a new skill. To make such a file private, run
`chmod` on it one time, because later installs keep its permissions.

## What stays

This section refers to the sources in a new config, which are `AGENTS.md`,
`.agents/skills`, `.agents/agents`, and `.agents/hooks.json`. If your config gives
other sources, the same applies to them. The migration leaves this content where it
is:

- Each item for which your config gives no source, because the config leaves the
  item out or contains the item's content itself. If the item moved, `install` would
  give it to no agent. The list of moves shows an entry for your config that would
  give the item a source, such as `skills = { from = ".agents/skills" }`.
- The instructions, the skills, the hooks, or the subagents, if you
  [declined](/agent-harness-adapter/write-once/scopes/#turn-a-part-off-and-on) them for
  Claude Code in `.agents/config.toml`. If a declined item moved, Claude Code would
  no longer load it, because `install` doesn't write declined items into Claude
  Code's files. To give the item to every agent, take it off Claude Code's list
  `without`, and then run `install --migrate`.
- Everything in a file or a folder of Claude Code that your config gives as a
  source, such as `.claude/skills`.
- Text between a tool's markers in `CLAUDE.md` (`<!-- mytool:harness -->` …).
- The text of `CLAUDE.md`, if `CLAUDE.md` and `AGENTS.md` are one file through a
  link, because every agent already reads the text there.
- The text of `CLAUDE.md`, if it imports a file by a relative path, such as
  `@docs/style.md`, and the source of your instructions is in another folder, as
  `~/.agents/AGENTS.md` is for `~/.claude/CLAUDE.md`. Claude Code resolves the path
  from the folder of the text that contains the import, so after a move it wouldn't
  find the file. To give the text to every agent, move the text yourself, and
  correct the path in the import.
- A line of `CLAUDE.md` that imports `AGENTS.md`, such as `@AGENTS.md`, if
  `AGENTS.md` isn't the source of your instructions, because Claude Code loads
  `AGENTS.md` only through that line. A line that imports the source and contains
  other text stays too.
- A document beside the subagents in `.claude/agents`, such as a `README.md`. A
  Markdown file whose first line isn't `---` has no frontmatter, so it is a
  document and not a subagent. Claude Code ignores it too.
- A subagent in a subfolder of `.claude/agents`, such as
  `.claude/agents/review/security.md`, because `install` ignores the subfolders
  of `.agents/agents`. Claude Code still loads the subagent. To give it to every
  agent, move its file directly into `.agents/agents` yourself, and then run
  `install`.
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

- A skill whose folder contains one of your config's sources, because the source
  would move with the skill.
- Permissions, slash commands (`.claude/commands`), `.claude/settings.local.json`,
  and every other setting. They have no standard source yet, so keep them in
  `.claude/`.
- `.mcp.json`, because it is already the standard source of the MCP servers. If your
  config gives another source for them, Claude Code still loads `.mcp.json`. To give
  its servers to every agent, move them to that source yourself. If you declined
  `mcp` for Claude Code, take `mcp` off the list `without` before you move the
  servers. Otherwise, Claude Code no longer loads them after the move.

`install` lists what stays as `not migrated: …` before it moves anything.

## Safety

- If an item's source already contains a file with the same name and the same
  content, the migration leaves the file in both places.
- If an item's source already contains a file with the same name and different
  content, the migration stops and reports both files. The first install notes the
  conflict and installs without migrating. `install --migrate` refuses until you
  merge the two files.
- For a skill or a subagent, the migration looks in the source for one with the
  same folder or file name, and also for one with the same `name` in its
  frontmatter, because `install` names its copies after that `name`. If the
  migration finds either, the two rules above apply.
- The migration compares the text of a skill or a subagent in the same way as
  `status`, which ignores differences such as line endings and the layout of
  Markdown.
- If your config reads a text from a file that would move or change, as
  `prompt = { file = ".claude/agents/a.md" }` does, the migration stops before it
  changes anything, because the config would no longer get the same text.
- If a skill or a subagent is a link, or a skill contains one, the migration
  copies the text behind the link to the new place. It deletes only the link, and
  leaves the files behind it as they are.
- If a link leads two changes of the migration to one file, the migration stops
  before it moves anything and gives both paths. An example is a
  `.claude/settings.json` that contains more than hooks and is a link to
  `.agents/hooks.json`.
- At project scope, files with uncommitted changes stop the migration
  (`--allow-dirty` moves them anyway), so `git diff` shows exactly what moved. Such
  files also stop it if they are behind a link, in a submodule, or in a nested
  repository. The migration also stops if git fails in a repository, and gives git's
  message.
- In a project, the migration stops before it moves anything if a link would make
  it, or the install after it, change a file
  [outside the repository](/agent-harness-adapter/reference/config/#what-a-projects-config-can-change),
  or if a skill or a subagent is a link out of the repository, or a skill contains
  one.
- At user scope (`--scope user`), the migration moves `~/.claude/CLAUDE.md`,
  `~/.claude/skills`, the hooks in `~/.claude/settings.json`, and `~/.claude/agents`
  into `~/.agents/`, or into the sources in your config. Before the move, it backs
  them up to `~/.agents/backup-<time>/`, with each source that it changes. If
  `CLAUDE_CONFIG_DIR` is set, the migration moves your setup from the folder given
  by the variable instead of `~/.claude` (see
  [Moved settings folders](/agent-harness-adapter/write-once/scopes/#moved-settings-folders)).

## After migrating

`uninstall` removes only what the adapter wrote: the copies, the hook entries, and
the reference to your instructions, such as the line `@AGENTS.md`. The moved text,
skills, hooks, and subagents stay in `AGENTS.md` and `.agents/`, or in your config's
other sources.

## Undo the migration

At project scope, `git restore .` brings back the files that moved. Then
delete the new, untracked files listed by `git status`. If the migration moved
files from a submodule or a nested repository, run `git restore .` there too.

At user scope, restore your files from the backup:

1. Copy the backup back to your home directory, without the directories `moved` and
   `outside` if the backup has them.
2. If the backup has the directory `moved`, copy the files in it to the folder given
   by `CLAUDE_CONFIG_DIR`.
3. If the backup has the directory `outside`, copy each file in it to the file's
   whole path, such as `outside/srv/team/RULES.md` to `/srv/team/RULES.md`. These
   files are the changed sources from outside your home directory.
4. Replace each text file that is the backup of a link with a link to the path in
   the file. The backup of a link is such a text file if the link leads to a folder,
   or if its target doesn't exist.
