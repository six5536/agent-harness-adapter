---
title: The config and the manifest
description: .agents/agent-harness-adapter.toml and a tool's manifest, key by key.
---

The config and a tool's manifest share one format: TOML, or JSON when the
file name ends in `.json`. `agent-harness-adapter schema manifest` prints its
[JSON Schema](/agent-harness-adapter/schema/manifest.v1.json).

## The config

The first `install` writes `.agents/agent-harness-adapter.toml` (at user
scope `~/.agents/agent-harness-adapter.toml`):

```toml title=".agents/agent-harness-adapter.toml"
version = 1
name = "agents"
harnesses = [
  "claude",
  "codex",
]

instructions = { from = "AGENTS.md" }
skills       = { from = ".agents/skills" }
hooks        = { from = ".agents/hooks.json" }
mcp_servers  = { from = ".mcp.json" }
agents       = { from = ".agents/agents" }
```

The commands look for the config from the working directory upwards to the
repository's root, or, outside git, to the first `.agents`, and never at or
above the home directory. The config's paths are relative to the directory
that contains its `.agents`. The commands refuse a config that
[another user](#files-of-another-user) might have put there.

To keep a file elsewhere, change its source. A
[migration from Claude Code](/agent-harness-adapter/claude-code/) moves each item
into the source given for it in the config.

To declare more, add any key from the table below, for example `commands` or
`allow_commands`.

The `agents` key means subagents, and `name = "agents"` is only the name of
your setup's markers and record.

## The list of agents

In the config, `harnesses` is the list of the agents used by the project.
Commit it, so that every clone uses the same agents:

- `install` installs your setup into every agent on the list, and removes it
  from every agent that the list leaves out.
- `install --harness <id>` first adds an agent to the end of the list, and then
  installs as `install` does.
- `uninstall --harness <id>` removes an agent from the list, and your setup from
  the agent. `uninstall` without `--harness` removes your setup from every agent,
  and keeps the list.
- Each tool that [names no agent itself](/agent-harness-adapter/write-once/instructions/#hand-them-over-and-name-no-harness)
  writes its instructions into the agents on the list, the next time it runs.
- You can also edit the list by hand, and then run `install`. Until then,
  `status` exits with code 1, and prints the agents that are `not listed` or
  `not installed`.

The order of the list matters for a file read by several agents: `install`
writes the file for the first of them on the list.

When a command or a tool changes the list, your comments and the rest of the
config stay as they are.

If the config has no list, or has `harnesses = "all"`, the next `install`,
`uninstall`, or run of a tool that names no agent itself writes the list, and
prints it. The list then contains the agents of your last install, or, before the
first install, the agents whose files are in the repository, such as Claude Code
for a `CLAUDE.md`. Check the list before you commit it.

No command or tool adds a list to the config in your home directory, because
each of your machines can have different agents. Without a list there,
`install --scope user --harness <id>` installs only into the agents that you
name, and later runs use those agents. To use a list there too, add `harnesses`
to the config yourself.

The local scope and `--manifest` neither use nor change the list.

## What a project's config can change

A project's config, and the links in its repository, can come from someone
else. An `install` or an `uninstall` from the config therefore changes only what a
commit to the repository could change. If the run would change any other file, it
stops with an error before it writes anything. The run can't change these files:

- A file outside the repository, given by an absolute path, a `..`, or a symbolic
  link, such as a `.claude/settings.json` that links to your own settings
- One of git's own files in `.git`, such as a git hook

The repository is the nearest directory with a `.git`, from the config's root
upwards, but below your home directory. Without one, it is the config's root. The
adapter follows a link that stays in the repository, so a package can link its
`.claude` to a folder shared by the whole repository.

If [another user](#files-of-another-user) might have put that `.git` there, it
doesn't count, and the limit is the config's root. The adapter then looks for no
other `.git` further up. If a run would change a file that is in the repository of
that `.git` but outside the config's root, the error says why the repository
doesn't count. In this check, the folder in which the search starts is the
config's root, wherever you run the command.

For example, if you own only a package of a colleague's repository, the limit for
a config in the package is the package. The limit is also the config's root if the
project belongs to someone else, who put the `.git` into a folder of yours or of
`root` above the project.

If your setup is already installed through a link out of the repository,
`install` and `status` give a warning, and the adapter refuses the next change to
the file there. [Troubleshooting](/agent-harness-adapter/troubleshooting/#what-install-prints)
says what to do.

The adapter also copies no text from such a file into the project, because the
text could be private, such as a key, and a commit could then publish it. An
`install` that would write such a copy stops with an error before it writes
anything. So does an `uninstall` that would write such a copy for an agent that
stays. `diff` stops with an error instead of showing the text. The limit applies
to a source, a file of a skill, a file whose path the config gives, and, if the
config itself is a link out of the repository, the items that the config gives
inline.

You can still share files outside the repository between projects, because an
agent can read them in place, and the adapter reads a hooks file in place each
time a hook runs:

- If `AGENTS.md` is a link to a shared file, every agent can use it.
- If `.agents/hooks.json` is a link to a shared file, the hooks in the file run in
  every agent that supports them.
- If a skill in `.agents/skills` is a link to a shared one, every agent except
  Claude Code can use it. For Claude Code, which needs a copy, make
  `.claude/skills` a link to `../.agents/skills`. If `.claude/skills` is already a
  folder, first move any skill that is only there into `.agents/skills`, and then
  delete the folder.
- To use a skill in all your projects without a link in each, install it from
  your home directory with `--scope user`.

For any other shared file that an agent needs as a copy, such as a subagent, put
the file into the repository.

The limit also applies at the local scope, and when you give the project's
config with `--manifest`. It doesn't apply to your own config in your home
directory, or to a tool's manifest, so give `--manifest` only a file that you
trust.

## Files of another user

On a machine with several users, someone else can put a config or a hooks file
into a shared folder above yours, such as `/tmp`. When the commands and the hooks
find a file by searching upwards, they therefore use it only if it belongs to one
of these users:

- On Linux, the user who runs the command or the agent
- The owner of the folder in which the search starts, which is the folder where
  you run the command or where the agent works
- The owner of your home directory
- `root`

The same rule applies to `.agents`, to the folder that contains `.agents`, and,
for a symbolic link, to its target, to the folder that contains the target, and
to each further link on the way. It also applies to a `.git`: the search passes
over a `.git` that breaks the rule, and doesn't end there.

The rule is stricter where a config or a `.git` decides which files a command
changes. The owner of the folder in which the search starts then counts only if
they also own the folder that contains the `.agents` or the `.git`. If someone's
project is in a folder of yours, or in `/tmp`, they therefore can't put a config
or a `.git` there that makes a command change your files above the project.

If the file found by the search breaks the rule, a command stops with an error. A
hook command runs no hooks, allows the agent's action, and prints the reason,
which some agents don't show.

The rule can also stop the hooks in a project whose files belong to several
people, or in a colleague's project when the agent works in a subfolder that you
own. OpenCode and Kilo Code still run the project's hooks, because they have
already loaded the project's plugin. For the other agents and for the commands,
do one of the following:

- Work in your own clone of the repository.
- Start the agent at the top of the project, if `.agents` and the files in it
  have the same owner as the top folder. To give them that owner, run
  `sudo chown -R <owner> .agents` there. In Claude Code, the hooks then also run
  after the agent moves to another folder of the project. In an agent that reports
  its current folder to the hooks, but not the folder in which it started, the
  hooks stop while the agent works in a folder with another owner.
- For `install`, `status`, `diff`, and `uninstall`, pass the project's folder
  with `--root`. The commands then use its config, whoever owns it. The option
  doesn't change which hooks run.
- In a hook command that you write yourself, give the whole path of the hooks
  file, such as `--hooks /srv/project/.agents/hooks.json`. The command uses that
  file, whoever owns it.

If the refused file is above your own project, and the project isn't in a git
repository, create an empty `.agents` folder in the project. The search then
ends there.

On macOS, the commands and the hooks can't see which user runs them. If your home
directory doesn't belong to you, they can therefore refuse your own files. The
same can happen on Linux if `/proc` isn't available, or if you run them as
`nobody`. Linux also shows `nobody` as the owner of each file whose real owner it
doesn't know, so the commands and the hooks can't tell those files from yours.

On Windows, the commands and the hooks can't see a file's owner. They refuse only
a file in the root folder of a drive or a network share, such as one in
`C:\.agents`, unless you work in that root folder itself.

## Keys

The config and a manifest take these keys:

| Key | Value |
| --- | --- |
| `version` | `1` |
| `name` | The tool's name. The region markers are `<!-- <name>:harness -->`. |
| `harnesses` | `"all"` (default), or ids in order of preference. The earliest writes a file shared by several harnesses. In the config, the ids are [the list of agents](#the-list-of-agents) used by the project. In a tool's manifest, they are the harnesses supported by the tool. |
| `adapter` | The command run by bridged and dispatched hooks (default `agent-harness-adapter`), for example an absolute path. |
| `record`, `declined` | Paths under the scope's root (defaults `.<name>/harness.toml`, `.<name>/harness.local.toml` at local scope, and `.<name>/config.toml`). In a project's config, `record` [can't be outside the repository](#what-a-projects-config-can-change), and `disable` and `enable` refuse to change a `declined` file outside it. |
| `instructions` | Text placed between the tool's markers in each harness's instructions file, or `{ from = "<file>" }`, a source. |
| `skills` | Each `dir` (a skill directory: its `SKILL.md` as it is, and every other file in it but the hidden ones), or `name`, `description`, `body`, and `files` (path → text). Or `{ from = "<dir>" }`, every skill directory in it. With `dir`, `from`, or `{ file = "…" }` in `files`, the copy of a file that you can execute is [executable too](/agent-harness-adapter/write-once/skills/#what-each-agent-gets). |
| `hooks` | Each `event`, then `run` (bridged) or `command` (a template), `tools` or `tool_name`, `timeout` (seconds), `async` or `async_rewake`, `commands` (harness → template), and `owned`. Or `{ from = "<hooks file>" }`. |
| `hook_match` | Which hook entries are the tool's: `{ prefix }`, `{ contains }`, or `{ any = [..] }`. |
| `block_order` | `"installed"` (default) or `"last"`, which puts the tool's blocks after every other tool's in a shared file, with the opening marker `<!-- <name>:harness last -->`. |
| `mcp_servers` | Each `name`, then `command`, `args`, and `env`, or `url` and `headers`. Or `{ from = "<MCP JSON file>" }`. |
| `allow_commands`, `allow_mcp_tools` | What the agent may run without asking: command prefixes for `allow_commands`, and `{ server, tool }` for `allow_mcp_tools`. |
| `deny_commands` | Command prefixes that the agent must not run, written only for the harnesses that take a deny rule. |
| `agents`, `commands` | Each `name`, `description`, and `prompt`. For agents, also `{ from = "<dir>" }`, with each `<name>.md` kept as written. No agent gets a file whose first line isn't `---`, such as a `README.md`. |
| `parts` | Raw `file`, `region`, or `merge` parts for one harness. |
| `scopes.<scope>` | Items, `record`, and `declined`, which replace those of the top level at that scope. |

Any text is a string, or `{ file = "<path>" }`, from which the adapter
copies the file's contents. The path is relative to the manifest. An `install`
refuses to copy a text into the file that the text comes from. If your
instructions are in a file that an agent loads, such as `AGENTS.md` or
`CLAUDE.md`, write `from` instead of `file`, as in `{ from = "AGENTS.md" }`.

Give each skill, MCP server, subagent, and command a name that no other item of
its kind has. If you declare several items of one kind with the same name, an
`install` uses only the last of them, and warns if they differ.

The adapter reads an item given as `{ from = "<path>" }` from that source.
It writes nothing for an agent that loads the source where it is
(`shared … (…, in place)`).

The adapter points Claude Code, OpenCode, and Kilo Code at an instructions
source under the root, at the project and user scopes. Claude Code gets a copy
instead when the source's path contains a space or a `#`. OpenCode and Kilo Code
get a copy when the path contains one of the characters `*?[]{}!()\`. At the
project scope, the adapter also points Gemini CLI and Qwen Code at an instructions
source that is a file at the root and isn't one of their default context files. An
agent that already loads another agent's copy of the instructions uses that copy
instead, and gets your edits at the next `install`.

Every other agent and item gets a copy, except the hooks of a hooks file, which
every agent runs through the adapter's dispatcher. The adapter leaves every
tool's block, such as sokf's, out of a copy of the instructions, because each
tool writes its own block into each agent. An instructions source that contains
only such blocks gives no instructions, so your project stays in sync when a
tool creates `AGENTS.md`.

A missing source installs nothing, and the result lists it as
`missing source`. The `--json` output lists every missing source. The text
output lists one only when it isn't the config's standard source for its item,
because you might not use that item.

## Hooks

A hook's `event` is one of `session-start`, `session-end`, `prompt-submit`,
`pre-tool`, `post-tool`, `stop`, `pre-compact`, `subagent-start`, or
`subagent-stop`. Only Claude Code and Codex run the last two. Its `tools` is
one of `shell`, `read`, `write`, or `mcp`, and limits only a `pre-tool` or
`post-tool` hook. Instead of `tools`, `tool_name` limits such a hook to one
tool, by Claude Code's name for it, such as `SubagentHandback`. Only Claude
Code installs that hook, and only if the name has only letters. Every other
agent leaves the hook out, and the install says so in a note.

`async = true` runs the hook in the background, and `async_rewake = true` also
wakes the agent when the hook exits with the code 2.
[Run a hook in the background](/agent-harness-adapter/write-once/hooks/#run-a-hook-in-the-background)
lists the agents that have each setting. Every other agent leaves the hook out,
and the install says so in a note.

A hook gives its command in one of two ways:

- `run = "<command>"`: bridged. The harness runs
  `agent-harness-adapter hook --tool <name> <harness> <event> -- <command>`,
  and your command uses [the hook contract](/agent-harness-adapter/reference/hook-contract/).
  For a background hook, the adapter adds `--background` after `<event>`.
- `command = "<template>"`: run as it is, in the harness's own protocol.
  The adapter fills in `{harness}` and `{event}`, and `{{` and `}}` are
  literal braces.

## Raw parts

A raw part changes one agent's files in a way that no other key can declare.
This part sets an environment variable in Claude Code's settings:

```toml
[[parts]]
harness = "claude"
kind = "merge"
name = "env"
file = ".claude/settings.json"
ops = [
  { op = "object_member", path = ["env"], key = "BASH_DEFAULT_TIMEOUT_MS", value = "300000" },
]
```

After `install`, `.claude/settings.json` contains the variable beside your own
settings:

```json title=".claude/settings.json"
{
  "env": {
    "BASH_DEFAULT_TIMEOUT_MS": "300000"
  }
}
```

`status` checks the part like any other, and `uninstall` removes it.

## Versioning

The manifest's `version` changes only in a release that says so. Before 1.0,
a minor release can contain breaking changes.
