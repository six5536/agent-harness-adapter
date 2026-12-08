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
the adapter never changes them.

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
| **Pointed at** | the agent can be told to read it (Claude Code through `@AGENTS.md` in `CLAUDE.md`, Gemini CLI through `context.fileName`) | `created CLAUDE.md (instructions)` |
| **Copied** | neither (Claude Code's skills, every agent's subagents) | `created .claude/skills (skills)` |

An agent that reads a source in place, or is pointed at it, sees each edit
to the source straight away. A copy gets your edits at the next `install`,
and `status` tells you when a copy is out of date.

When another agent reads one agent's copy, as Kilo Code reads OpenCode's
`opencode.json`, `install` prints `shared … (…, by opencode)` for the second
agent.

## What install writes, and what it leaves

The adapter changes only its own content:

- In an instructions file such as `CLAUDE.md`, a _region_ between markers,
  `<!-- agents:harness -->` … `<!-- /agents:harness -->`. Your text around
  the region stays.
- In a settings file such as `.claude/settings.json`, its own entries. Your
  settings and hooks stay.
- Whole files and folders created by the adapter, such as copied skills and
  generated plugins.

The adapter keeps a _record_ of what it wrote, `.agents/harness.toml`.
With the record, it can tell a part that is out of date with your sources
(`stale`) from a part changed by hand (`edited`), which it leaves as you
changed it. Commit the record with the rest of the project.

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

You list the parts that you turn off in `.agents/config.toml`. No command
writes this file.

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
