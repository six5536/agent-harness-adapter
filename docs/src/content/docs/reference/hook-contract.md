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
| `tool_name`, `tool_input` | Claude Code's: `Bash` with `command` as text, `Read`, `Edit`, or `Write` with `file_path`, or `mcp__<server>__<tool>`. A tool that Claude Code doesn't have keeps its own name. |
| `tool_kind` | `shell`, `read`, `write`, `mcp`, or `other` |
| `tool_response` | after a tool |
| `source` | at session start |
| `stop_hook_active` | at stop and at a sub-agent's stop: the agent, or the sub-agent, is already continuing because a hook asked it to |
| `last_assistant_message` | the agent's last message, when the agent gives it, such as at stop |
| `agent_id`, `agent_type` | at a sub-agent's start and stop: the sub-agent's id, and its type, such as `Explore` |
| `parse_error` | the cause, when the agent's input, or the part of it with the tool call's arguments, doesn't parse (see [An input that doesn't parse](#an-input-that-doesnt-parse)) |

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
can't do (`permissionDecision: "ask"`, `updatedInput`, `continue: false`, …)
with a note on stderr. [The table on Hooks](/agent-harness-adapter/write-once/hooks/#what-each-agent-can-do)
shows what each agent can do.

The output of a [background hook](/agent-harness-adapter/write-once/hooks/#run-a-hook-in-the-background)
passes through unchanged in every agent that runs it.

## When a hook ends early

When an entry of `.agents/hooks.json` runs past its `timeout`, the adapter ends
the command and every process started by the command. On Linux and macOS, these
processes get `SIGKILL`, without a `SIGTERM` first.

On Linux and macOS, the adapter also ends these processes when the agent ends a
hook before its command finishes. They get `SIGTERM`, and each one that still
runs 2 seconds later gets `SIGKILL`.

On Linux and macOS, the command runs in a separate process group, so each read
from the terminal fails.

None of this applies to a [background hook](/agent-harness-adapter/write-once/hooks/#run-a-hook-in-the-background)
on Linux and macOS. Its command replaces the adapter's process, so the agent's
signals go to the command itself.

## A process that a hook leaves running

A command that finishes by itself can leave a process running, such as a
server, and the adapter doesn't end that process. Send the process's output to a
file, as in `npm run dev > dev-server.log 2>&1 &`. Otherwise, the process can
keep the command's output open, which has these effects:

- After the command finishes, the hook waits up to 10 seconds for the process to
  close the output, as in Claude Code. An entry of `.agents/hooks.json` still
  finishes by its `timeout`.
- The process can fail when it writes to the output after the hook has
  finished.

The adapter uses the command's exit code and everything that the command itself
wrote. If these already give an answer, either the exit code 2 with a reason on
stderr or a JSON object on stdout, the hook finishes within about a second. The
adapter ignores what the process writes to stdout after a JSON answer.

These limits don't apply to a [background hook](/agent-harness-adapter/write-once/hooks/#run-a-hook-in-the-background),
because the agent doesn't wait for it.

## Failure allows

A command that can't start, exits with a code other than 0 or 2, or runs
past its timeout allows, with a note on stderr. A hook that fails never
blocks the agent. The adapter itself blocks a tool call or a prompt only when it
can't parse the agent's input.

## An input that doesn't parse

When the adapter can't parse what the agent sends, such as JSON nested more than
127 levels deep, your hook has no tool call or prompt to check. If a hook can
block the call or the prompt in that agent, the adapter then blocks it without
running your hook, and gives the cause in the reason:

```text
agent-harness-adapter blocked this tool call, because it can't parse the hook's input: recursion limit exceeded at line 1 column 185
```

The adapter blocks such a call even if no hook's `matcher` matches the tool,
because it can't tell which tool the agent called. In Copilot, if only the call's
arguments don't parse, the adapter still knows the tool, and blocks the call only
if a hook applies to that tool.

At an event at which a hook can't block, and in a background hook, your hook
runs, and its input contains `hook_event_name`, `harness`, and the cause as
`parse_error`.

`run_hook` and `runHook` of the bindings can't tell whether they run in the
background. If the input doesn't parse at an event at which a hook can block, they
therefore answer with a block even in a background hook, and don't call `decide`.
To get the input in a background hook, call `parse_hook` or `parseHook` instead.

An empty input isn't an error, so your hook runs, without `parse_error`.

Your hook still gets the tool call or the prompt when its text contains bytes that
aren't UTF-8, or when the input starts with a byte order mark. The adapter
replaces the bytes with the character `U+FFFD`, and removes the mark.

If the path of the working directory isn't valid Unicode, the adapter might not
find an existing `.agents/hooks.json`. If it finds none, it therefore blocks the
call or the prompt, as it does when the input doesn't parse.

## Versioning

The contract follows Claude Code's hook protocol and changes only in a
release that says so.
