# Example: a Python tool

`mytool.py` refuses destructive shell commands. `mytool.harness.toml` declares
mytool's instructions, a skill, and two bridged hooks: in every harness,
`agent-harness-adapter hook` gives `mytool.py` Claude Code's hook input.
`agent-harness-adapter` installs the instructions, the skill, and the hooks, and
runs the hooks.

To install mytool into Claude Code, Codex, and Gemini CLI, run from the
repository's root:

```sh
agent-harness-adapter install --manifest examples/python-tool/mytool.harness.toml --harness claude,codex,gemini
```

`test_example.py` installs mytool into a temporary project, and runs each
installed hook command as Claude Code, Codex, and Gemini CLI would, with the
input in each agent's form. CI runs the test. To run it yourself, from the
repository's root:

```sh
cargo build -p agent-harness-adapter
python3 examples/python-tool/test_example.py target/debug/agent-harness-adapter
```
