# agent-harness-adapter

One agent setup, every coding agent. Write your instructions, skills, and hooks
once, in `AGENTS.md` and `.agents/`, and Claude Code, OpenAI Codex, Gemini CLI,
GitHub Copilot, Cursor, Factory Droid, Pi, OpenCode, Kilo Code, Qwen Code,
Devin, and any agent that reads `AGENTS.md` use them. You write each hook once,
in Claude Code's format, and it runs in every agent.

Use agent-harness-adapter from the command line, Rust, Node, or Python. A tool
can use it in the same way to install its own instructions, skills, and hooks
into every agent.

One command brings over your Claude Code setup:

```sh
npm install -g @six5536/agent-harness-adapter   # or: cargo install agent-harness-adapter
cd my-repo
agent-harness-adapter install                    # picks your agents, moves Claude Code's setup, and writes the config
```

**Documentation:** <https://six5536.github.io/agent-harness-adapter/>

- [Status](#status)
- [Packages](#packages)
- [Examples](#examples)
- [Contributing](#contributing)
- [License](#license)

## Status

**Unstable.** Each package is at a 0.x version. The command's subcommands, options, and file formats can change in any release, and so can the interfaces of the library and the bindings.

## Packages

| Package                                                                                                                       | What it is                               |
| ----------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------- |
| [`agent-harness-adapter`](crates/app/agent-harness-adapter) (crates.io, npm [`@six5536/agent-harness-adapter`](packages/cli)) | The command.                             |
| [`agent-harness-adapter-core`](crates/lib/agent-harness-adapter-core) (crates.io)                                             | The Rust library.                        |
| [`@six5536/agent-harness-adapter-node`](bindings/packages/agent-harness-adapter-node) (npm)                                   | The Node binding, with TypeScript types. |
| [`six5536-agent-harness-adapter`](crates/bind/agent-harness-adapter-py) (PyPI, not yet published)                             | The Python binding.                      |

## Examples

- [A Python tool](examples/python-tool), plugged into Claude Code, Codex, and Gemini CLI through `agent-harness-adapter`.
- [The site's examples](docs/examples), in each language, which CI runs.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

The documentation site, an Astro Starlight project, is in [`docs/`](docs).
`mise run site:build` builds it, and `cd docs && npm ci && npm run dev` serves it.

## License

MIT. See [LICENSE](LICENSE).
