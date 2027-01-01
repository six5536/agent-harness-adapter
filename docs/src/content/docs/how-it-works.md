---
title: How it works
description: The terms used in the rest of the documentation, and what install and the hooks do.
---

This page defines the terms used in the rest of the documentation, and
describes what `install` and the hooks do.

## Agents and harnesses

A _harness_ is a coding agent that the adapter can write files for, such as
Claude Code, Codex, or Cursor. The command line calls them harnesses
(`--harness claude,codex`), and the documentation calls them agents. Each has an id, listed on
[Harnesses](/agent-harness-adapter/reference/harnesses/). One id, `agents`,
means any other agent that reads `AGENTS.md`.

## Sources

A _source_ is a file or folder that you keep for every agent to use:
`AGENTS.md`, `.agents/skills`, `.agents/hooks.json`, `.mcp.json`, and
`.agents/agents`. The config, `.agents/agent-harness-adapter.toml`, lists
them (`instructions = { from = "AGENTS.md" }`, …). You edit the sources, and
the adapter never changes your text in them.

```text
AGENTS.md           ┐                  ┌─▶ read where it is (in place)
.agents/skills/     │                  ├─▶ pointed at it
.agents/hooks.json  ├─▶  install  ─────┤
.mcp.json           │                  └─▶ a copy, in its own format
.agents/agents/     ┘
```

For each source and each agent, `install` chooses one of three ways to give
the agent the source:

| | When | What `install` prints |
| --- | --- | --- |
| **In place** | the agent already reads the source where it is (Codex reads `AGENTS.md`) | `shared  AGENTS.md (instructions, in place)` |
| **Pointed at** | the agent can be told to read it (Claude Code through `@AGENTS.md` in `CLAUDE.md`, Gemini CLI through `context.fileName`, OpenCode through `instructions` in `opencode.json`) | `created CLAUDE.md (instructions)` |
| **Copied** | neither (Claude Code's skills, every agent's subagents) | `created .claude/skills (skills)` |

An agent that reads a source in place, or is pointed at it, sees each edit
to the source straight away. A copy gets your edits at the next `install`,
and `status` tells you when a copy is out of date.

An agent also reads a source in place through a symbolic link, such as a
`.claude/skills` that leads to `.agents/skills`, or a `CLAUDE.md` that leads
to `AGENTS.md`. Where only one skill is a link, such as `.claude/skills/review`,
`install` copies the others. `uninstall` never deletes a file of a source,
even when a link leads to it.

When another agent reads one agent's copy, as Kilo Code reads OpenCode's
`opencode.json`, `install` prints `shared … (…, by opencode)` for the second
agent.

## What install writes, and what it leaves

The adapter changes only its own content:

- In an instructions file such as `CLAUDE.md`, a _region_ between markers,
  `<!-- agents:harness -->` … `<!-- /agents:harness -->`. Your text around
  the region stays, and so does an example of these markers in fenced code.
- In a settings file such as `.claude/settings.json`, its own entries. Your
  settings and hooks stay, and so do your comments. The adapter deletes a
  comment only when it replaces or removes one of its own entries, and the
  comment is inside that entry, or after the entry on the same line. An
  `uninstall` keeps an object, an array, or a file that contains nothing but
  your comments.
- Whole files and folders created by the adapter, such as copied skills and
  generated plugins.

A settings file in JSON can contain `//` and `/* */` comments, and trailing
commas. A file with a fault, such as a missing comma, stops the install
before it writes anything. The same happens when the adapter has to change a
file that has both a comment and the same key twice in one object.

The adapter keeps a _record_ of what it wrote, `.agents/harness.toml`.
With the record, it can tell a part that is out of date with your sources
(`stale`) from a part changed by hand (`edited`), which it leaves as you
changed it. Commit the record with the rest of the project.

