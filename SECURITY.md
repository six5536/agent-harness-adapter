# Security policy

This policy explains how to report a vulnerability in agent-harness-adapter,
and which versions receive security fixes.

- [Supported versions](#supported-versions)
- [Reporting a vulnerability](#reporting-a-vulnerability)
- [Scope](#scope)

## Supported versions

agent-harness-adapter is pre-1.0. Security fixes go into the latest release
and the `main` branch only. Older versions don't receive fixes, so upgrade to
the latest release to get a fix.

## Reporting a vulnerability

Report a security issue privately, through GitHub's private vulnerability
reporting:

1. Open the [Security tab](https://github.com/six5536/agent-harness-adapter/security)
   of the repository.
2. Click **Report a vulnerability** to start a private advisory.

Don't open a public issue for a suspected vulnerability. The maintainer
acknowledges each report, and coordinates a fix and a disclosure date with
you.

## Scope

agent-harness-adapter writes the files read by a harness, an agent runtime
such as Claude Code: instructions files, JSON settings files, and a record
file. It writes them for the tool that uses it. These problems are in scope:

- A write outside the root directory given by the tool, or through a path not
  supplied by the tool.
- A write that isn't atomic, or that changes a file which `install` reported
  that it left alone, such as an `edited` part without `--force`, or a
  declined part.
- An operation that refuses but still writes some files.
- Supply-chain problems in what the release pipeline publishes, such as a
  publish from outside the release workflow.
- A dependency of a published release that got past the `cargo-deny` gates:
  a crate with a security advisory, which `mise run audit` checks with
  `cargo deny check advisories`, or a crate that
  `cargo deny check licenses bans sources` refuses for its license or its
  source, or because the project bans it.
