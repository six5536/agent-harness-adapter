# Contributing to agent-harness-adapter

This guide explains how to report a bug or ask for a feature, and how to build agent-harness-adapter from this repository.

This repository is a read-only mirror of agent-harness-adapter. For each release, an export from the project's own repository adds one commit to it, and nobody commits to it directly.

- [Report a bug or ask for a feature](#report-a-bug-or-ask-for-a-feature)
- [Build agent-harness-adapter](#build-agent-harness-adapter)

## Report a bug or ask for a feature

Open an issue, with the bug report or the feature request template. A pull request can't be merged here, because the next release replaces the whole tree. When you have a change in mind, describe it in an issue, and include a patch there if you have one.

## Build agent-harness-adapter

The project pins its toolchains in `rust-toolchain.toml`, in `.mise.toml`, and in the files of `.config/mise/conf.d/`, and [mise](https://mise.jdx.dev/) installs them. To install the toolchains and build the command, run:

```sh
mise install
cargo build --locked -p agent-harness-adapter
```

`mise run build:node` builds the Node binding's addon, and `mise run site:build` builds the documentation site, in `docs/`.

To build the release artefacts as the release does, install the npm workspace's dependencies, and run a build task, such as the task that builds the command for Linux on x64:

```sh
npm install
mise run build:release:ubuntu:linux-x64
```

`mise tasks ls --hidden` lists a build task for each artefact: the command, the Node addon, and the Python wheel for each of five platforms, and the Python source distribution. The middle part of a task's name gives the operating system that the task runs on.

The workflow `.github/workflows/publish.yml` runs the release. With `build.yml`, it builds every artefact, smoke-tests the command, publishes the crates and the packages, and creates the GitHub release with the notes from the tag's message. After it, `docs.yml` deploys the documentation site.

The GitHub releases contain the notes of every release, and are the project's changelog.