The allowed and denied commands of OpenCode and Kilo Code are an exception,
because their order decides which one takes effect. If you move such a command,
or change its effect, such as `allow` to `ask`, the part doesn't become
`edited`. The page on
[commands and permissions](/agent-harness-adapter/write-once/commands-and-permissions/#allowed-commands-and-mcp-tools)
describes what `install` does with the command.

When you remove something from your sources or your config, such as a skill,
a hook, or an allowed command, the next `install` removes it from the
agents' files, and `uninstall` removes it too. Until then, `status` reports
the part as `stale`. The same happens to the earlier copy of a part that
moved to another file, or that another agent's file now covers. A part is also
`stale` when a script in your sources is executable, but its copy isn't.

The adapter removes only content that the record lists and that still matches
the record. The following content stays:

- Content that you changed, with a warning at each run, until you delete it
  or run `install --force <part>`.
- A file whose text the setup takes from that same file, such as each file of
  a skill that you keep in `.claude/skills/review` and give in the config as
  `{ dir = ".claude/skills/review" }`. If you remove the skill from the
  config, the agent still loads it until you delete the folder.
- Your own skill, agent, or other whole file in an agent's folder, with a
  warning, if `install` found it there with the text of your sources, and you
  later removed or renamed the item in your sources. For example, you wrote
  `.claude/agents/review.md` yourself, and then copied it to `.agents/agents`.
  The file stays even with `--force`, because it might be the only one with the
  text. An `uninstall` leaves your file too. If your sources still contain its
  text, both commands delete the file. After an `install` updates your file to a
  new text, the file counts as the adapter's.

  In a linked folder, such a file stays unless the record shows that the adapter
  created it. If you delete the record, the next `install` treats every copy
  that it finds as your own.
- A skill, an agent, or another whole file that the record doesn't list, with a
  warning, if its text differs from that in your sources. For example, you wrote
  `.claude/agents/review.md` before the first `install`, and your sources have
  another version of it, so the part was `edited` from the start. An `uninstall`
  leaves the file, even with `--force`. If such a file belongs to a skill, the
  whole skill stays, except in a linked folder, where the `uninstall` deletes the
  files that have the text of your sources.

  A copy that the adapter made and you changed can stay for the same reason. An
  `uninstall` without `--force` leaves the copy and takes the agent out of the
  record, so a later `uninstall --force` leaves the copy too. To remove the copy,
  use `--force` at the first `uninstall`, or delete the copy by hand.
- A skill or another whole file installed by version 0.7.1 or earlier, with a
  warning, if you removed it from your sources or your config before the first
  `install` with a later version. The same applies to a file that version 0.7.1
  added to the record, changed there, or took out of it, after a later version
  had run, for example in a project where people use both versions. The record of
  the earlier version doesn't show whether the adapter wrote the file. The
  adapter still removes a file of its hooks. It also removes a file whose text
  your sources still contain, unless another file of the same skill stays.

  Your own skill doesn't stay if the config gave it from an agent's folder and
  now gives another skill of the same name. The first `install` after version
  0.7.1 or earlier replaces each file that the other skill also has, and an
  `uninstall` deletes these files, so copy the folder to another place first.
- A permission or an MCP server that was already in the file when the
  adapter first added the same one, in version 0.8.0 or later, even after an
  `uninstall`. If you remove it and `install` writes it again, the adapter
  treats it as one of the adapter's own entries.
- A permission or an MCP server in a part of the setup for which the record
  has nothing, such as after an `uninstall`, after the record was deleted, or
  when the part was `edited` from the first `install`. An `uninstall` leaves
  such an entry with a warning, even with `--force`, because nothing shows
  whether the adapter wrote the entry. The `uninstall` still removes the
  adapter's marked regions, its hooks, and each copied file that has the text of
  your sources. If you edited a part, the `uninstall` removes them from that
  part only with `--force`.
- The adapter's block in a file that you later make the source of the
  instructions, such as `AGENTS.md`, for as long as the file is the source,
  with a warning at each run. An `uninstall` leaves the block there too, so
  delete it by hand.
- A skill, an agent, or an MCP server behind a symbolic link that you made
  [after the last install](/agent-harness-adapter/write-once/scopes/#a-folder-or-file-replaced-by-a-link),
  with a warning.
- An entry or a file that you removed from your sources, but that is outside the
  project, such as behind a link to your own settings. The record and the links
  of a project can come from someone else, so the adapter leaves the content,
  and a warning says what to delete. With `--scope user`, both are your own, so
  the adapter also removes the content that it wrote behind your links.
- With `--scope project`, a file with `.local.` in its name, such as
  `.claude/settings.local.json`, or an entry in such a file, that the record
  lists but your sources don't contain. Such a file is for your own settings,
  and git normally ignores it, so the content might be yours. A warning says
  what to delete. If you remove a skill from your sources, the adapter still
  removes the files that it wrote for the skill, whatever their names.
- The older version of a hook whose command you changed, if the hook is in a
  file that one of the two items above describes. Only the record says that
  the adapter wrote the older hook, so the hook might be yours. A warning says
  how the older hook's command starts. In a file with `.local.` in its name,
  `install` adds the new hook beside the older one, and both run until you
  delete the older one. For a file outside the project's repository, `install`
  [stops with an error](/agent-harness-adapter/reference/config/#what-a-projects-config-can-change),
  because a project's config can't change such a file.
- An MCP server, a skill, an agent, or an entry of your `parts` that is still in
  your sources, but with other content, even if only your sources changed. This
  applies if the file is outside the project's repository or for your own
  settings, as the three items above describe. The part is then `edited`, and
  only `install --force <part>` changes the content. If the setup is from a
  project's config, even that `install` can't change a file outside the
  repository, and stops with an error.
- In such a file, your rule that denies a command for OpenCode or Kilo Code, if
  your sources allow the command. The rule stays even with `--force`.
- In such a file, each MCP server, permission, and other entry except a hook, at
  an `uninstall`, even with `--force`. A warning gives the file, unless another
  installed agent uses it.

The record contains only fingerprints of your settings, never the settings
themselves, such as the environment of an MCP server.

The adapter compares each part with what it would write by the part's
meaning, not its layout, so you can run your formatter on every file
written by the adapter. It compares a Markdown part by its parsed tree, so
emphasis, list and heading markers, blank lines, table padding, and wrapped
lines don't count, while the text inside code, raw HTML, and front matter
values do. It compares settings, the code of `json`, `yaml`, and `toml`
fences, and the generated plugins by their values, and ignores the order of
keys and of imports. It compares a fence of another language, such as `sh`,
by its text. When `install` updates a part, it writes the part in the
adapter's own layout, and in a settings file it writes only its own entries,
so your formatter has to format the part again once.

The file `.agents/config.toml` lists the parts that you turn off. The commands
`disable` and `enable` change the list, and you can also
[edit it by hand](/agent-harness-adapter/write-once/scopes/#turn-a-part-off-and-on).

## Hooks

Agents differ in how they run hooks, so each agent gets one small entry per
event in its own hooks file, which runs the _dispatcher_:

```text
agent-harness-adapter hook --hooks .agents/hooks.json codex pre-tool
```

When the agent fires the event, the dispatcher translates the agent's input
into Claude Code's, runs your matching hooks from `.agents/hooks.json`, and
translates their answer back. Your hooks only ever see Claude Code's format.
See [Hooks](/agent-harness-adapter/write-once/hooks/).

## Tools

A tool (a linter, a test runner, …) can ship its own integration the same
way, from a manifest file or the Rust, Node, or Python library. Its content
gets its own markers and record (`<!-- mytool:harness -->`,
`.mytool/harness.toml`), so that one file can contain the content of several
tools and of your own setup.
See [For tool authors](/agent-harness-adapter/use/command/).
