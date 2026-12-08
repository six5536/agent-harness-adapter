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
| `tool` | Optional. The tool that the entry belongs to, for a tool that writes into this file. The dispatcher skips the entries with a `tool`. |

The adapter keeps the entries on other events and of other `type`s in the
file, but runs none of them in any agent, Claude Code included, because no
agent reads this file itself. `install` warns that they don't run.

The dispatcher reads the file each time a hook runs, so an edit to an entry's
command applies from the next hook. Run `install` again when you use an event
for the first time, add an entry, or raise a `timeout`, because the install
sets the timeout of each agent's hook to the sum of the event's timeouts.

See [Hooks](/agent-harness-adapter/write-once/hooks/) for how each agent runs it.
