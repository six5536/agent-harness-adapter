# agent-harness-adapter-core

[![crates.io](https://img.shields.io/crates/v/agent-harness-adapter-core.svg)](https://crates.io/crates/agent-harness-adapter-core)
[![docs.rs](https://img.shields.io/docsrs/agent-harness-adapter-core)](https://docs.rs/agent-harness-adapter-core)

One agent setup, every coding agent: the library behind
`agent-harness-adapter`. Write instructions, skills, and hooks once, or read
them from the standard sources (`AGENTS.md`, `.agents/skills`,
`.agents/hooks.json`, `.mcp.json`, and `.agents/agents`), and install them into
Claude Code, OpenAI Codex, Gemini CLI, GitHub Copilot, Cursor, Factory Droid,
Pi, OpenCode, Kilo Code, Qwen Code, Devin, and any agent that reads
`AGENTS.md`.

The library writes shared content once, leaves each source where the agents
read it, and never overwrites a change made by the user. In every agent, a
hook uses one contract: Claude Code's.

**Documentation:** <https://six5536.github.io/agent-harness-adapter/>, with
the [Rust guide](https://six5536.github.io/agent-harness-adapter/use/rust/),
what [each harness](https://six5536.github.io/agent-harness-adapter/reference/harnesses/)
gets, and [the hook contract](https://six5536.github.io/agent-harness-adapter/reference/hook-contract/).

A tool in another language uses the same library through the
[`agent-harness-adapter`](https://crates.io/crates/agent-harness-adapter)
command, or through the Node and Python bindings.

- [Status](#status)
- [Install](#install)
- [Usage](#usage)
- [Modules](#modules)
- [Notes](#notes)
- [Contributing](#contributing)
- [License](#license)

## Status

**Unstable.** The library is at a 0.x version, and its interface can change in any release.

## Install

The library needs Rust 1.98 or newer. This minimum supported Rust version
(MSRV) is the one that oxc needs, and `same-same` uses oxc to compare the
generated JavaScript and TypeScript. The project raises the MSRV only when it
needs to, and only in a minor release.

```bash
cargo add agent-harness-adapter-core
```

## Usage

Implement `Tool` for your CLI, and call `install` and `status`:

```rust
use std::{path::PathBuf, sync::Arc};

use agent_harness_adapter_core::{
    DeclinedStore, Harness, InstallOptions, Integration, Result, Scope, State, TomlDeclined, Tool,
    harness,
    hook::Event,
    install,
    integration::{Hook, McpServer, Skill},
    status,
};

struct MyTool {
    project: PathBuf,
}

impl Tool for MyTool {
    fn name(&self) -> &str {
        "mytool"
    }

    fn harnesses(&self) -> Vec<Arc<dyn Harness>> {
        harness::builtin()
    }

    fn integration(&self, _scope: Scope) -> Integration {
        Integration::new()
            .instructions("Run `mytool check` before you stop.\n")
            .skill(Skill::new("mytool", "Checks the project with mytool.", "# mytool\n"))
            .hook(Hook::new(Event::Stop, "mytool hook {harness} {event}"))
            .mcp_server(McpServer::stdio("mytool", "mytool", ["mcp"]))
            .allow_command("mytool")
    }

    fn root(&self, _scope: Scope) -> Result<PathBuf> {
        Ok(self.project.clone())
    }

    fn record_path(&self, _scope: Scope) -> Result<PathBuf> {
        Ok(self.project.join(".mytool/harness.toml"))
    }

    fn declined_store(&self, _scope: Scope) -> Result<Box<dyn DeclinedStore + '_>> {
        Ok(Box::new(TomlDeclined::new(
            self.project.join(".mytool/config.toml"),
            ".mytool/config.toml",
        )))
    }
}

# fn main() -> Result<()> {
# let project = std::env::temp_dir().join(format!("agent-harness-adapter-readme-{}", std::process::id()));
# let _ = std::fs::remove_dir_all(&project);
let tool = MyTool { project };
let result = install(&tool, &InstallOptions::new(["claude", "codex", "pi"], Scope::Project))?;
print!("{}", result.to_text());
// claude:
//   created AGENTS.md (instructions)
//   created .claude/skills (skills)
//   created .claude/settings.json (hooks)
//   ...
// codex:
//   shared  AGENTS.md (instructions, by claude)
//   created .agents/skills (skills)
//   created .codex/hooks.json (hooks)
//   created .codex/config.toml (mcp)
//   unsupported: permissions
//   note: new hooks run only once approved in Codex's /hooks
//   ...
// pi:
//   shared  AGENTS.md (instructions, by claude)
//   shared  .agents/skills (skills, by codex)
//   created .pi/extensions (hooks)
//   ...
let again = status(&tool, ["claude", "codex", "pi"], Scope::Project)?;
for h in &again.harnesses {
    assert!(h.parts.iter().all(|p| matches!(p.state, State::Current | State::Shared)));
}
# std::fs::remove_dir_all(&tool.project).unwrap();
# Ok(())
# }
```

The hook command answers in the form of the harness that ran it:

```rust,no_run
use std::io;

use agent_harness_adapter_core::{
    harness,
    hook::{Answer, Event, HookInput, emit},
};

// mytool hook <harness> <event>
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(h) = harness::find(&args[2]) else { std::process::exit(2) };
    let Ok(event) = args[3].parse::<Event>() else { std::process::exit(2) };
    let input = HookInput::read(h.as_ref(), event, io::stdin());
    // Where a hook can deny, such as before a tool call, deny an input that doesn't parse.
    let answer: Result<Answer, String> = Ok(if let Some(denial) = input.denial(h.as_ref()) {
        denial
    } else if input.continuing {
        Answer::Allow { stderr: None }
    } else {
        Answer::Continue { reason: "Run `mytool check` first.".into() }
    });
    let code = emit(h.as_ref(), event, answer, &mut io::stdout(), &mut io::stderr()).unwrap_or(1);
    std::process::exit(code.into());
}
```

## Modules

- `integration`: `Integration` and its items (`Skill`, `Hook`, `McpServer`, `Agent`, and `Command`)
- `harness`: the `Harness` contract, the parts, their states, and `install`, `uninstall`, `status`, and `installed`, which work the same for every harness, and `same_text`, which compares two texts of a file in the same way as `install` and `status`
- `hook`: the events, `HookInput`, `Answer`, `emit`, and `LoopGuard`, with these submodules:
  - `wire`: the hook contract (Claude Code's protocol)
  - `file`: the hooks file
  - `claude_names`: tool calls in Claude Code's terms
- `manifest`: an integration declared in a TOML or JSON file (`Manifest`, `ManifestTool`), as the `agent-harness-adapter` command reads it, and `find_config`, which finds the config `.agents/agent-harness-adapter.toml`
- `claude`, `codex`, `factory`, `gemini`, `copilot`, `cursor`, `pi`, `opencode`, `kilo`, `qwen`, `devin`, `agents_md`: one harness each
- `report`: `Finding` and `Report`, with their text and JSON forms
- `cli`: exit codes (0 ok, 1 errors found, 2 usage or internal error), stdout, broken pipes, and `finish`
- `fs`: `read_text`, `write_atomic`, `write_atomic_with`, `FileAccess`, and `has_more_readers`
- `jsonc`: `parse`, `has_comments`, and `without_mark`, for JSON with comments, trailing commas, or a byte order mark

## Notes

- The library turns on the `preserve_order` feature of `serde_json`, so that a
  merge keeps the user's key order. Cargo turns a feature on for the whole
  build, so every other crate in the build that uses `serde_json` also gets
  maps that keep the insertion order.
- The library compares each part by its meaning, through `same-same`, so a part
  laid out again by a formatter stays current.
- The record, the TOML file at the tool's `record_path`, contains the
  fingerprints of `same-same`. After an upgrade from
  0.4, a part that differs from the tool's content therefore shows as edited,
  with a warning, until you run `install --force <part>` once.
- Version 0.4 of agent-harness-adapter refuses a record of 0.5 that contains a file part,
  and reads any other record of 0.5 as a record whose values it can't check. So
  every tool that installs into the same project moves to 0.5 at the same time.

## Contributing

See [CONTRIBUTING.md](https://github.com/six5536/agent-harness-adapter/blob/main/CONTRIBUTING.md).

## License

MIT. See [LICENSE](https://github.com/six5536/agent-harness-adapter/blob/main/LICENSE).
