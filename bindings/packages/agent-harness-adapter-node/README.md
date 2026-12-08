# @six5536/agent-harness-adapter-node

Node binding of [agent-harness-adapter](https://github.com/six5536/agent-harness-adapter):
one agent setup, every coding agent. Install instructions, skills, and hooks
into Claude Code, OpenAI Codex, Gemini CLI, GitHub Copilot, Cursor, Factory
Droid, Pi, OpenCode, Kilo Code, Qwen Code, Devin, and any agent that reads
`AGENTS.md`. In all of them, your hook command answers hooks in one format:
Claude Code's.

- [Status](#status)
- [Install](#install)
- [Usage](#usage)
- [License](#license)

## Status

**Unstable.** The binding is at a 0.x version, and its interface can change in any release.

## Install

```sh
npm install @six5536/agent-harness-adapter-node
```

npm installs a prebuilt addon for Linux with glibc on x64 and arm64, macOS on
x64 and arm64, and Windows on x64.

## Usage

```js
const aha = require("@six5536/agent-harness-adapter-node");

// Install the integration declared in a tool's manifest, or, with `null` as
// the manifest, the repository's config.
const result = aha.install("mytool.harness.toml", ["claude", "codex"]);

// Run as the hook command (`run = "mytool hook"` in the manifest). In every
// harness, the callback gets Claude Code's hook input, and returns Claude
// Code's answer JSON.
const [harness, event] = process.argv.slice(3);
aha
  .runHook(harness, event, (hook) =>
    hook.hook_event_name === "PreToolUse" && String(hook.tool_input?.command).includes("rm -rf")
      ? { decision: "block", reason: "mytool refuses rm -rf" }
      : null,
  )
  .then((code) => process.exit(code));
```

The package's functions include `install`, `uninstall`, `status`,
`parseHook`, `answerHook`, `runHook`, and `schema`. A function that fails
throws an error with the library's message.

The package includes TypeScript types.

The guide and the API reference are at
<https://six5536.github.io/agent-harness-adapter/use/node/>.

## License

MIT licensed.
