---
title: Troubleshooting
description: What to check when an agent doesn't load what you installed, and what install's warnings mean.
---

This page lists what to check when an agent doesn't load what you installed,
and what the lines printed by `install` mean.

## A hook does not run

Work through these checks in order until the hook runs:

1. **Is the agent loading the new files?** Several agents need a step after
   an install. In Codex, approve the new hooks in `/hooks`, and trust the
   project. Trust the folder in Copilot, Pi, and Devin, and in Gemini CLI and
   Qwen Code when folder trust is on. Restart Codex, OpenCode, Kilo Code, and
   Qwen Code. `install` prints these steps as `note:` lines.
2. **Is the command on `PATH`** where the agent runs? Each agent's hook entry
   runs `agent-harness-adapter`. If the agent can't find the command, the hook
   fails in the way that the agent handles any command that can't start, so
   whether the action goes ahead depends on the agent.
   If the agent's `PATH` differs from your shell's, set `adapter` in the
   config to an absolute path.
3. **Does the agent have the event?** `install` notes
   `<agent> runs no <event> hooks: they are left out of its files`. See the table on
   [Hooks](/agent-harness-adapter/write-once/hooks/#what-each-agent-can-do).
4. **Is it a new event?** Run `install` again after you add a hook on an event
   that `.agents/hooks.json` didn't use before.
5. **Does the matcher match?** It must match Claude Code's whole tool name:
   `Bash`, not `bash` or `shell`. On `SubagentStart` and `SubagentStop`, it
   must match the sub-agent's whole type, such as `Explore`.
6. **Run it by hand.** Pipe Claude Code's input into the dispatcher and read
   what it says on stderr:

   ```sh
   echo '{"tool_name":"Bash","tool_input":{"command":"rm -rf build"}}' \
     | agent-harness-adapter hook --hooks .agents/hooks.json claude pre-tool
   ```

## A hook blocks nothing

A hook that fails, times out, or prints something that the agent cannot
express allows, with a note on stderr. Check that the script is executable,
that it exits 2 (or prints a block answer), and that it finishes within its
`timeout`.

## What install prints

Each line printed by `install` or `uninstall` has this meaning:

| Line | Meaning | What to do |
| --- | --- | --- |
| `edited … ` | Someone changed the part by hand after the last install, and the adapter left it as it is. | Keep your change, see it with `diff`, or overwrite it with `install --force <part>`. |
| `warning: … may not be an edit, as its record is from an older version` | Version 0.4 or earlier wrote the record, or the record's value was damaged, so the adapter can't tell your edit from its older version. | Check the part with `diff`, then run `install --force <part>` once. |
| `warning: … may not be an edit, as its record was made under other rules` | The record and the part are read by different rules: another version compares the part's format differently, the part didn't parse when it was recorded, or it no longer parses. | Check the part with `diff`, fix it if it doesn't parse, then run `install --force <part>` once. |
| `warning: … may not be an edit, as its record is from a later version` | A newer version of a tool wrote the record. | Update the tool, or check the part with `diff` and run `install --force <part>`. |
| `warning: … may not be an edit, as its record doesn't fit the part` | The record was edited by hand or merged badly. | Check the part with `diff`, then run `install --force <part>` once. |
| `stale …` | The part is out of date with your sources. | Run `install`. |
| `missing source: config/mcp.json (mcp)` | A source named in the config doesn't exist. An unused standard source, such as `.mcp.json`, isn't listed. | Create the source, or fix the path. Until then, its item installs nothing. |
| `warning: … may load the skills twice` | The agent also reads Claude Code's copies in `.claude/skills`. | Nothing: the copies are identical. |
| `unsupported: permissions` | The agent has no file for that item. | Nothing. |
| `kept … used by <agent>` (uninstall) | Another installed agent still reads the part. | To remove the part, uninstall that agent too. |

## The config is not found

Commands look for `.agents/agent-harness-adapter.toml` from the working
directory up to the repository's root, never at or above your home
directory. Run them inside the repository, or pass `--root`. For your own
setup in your home directory, pass `--scope user`.

## Update the command

Update it as you installed it (`npm install -g @six5536/agent-harness-adapter`
or `cargo install agent-harness-adapter`), then run `install` once. `install`
rewrites each part that the new version writes differently, and `status`
tells you if anything is left. Before 1.0, read the notes of each
[release](https://github.com/six5536/agent-harness-adapter/releases) for
breaking changes.
