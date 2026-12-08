# @six5536/agent-harness-adapter

This package installs the `agent-harness-adapter` command through npm.

One agent setup, every coding agent. Write your instructions, skills, and
hooks once, in the standard sources (`AGENTS.md` and `.agents/`), and
`agent-harness-adapter` makes Claude Code, OpenAI Codex, Gemini CLI, GitHub
Copilot, Cursor, Factory Droid, Pi, OpenCode, Kilo Code, Qwen Code, Devin,
and any agent that reads `AGENTS.md` use them. A tool in any language can use
the command in the same way to install its own integration into every agent.

- [Status](#status)
- [Install](#install)
- [Documentation](#documentation)
- [License](#license)

## Status

**Unstable.** `agent-harness-adapter` is at a 0.x version, and its commands, options, and file formats can change in any release.

## Install

```sh
npm install -g @six5536/agent-harness-adapter
```

This package is a launcher. It lists the package of a prebuilt binary for
each supported platform in `optionalDependencies`. npm installs only the
package for your machine, and a small JavaScript shim runs its binary.

**Supported platforms:** Linux and macOS (`x64` and `arm64`), and Windows
(`x64`). On any other platform, build the command from source with the Rust
toolchain:

```sh
cargo install agent-harness-adapter
```

## Documentation

The documentation is at <https://six5536.github.io/agent-harness-adapter/>.

## License

MIT. See <https://github.com/six5536/agent-harness-adapter/blob/main/LICENSE>.
