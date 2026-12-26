---
title: The hook contract
description: Every hook uses Claude Code's hook protocol, in every agent.
---

A hook from `.agents/hooks.json`, and a tool's bridged hook (`run`), use
Claude Code's hook protocol in every agent. The adapter translates between
that protocol and each agent's own.

## Where it runs

Both kinds of hook get the hook's input on stdin, and run in the agent's
working directory:

- A tool's bridged hook (`run`) is part of the hook's command line, which the
  agent runs, usually through its own shell. The adapter then starts your
  command without another shell, with the environment given by the agent.
- An entry of `.agents/hooks.json` runs through the shell (`sh -c`, or
  `cmd /C` on Windows), and stops after its `timeout` (60 seconds by
  default). Its `CLAUDE_PROJECT_DIR` is the project's root, the directory
  from which the file's relative path starts, such as the one that contains
  `.agents`. For `~/.agents/hooks.json`, or a hooks file given by an absolute
  path, `CLAUDE_PROJECT_DIR` is the hook's working directory.

## Input

Your command gets Claude Code's input on stdin, with the agent's tool call
named as Claude Code names it, plus `harness` and `tool_kind`:

```json
{"hook_event_name": "PreToolUse", "session_id": "…", "cwd": "…",
 "tool_name": "Bash", "tool_input": {"command": "rm -rf /"},
 "harness": "codex", "tool_kind": "shell"}
```

The input contains these fields:

| Field | Value |
| --- | --- |
| `hook_event_name` | `SessionStart`, `SessionEnd`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Stop`, `PreCompact`, `SubagentStart`, or `SubagentStop` |
| `harness` | the agent that ran the hook: `claude`, `codex`, … |
| `session_id`, `transcript_path`, `cwd` | when the agent gives them |
| `prompt` | at prompt submit |
| `tool_name`, `tool_input` | Claude Code's: `Bash` with `command` as text, `Read`, `Edit`, or `Write` with `file_path`, or `mcp__<server>__<tool>`. A tool that Claude Code does not have keeps its own name. |
| `tool_kind` | `shell`, `read`, `write`, `mcp`, or `other` |
| `tool_response` | after a tool |
| `source` | at session start |
| `stop_hook_active` | at stop and at a sub-agent's stop: the agent, or the sub-agent, is already continuing because a hook asked it to |
| `last_assistant_message` | the agent's last message, when the agent gives it, such as at stop |
| `agent_id`, `agent_type` | at a sub-agent's start and stop: the sub-agent's id, and its type, such as `Explore` |

Schema: [hook-input.json](/agent-harness-adapter/schema/hook-input.json).

## Answer

Each answer has this effect at each event:

| Answer | Session start | Prompt | Before a tool | After a tool | Stop | Sub-agent start | Sub-agent stop |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `exit 2`, the reason on stderr | – | block it | block it | reason to the agent | keep going | – | keep going |
| `{"decision": "block", "reason": "…"}` | – | block it | block it | reason to the agent | keep going | – | keep going |
| `{"hookSpecificOutput": {"permissionDecision": "deny", "permissionDecisionReason": "…"}}` | – | – | block it | – | – | – | – |
| `{"hookSpecificOutput": {"additionalContext": "…"}}` | add context | add context | – | add context | – | add context | – |
| plain text on stdout | add context | add context | – | – | – | – | – |

Anything else, including exit 0 with no output, allows (at stop: lets the
agent stop). "Keep going" sends the reason to the agent, or the sub-agent, as
its next input.

`exit 2` is the hook protocol's block, and `agent-harness-adapter hook` passes
it on: in Claude Code as exit 2, and in any other agent in that agent's form.

`agent-harness-adapter hook` exits with 1 when its command line doesn't parse
or when it doesn't know the harness or the event, so that its own errors don't
block the agent. The other commands exit with 2 when they refuse a command
line.

Schema: [hook-answer.json](/agent-harness-adapter/schema/hook-answer.json).

In Claude Code, your hook's output passes through unchanged. In any other
agent, the adapter translates the output, and leaves out what that agent
cannot do (`permissionDecision: "ask"`, `updatedInput`, `continue: false`, …)
with a note on stderr. [The table on Hooks](/agent-harness-adapter/write-once/hooks/#what-each-agent-can-do)
shows what each agent can do.

The output of a [background hook](/agent-harness-adapter/write-once/hooks/#run-a-hook-in-the-background)
passes through unchanged in every agent that runs it.

## Failure allows

A command that cannot start, exits with a code other than 0 or 2, or runs
past its timeout allows, with a note on stderr. A hook that fails never
blocks the agent.

## Versioning

The contract follows Claude Code's hook protocol and changes only in a
release that says so.
