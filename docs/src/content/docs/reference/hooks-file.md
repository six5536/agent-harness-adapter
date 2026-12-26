---
title: .agents/hooks.json
description: The hooks file, Claude Code's hooks format.
---

`.agents/hooks.json` (`~/.agents/hooks.json` at user scope) uses Claude
Code's hooks format: the `hooks` object of Claude Code's `settings.json`.
`agent-harness-adapter schema hooks` prints its
[JSON Schema](/agent-harness-adapter/schema/hooks-file.json).

```json
{
  "hooks": {
    "<Event>": [
      {
        "matcher": "<regular expression on Claude Code's tool name>",
        "hooks": [{ "type": "command", "command": "<shell command>", "timeout": 60 }]
      }
    ]
  }
}
```

The fields have these meanings:

| Field | Meaning |
| --- | --- |
| `<Event>` | `SessionStart`, `SessionEnd`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Stop`, `PreCompact`, `SubagentStart`, or `SubagentStop`. Of the agents, only Claude Code and Codex run the last two. |
| `matcher` | Optional. A regular expression that matches the whole tool name (`Bash`, `Edit\|Write`, `mcp__.*`), or, on `SubagentStart` and `SubagentStop`, the whole type of the sub-agent (`Explore`, `Plan`). A `matcher` for a type, such as `Explore`, never matches an empty type. As in Claude Code, it matches the whole `source` on `SessionStart` (`startup`, `resume`, `clear`, `compact`, `fork`), the whole `reason` on `SessionEnd` (`clear`, `resume`, `logout`, `prompt_input_exit`, `bypass_permissions_disabled`, `other`), and the whole `trigger` on `PreCompact` (`manual`, `auto`). On those events, a group runs whatever its `matcher` when the agent sends no such field, or a value not listed here. An empty `matcher` or `*` matches everything. The dispatcher ignores the `matcher` on any other event. |
| `type` | `command` |
| `command` | Runs through `sh -c` (`cmd /C` on Windows) in the agent's working directory. `CLAUDE_PROJECT_DIR` is the project's root, the directory from which the file's relative path starts, such as the one that contains `.agents`, or the hook's working directory for `~/.agents/hooks.json` or a hooks file given by an absolute path. |
| `timeout` | Seconds, 60 by default. Past it, the entry allows. |
| `async` | Optional. `true` runs the entry [in the background](/agent-harness-adapter/write-once/hooks/#run-a-hook-in-the-background), in the agents that have background hooks. The others leave it out. |
| `asyncRewake` | Optional. `true` runs the entry in the background, and wakes the agent if the entry exits with the code 2. Only Claude Code runs such an entry. An entry with both settings wakes the agent. |
| `tool` | Optional. The tool that the entry belongs to, for a tool that writes into this file. The dispatcher skips the entries with a `tool`. |

The adapter keeps the entries on other events and of other `type`s in the
file, but runs none of them in any agent, Claude Code included, because no
agent reads this file itself. `install` warns that they don't run.

Any other field of an entry, such as Claude Code's `if` or `args`, has no
effect, and neither does an `async` or `asyncRewake` that isn't `true` or
`false`. `install` warns about each.

## When to install again

The dispatcher reads the file each time a hook runs, so an edit to an entry's
command or `matcher` applies from the next hook. Run `install` again after any
of these edits:

- You use an event for the first time, or add an entry.
- You raise a `timeout`. One hook runs all of an event's ordinary entries, those
  that don't run in the background, and the install gives it the sum of their
  timeouts. The hook of a background entry gets the timeout of that entry.
- You add, remove, or reorder background entries, or change whether an entry is
  ordinary, `async`, or `asyncRewake`. The hook of a background entry finds the
  entry by its place among the event's entries of the same kind.

`status` exits with 1 when an install would change something.

See [Hooks](/agent-harness-adapter/write-once/hooks/) for how each agent runs it.
