# six5536-agent-harness-adapter

Python binding of [agent-harness-adapter](https://github.com/six5536/agent-harness-adapter):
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

The binding isn't on PyPI yet. Until its first release there, build it from
the repository with [maturin](https://www.maturin.rs/): run `maturin develop`
in `crates/bind/agent-harness-adapter-py`.

After the first release, install it from PyPI:

```sh
pip install six5536-agent-harness-adapter
```

## Usage

```python
import sys
import agent_harness_adapter as aha

# Install the integration declared in a tool's manifest, or, with `None` as
# the manifest, the repository's config.
result = aha.install("mytool.harness.toml", ["claude", "codex"])

# Run as the hook command (`run = "mytool hook"` in the manifest). In every
# harness, `decide` gets Claude Code's hook input, and returns Claude Code's
# answer JSON.
def decide(hook):
    command = (hook.get("tool_input") or {}).get("command", "")
    if hook["hook_event_name"] == "PreToolUse" and "rm -rf" in command:
        return {"decision": "block", "reason": "mytool refuses rm -rf"}
    return None  # allow

sys.exit(aha.run_hook(sys.argv[2], sys.argv[3], decide))
```

The module's functions include `install`, `uninstall`, `status`,
`parse_hook`, `answer_hook`, `run_hook`, and `schema`. A function that fails
raises `ValueError` with the library's message.

The guide, the manifest, the hook contract, and the API reference are at
<https://six5536.github.io/agent-harness-adapter/use/python/>.

## License

MIT licensed.
