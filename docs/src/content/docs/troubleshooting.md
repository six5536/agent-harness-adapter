---
title: Troubleshooting
description: What to check when an agent doesn't load what you installed, and what install's warnings mean.
---

This page lists what to check when an agent doesn't load what you installed,
and what the lines printed by `install` mean.

## Nothing loads after you move an agent's folder

At user scope, the adapter writes to the folder that a variable such as
`CLAUDE_CONFIG_DIR` gives, if the variable is set where you run `install`. See
[Moved settings folders](/agent-harness-adapter/write-once/scopes/#moved-settings-folders)
for the variables. To install into the moved folder, set the variable in the
shell, and run `install --scope user --harness claude`, with your agent's id
instead of `claude`.

Version 0.7 and earlier always wrote to the default folder. To remove the parts
that such an install left there, run `uninstall` without the variable:

```sh
env -u CLAUDE_CONFIG_DIR agent-harness-adapter uninstall --scope user --harness claude
```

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

Each line printed by `install`, `status`, or `uninstall` has this meaning:

| Line | Meaning | What to do |
| --- | --- | --- |
| `edited … ` | Someone changed the part by hand after the last install, and the adapter left it as it is. | Keep your change, see it with `diff`, or overwrite it with `install --force <part>`. For an agent that isn't on your list, add `--harness <agent>` to both commands, as the note after the `status` says. The `install` then adds the agent to the list. |
| `note: parts marked edited were changed by hand and left alone; … an install with --force leaves them too, as a warning says` | An agent's file for MCP servers and the source of your servers are one file, so no `install` changes the servers there. | If the agent doesn't load the servers, do what the warning says. |
| `note: parts marked edited of … were changed by hand and left alone; an uninstall with --force leaves them too, …` (uninstall, install) | A forced `uninstall` would remove nothing from the agent, for example because another agent uses the skill that you edited, because the part is in one of your own sources, such as `.mcp.json`, or because no record shows that the adapter wrote the content. | Leave a part that is in your own source or that another agent uses. Delete any other part by hand if you don't need it. |
| `warning: … may not be an edit, as its record is from an older version` | Version 0.4 or earlier wrote the record, or the record's value was damaged, so the adapter can't tell your edit from its older version. | Check the part with `diff`, then run `install --force <part>` once. |
| `warning: … may not be an edit, as its record was made under other rules` | The record and the part are read by different rules: another version compares the part's format differently, the part didn't parse when it was recorded, or it no longer parses. | Check the part with `diff`, fix it if it doesn't parse, then run `install --force <part>` once. |
| `warning: … may not be an edit, as its record is from a later version` | A newer version of a tool wrote the record. | Update the tool, or check the part with `diff` and run `install --force <part>`. |
| `warning: … may not be an edit, as its record doesn't fit the part` | The record was edited by hand or merged badly. | Check the part with `diff`, then run `install --force <part>` once. |
| `stale …` | The part is out of date with your sources, or the agent's files still contain something that you removed from your sources. | Run `install`. |
| `warning: …: these files in … lack the permission to execute that their sources have, …` (status) | A script in your sources is executable, but its copy isn't, for example because version 0.7.1 or earlier wrote the copy. The part is `stale`. | Run `install`. |
| `removed …` (install) | The part is no longer in your sources or your config, or `install` removed its earlier copy, because the part moved or another file now covers it. | Nothing. |
| `warning: … is left: the tool no longer writes it, but it has changed since` | You removed the content from your sources, or uninstalled the agent whose copy other agents shared, but someone changed the content in the file. | Delete the content from the file, or, if the line gives an `install` command, run that command. If the line says that the file is a link, delete the link, and also the file to which it leads if you don't need it. |
| `warning: … is left: the tool no longer writes it, and it leads to …, where the content might be your own; …` | You removed the content from your sources or your config, but its file is now [behind a link](/agent-harness-adapter/write-once/scopes/#a-folder-or-file-replaced-by-a-link) that is newer than the last install, or version 0.7.1 or earlier installed the content through the link. The content might therefore be your own. | Look at the content, and if you don't need it, delete it by hand. The warning stops after one `install`. |
| `warning: … leads to …, where the content differs from what the tool writes, …` | The file is [behind a link](/agent-harness-adapter/write-once/scopes/#a-folder-or-file-replaced-by-a-link), and its content differs from your sources. The link is newer than the last install, or it leads out of the project's repository or to a file with `.local.` in its name. The record doesn't count for such a file, because the record can come from someone else. The content might therefore be your own. The part is `edited`. An `uninstall` leaves the content, even with `--force`. | Keep the content, or overwrite it with `install --force <part>`. An `install` from a project's config can't overwrite a file outside the repository, so there, delete the content by hand if you don't need it, and replace the link with a real file or folder. |
| `warning: … leads to …, the source of your MCP servers, so nothing is written there, …`<br />`warning: … and …, the source of your MCP servers, are one file, so nothing is written there, …` | The agent's file for MCP servers and the source of your servers, such as `.mcp.json`, are [one file](/agent-harness-adapter/write-once/scopes/#a-folder-or-file-replaced-by-a-link) through a link. The adapter would write your servers in another form for this agent, but it never changes the servers in your source, not even with `--force`. The part is `edited`. | Do what the line says, so that the agent gets a separate file. If the agent works with the servers as they are, you can keep the link, but each `install` and `status` gives the warning, and `status` fails. |
| `warning: … is left, even with --force: the tool no longer writes it, but the record doesn't show that the tool created it, …` | You removed or renamed a skill, an agent, or another file in your sources or your config, and the copy in the agent's folder [might be your own](/agent-harness-adapter/how-it-works/#what-install-writes-and-what-it-leaves). For example, it was there with the same text before the first `install`, it is in a linked folder and version 0.7.1 or earlier created it, or that version wrote the record. | Look at the file or the folder, and if you don't need it, delete it by hand. The warning stops after one `install`. |
| `warning: … is left: it has a text that isn't in your sources, and the record doesn't show that the tool created it, …` (uninstall) | The text of a skill, an agent, or another file in the agent's folder differs from the text in your sources, and the file [might be your own](/agent-harness-adapter/how-it-works/#what-install-writes-and-what-it-leaves). For example, it was there before the first `install`, or the record was deleted, so nothing shows who wrote the file. The `uninstall` leaves the file, even with `--force`. | Look at the file or the folder, and if you don't need it, delete it by hand. |
| `warning: … is left: it has a text that isn't in your sources, and no later uninstall removes it, …` (uninstall) | The text of this copy of a skill, an agent, or another file differs from the text in your sources, and the part is `edited`, so the `uninstall` left the whole part. For example, someone changed this copy, or your sources have a new text for it and someone changed another copy in the same part. The `uninstall` also took the agent out of the [record](/agent-harness-adapter/how-it-works/), and nothing else shows that the adapter wrote this copy, so a later `uninstall --force` leaves it too. | Look at the file or the folder, and if you don't need it, delete it by hand. To let the adapter remove such a copy, use `--force` at the first `uninstall`. |
| `warning: … is removed, but it was a link to …, which is left: …` | The agent's file was itself a [link](/agent-harness-adapter/write-once/scopes/#a-folder-or-file-replaced-by-a-link), and the record doesn't show that `install` created the file to which the link led and that nobody has changed it since. For example, someone changed the file after the last `install`, version 0.7.1 or earlier created it, or it was there before the first `install`, even if a later `install` updated it. The run deleted the link. The file might be your own, so it stays, even with `--force`. | Look at the file, and if you don't need it, delete it by hand. No later run gives the warning. |
| `warning: … is left, even with --force: it leads to …, where the content differs from what the tool writes; …` (uninstall) | The file is [behind a link](/agent-harness-adapter/write-once/scopes/#a-folder-or-file-replaced-by-a-link), and its content differs from your sources. The link is newer than the last install, or it leads out of the project's repository or to a file with `.local.` in its name. The content might therefore be your own. | Look at the content, and if you don't need it, delete it by hand. |
| `warning: … is left, even with --force: it leads to …, where the record can't show that the content is the tool's, …`<br />`warning: … is left, even with --force: it is for your own settings, where the record can't show …` (uninstall) | The file has an entry that your sources also declare, such as an MCP server or a permission. The file is outside the project's repository, or it is for your own settings, such as `.claude/settings.local.json`. The record and the links of a project can come from someone else, so the entry might be your own. | Look at the entry, and if you don't need it, delete it by hand. No later run gives the warning. |
| `warning: … is left, even with --force: the record doesn't list it as the tool's, …` (uninstall) | The file has an entry that your sources also declare, such as an MCP server or a permission, but the [record](/agent-harness-adapter/how-it-works/) has nothing for this part of the setup. That happens after an earlier `uninstall`, after the record was deleted, when you added the item to the sources after the last `install`, when the tool now declares the part in another file, or when the part was `edited` from the first `install`, so the adapter never wrote the part. The entry might be your own. | Look at the entry, and if you don't need it, delete it by hand. |
| `warning: … is left: it was changed by hand, and no later uninstall removes it, …` (uninstall) | You changed a part with MCP servers, permissions, or similar entries, so the `uninstall` left the part. The `uninstall` also took the agent out of the [record](/agent-harness-adapter/how-it-works/), and nothing else shows that the adapter wrote these entries, so a later `uninstall --force` leaves them too. | Look at the entries, and if you don't need them, delete them by hand. To let the adapter remove such a part, use `--force` at the first `uninstall`. |
| `warning: … is left: the file is now the source of the instructions, and has no text outside the blocks of tools; …` | You made a file, such as `AGENTS.md`, the source of your instructions, but its only text is a copy that the adapter wrote between its two marker lines, such as `<!-- agents:harness -->` and `<!-- /agents:harness -->`. The copy might be your only one, so it stays, even with `--force`. The adapter doesn't read the copy as your instructions, so an agent that doesn't load the file itself gets no instructions. | To use the text as your instructions, delete the two marker lines, and run `install`. If you don't need the text, delete the whole block. |
| `warning: … is left: … it is outside the folders from which the tool removes old content, at …` | You removed the content from your sources or your config, but its file is outside the project, or behind a link to such a place. The record and the links of a project can come from someone else, so the content might be your own. With `--scope user`, the line means that the record gives a file outside your home directory. | If you don't need the content, delete it from the file that the line gives. For an entry of a list, such as an allowed command, the line also gives the entry's text. If the line tells you to replace the link, replace it with a real file or folder. The next run doesn't list the file. |
| `warning: … is left: the tool no longer writes it, but … is for your own settings, so the content might be yours; …` | The record of the project says that the adapter wrote the content to a file with `.local.` in its name, such as `.claude/settings.local.json`, or to a link that leads to such a file. Such a file is for your own settings, and the record and the link can come from someone else, so the content might be yours. The line can also mean that you removed one of your `parts` that changed such a file. | Keep the content if it is yours, such as a command that you denied. Otherwise, delete it by hand. The next run doesn't list the file. |
| `warning: … an entry of … is left: its … starts with …, as the record says of an earlier entry of the tool, but …` | The record of the project says that the adapter wrote a hook whose command starts with the text in the line, and your config no longer has that hook. The hook is in a file outside the project, or in a file for your own settings, such as `.claude/settings.local.json`. The record and the links of a project can come from someone else, so the hook might be your own. The adapter therefore leaves the hook, even with `--force`. If the adapter wrote the hook, for example before you changed its command, and the file also has the new hook, both run. | Keep the hook if it is yours. Otherwise, delete it from the file that the line gives. After an `install` that writes your hooks or finds them `current`, the adapter no longer gives the line. |
| `error: … leads to …, outside what a commit to … can change, …` | The project's config, or a link in its repository, would make the run [change a file outside the repository](/agent-harness-adapter/reference/config/#what-a-projects-config-can-change), or one of git's own files. The run stopped before it changed any file, unless the line also says that files have changed. | If someone else made the config or the link, first find out why it leads there. If you made it yourself, do what the line says. If the line ends with `The repository in … doesn't count, because …`, [another user](/agent-harness-adapter/reference/config/#files-of-another-user) might have put the `.git` there, so the run can change only files below the config's root. If the repository is a colleague's, work in your own clone, where the link can stay. |
| `error: … leads to …, … so a project's config can't copy its text into the project: …` | An agent needs a copy of a file that is [outside the repository](/agent-harness-adapter/reference/config/#what-a-projects-config-can-change), or that is one of git's own files. The run stopped before it changed any file, unless the line also says that files have changed. | If someone else made the config or the link, first find out why it leads there. If you made it yourself, do what the line says, or let the agent [read the file in place](/agent-harness-adapter/reference/config/#what-a-projects-config-can-change). The line can end with the reason why a repository doesn't count, as in the error above. |
| `error: …: neither a regular file nor the null device`<br />`error: …: more than … bytes, too large for a text of a setup` | The file is, or is a link to, something that the adapter doesn't read, such as a named pipe, a device, or a file of more than 64 MiB. | Replace the file or the link with a normal file. To switch a source off, delete it, or make it a link to `/dev/null`. |
| `error: …: the name is not UTF-8: rename it`<br />``error: …: the frontmatter has no `name`, and the file's name is not UTF-8: rename the file`` | A file or a folder in a skill, or the file of a subagent without a `name`, has a name that isn't valid UTF-8, for example because it comes from an old archive. The line shows `�` for each part of the name that isn't valid. | Rename the file or the folder, or give the subagent a `name`. Then run the command again. |
| `warning: … leads to …, outside what a commit to … can change, …` | Your setup is installed at a place outside the repository, through a link, a `..`, or an absolute path, for example by an earlier version. | Do what the line says, in the order given, and then run `install`. If you only delete the link, your setup's entries stay active in the other file. The line can end with the reason why a repository doesn't count, as in the error above. |
| `error: …: not used, because … belongs to the user …`<br />`error: …: not used, because … is the root folder of a drive or a network share, …` | The run found a config above your folder that [another user](/agent-harness-adapter/reference/config/#files-of-another-user) might have put there. The run changed nothing. | If you trust the project, pass its folder with `--root`. To set up your own folder instead, pass `--root .`. |
| `error: …harness.toml: … keys cannot be multi-line basic strings, …`<br />`error: …harness.toml: … keys cannot be multi-line literal strings, …` | Version 0.7.1 or earlier wrote a [record](/agent-harness-adapter/how-it-works/) that no program can read, because the name of a file or a part contains a line break, or a single quote together with a double quote or a backslash. | At the line that the error gives, the name is between three opening and three closing quotes. Write it on one line between two double quotes instead, such as `"s/a\nb.md"`, with `\n` for each line break and `\"` for each double quote in the name. Leave out a line break straight after the three opening quotes, because it isn't part of the name. If the three quotes are single quotes, also write `\\` for each backslash. If they are double quotes, leave each backslash as it is. Repeat these steps until the error is gone, because each error gives only the first such name. If you can't correct the record, delete it and run `install`. The adapter then no longer knows what it wrote, so it reports a copy as `edited` if its source has changed since the last install, and leaves its MCP servers, its permissions, and what you removed from your sources in the agents' files until you delete them by hand. |
| `error: the setup takes the text of … from …, and would write the text into the same file: …` | A text in your config, such as `instructions = { file = "AGENTS.md" }`, comes from the file into which `install` would write it, so the file would get a second copy of the text, or another frontmatter. The run stopped before it changed any file, unless the line also says that files have changed. | For your instructions, write `from` instead of `file`, as the line says, and run `install` again, which also removes a copy that an earlier version wrote. For another text, move the text to a file that no agent loads, and give that file in the config. |
| `error: …; files have changed, and another install continues from there` | An `install` stopped at a later step, after it had already changed files. | Do what the line says, and then run `install` again. |
| `warning: … is left: the tool cannot remove it` | The tool installed the part through its own code, which can't remove the part. | Remove it as the tool's documentation says. |
| `warning: … may be left in …, as the tool no longer declares it …`<br />`warning: … may still contain what the tool no longer declares …` | Version 0.7.1 or earlier wrote the record, which doesn't say what the adapter wrote there. The file might still have something that you removed or replaced in your setup, such as a permission, an MCP server, or a hook. If the file also has entries of your own, the second warning can come even when nothing is left, for example because you only changed the order of the entries in your setup, or added one that the file already had. No warning comes if you had already run `install` with version 0.7.1 or earlier after you removed or replaced an entry, and the record of that run fits your present setup, although the earlier entry can still be there. | Open the file in the line, and delete what you no longer want. The warning stops after one `install`, or, if the part is `edited`, after `install --force <part>`. If you ever replaced or removed such an entry while you used version 0.7.1 or earlier, look through your agents' settings files once, even without a warning. |
| `warning: … now come from …; an install into … removes the earlier copy …` | This agent now reads another agent's file, but its own earlier copy is still there. | Run `install` for the agent in the line. |
| `note: … no longer loads the project's instructions in CLAUDE.md: run …`<br />`warning: … no longer loads the project's instructions in CLAUDE.md: run …` | The run created `AGENTS.md`. OpenCode, Kilo Code, and Pi load `CLAUDE.md` only when there is no `AGENTS.md`, so the agent in the line no longer loads your `CLAUDE.md`. | Run `agent-harness-adapter install`, which adds a copy of your instructions to `AGENTS.md`. |
| `note: … no longer loads …'s instructions in …: run …'s install again`<br />`warning: … no longer loads …'s instructions in …: run …'s install again` | After the run, the agent no longer loads the file that contains the instructions of the tool in the line. | Run that tool's install again. |
| `note: … no longer loads your own text in CLAUDE.md, because it now loads AGENTS.md instead: …`<br />`warning: … no longer loads your own text in CLAUDE.md, because it now loads AGENTS.md instead: …` | The run created `AGENTS.md`, so the agent in the line no longer loads `CLAUDE.md`. That file contains your own text, but isn't the source of your setup's instructions. | Move the text to `AGENTS.md`, but not between a tool's two marker lines, and put the line `@AGENTS.md` in its place in `CLAUDE.md`, because Claude Code doesn't load `AGENTS.md` by itself. If you want to move your whole Claude Code setup, run [`install --migrate`](/agent-harness-adapter/claude-code/), which does both steps. |
| `list: claude, cursor (…)` | The run wrote the project's [list of agents](/agent-harness-adapter/reference/config/#the-list-of-agents) into the config. | Check the list, and commit the config. |
| `not listed: gemini` (status) | Your setup is installed in the agent, but the list leaves it out. | Run `install` to remove the setup from the agent, or `install --harness gemini` to keep it. |
| `not installed: cursor` (status) | The agent is on the list, but your setup isn't installed in it. | Run `install`. |
| `note: the record lists no agent; …` (status)<br />`note: nothing was removed, because the record lists no agent; …` (uninstall) | The [record](/agent-harness-adapter/how-it-works/) contains no agent, because you haven't installed the setup, you have uninstalled it, or the record was deleted. Without `--harness`, both commands look only at the agents in the record. | To install the setup, run `install`. If the record was deleted, run the command in the line, which looks at the files of the agents listed after `--harness`. |
| `note: cursor has files here, but … leaves it out` | A tool found files of an agent that isn't on the list, such as a folder that your editor created, and wrote nothing for the agent. | Nothing, or add the agent to the list if you use it. |
| `… lists …, which this version doesn't know: skipped` | Only a later version supports the agent, or the id is misspelt. | Update the command or the tool, or fix the id in the config. |
| `warning: … stays on the list, because its setup is still in …` | You uninstalled from one [moved folder](/agent-harness-adapter/write-once/scopes/#moved-settings-folders), and the agent still has your setup in another one. | Nothing, or run `uninstall` for the other folder too. |
| `warning: … skipped, because its setup is only in another folder` | The agent is on the list, but its setup is in a folder other than the one in use. | Nothing, or run the `install` command in the line to install into the folder in use too. |
| `note: the rule … keeps the allowed command … from taking effect` | Your settings file for OpenCode or Kilo Code has a rule that takes effect over a tool's [allowed command](/agent-harness-adapter/write-once/commands-and-permissions/#allowed-commands-and-mcp-tools). | Nothing, or remove your rule to allow the command. |
| `warning: … the allowed command … of the project undoes the rule … of your own settings in …` | OpenCode and Kilo Code read a project's rules after those of your own settings. | In OpenCode, add your rule to the project's settings file too, and run `install` again. In Kilo Code, the same rule in the project's file keeps the place that it has in your own settings, so [decline the tool's permissions](/agent-harness-adapter/write-once/scopes/#edits-and-uninstall) for the project. |
| `warning: … the rule … of … undoes the denied command …` | In Kilo Code's settings, a rule that comes after `permission.bash`, and isn't part of it, allows or asks about a command that a tool denies. | Move the rule before `bash`. |
| `warning: … doesn't load …, which … lists, because … replaces that list …` | The settings in your home directory list more context files for Gemini CLI or Qwen Code, such as `NOTES.md`. The project's settings also have a list, and the agent uses that list instead of yours. | To load the files in this project too, add their names to `context.fileName` in the project's settings. Everyone who works on the project shares that list. |
| `warning: … leads to the wrong place in your sources, …` | A link in the agent's folder, such as `.claude/skills/review`, leads to a different skill or agent in your sources from the one that its name gives, or into a skill. The adapter writes nothing there, so the agent doesn't get the skill or agent that belongs there. | Delete the link, and run `install` again. |
| `warning: … has the version of …, because both agents use one file, …` | Two agents have [one file](/agent-harness-adapter/write-once/scopes/#two-agents-with-one-file) through a link, or through a variable such as `CLAUDE_CONFIG_DIR`, but each needs a different version of the part, and the file can contain only one. | Nothing, if the first agent in the line works with the other's version. Otherwise, run `uninstall` for both agents. Then do what the warning says: replace the link with a separate file, or give each agent its own folder with the variables. Finally, run `install` again. |
| `missing source: config/mcp.json (mcp)` | A source named in the config doesn't exist. An unused standard source, such as `.mcp.json`, isn't listed. | Create the source, or fix the path. Until then, its item installs nothing. |
| `warning: … might load the skills twice` | The agent also reads Claude Code's copies in `.claude/skills`. | Nothing: the copies are identical. |
| `warning: … might also load the parts of the earlier install in …` | The agent might load the folder in the line as well as the folder that its variable gives, and both have the parts, so a hook might run twice. | Run `uninstall` without the variable that the line gives. |
| `error: … is not an absolute path` | A variable that moves an agent's folder has a relative value. | Set the variable to an absolute path. |
| `unsupported: permissions` | The agent has no file for that item. | Nothing. |
| `created …`, `rewrote …`, or `updated …` under another agent (uninstall) | The agent shared a part that `uninstall` removed, so `uninstall` wrote the part that the agent needs now. | Follow any notes under that agent. |
| `kept … used by <agent>` (uninstall) | Another installed agent still reads the part. | To remove the part, uninstall that agent too. |

## The config is not found

Commands look for `.agents/agent-harness-adapter.toml` from the working
directory up to the repository's root, never at or above your home
directory. Run them inside the repository, or pass `--root`. For your own
setup in your home directory, pass `--scope user`.

## Hooks don't run in a shared project

A hook command runs no hooks from a hooks file that
[another user](/agent-harness-adapter/reference/config/#files-of-another-user)
of the machine might have put in a folder above the one where the agent works.
It then prints the message
`agent-harness-adapter: … is not used, because … belongs to the user …`, which
some agents don't show. To see the message, run this command in the folder where
the agent works:

```sh
echo '{}' | agent-harness-adapter hook --hooks .agents/hooks.json codex pre-compact
```

If the command uses the file, it prints no such message, and runs your hooks for
a compaction, if you have any. If it prints the message, work in your own clone,
or start the agent at the top of the project, where `.agents` and the files in it
must have the same owner as the top folder.

## Update the command

Update it as you installed it (`npm install -g @six5536/agent-harness-adapter`
or `cargo install agent-harness-adapter`), then run `install` once. `install`
rewrites each part that the new version writes differently, and `status`
tells you if anything is left. Before 1.0, read the notes of each
[release](https://github.com/six5536/agent-harness-adapter/releases) for
breaking changes.
