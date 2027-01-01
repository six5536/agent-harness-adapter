// Tests the runs of cargo made by rust-every-feature.mts for a subcommand, and how the
// script runs a command, with a stand-in for cargo.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { inTempFolder, testEnv } from "./lib/test-env.mts";
import type { Package } from "./lib/cargo-metadata.mts";
import { featureRuns, run, t as text } from "./rust-every-feature.mts";

function crate(name: string, metadata: unknown = null): Package {
  return {
    name,
    version: "0.1.0",
    manifest: `/w/crates/${name}/Cargo.toml`,
    publish: null,
    metadata,
  };
}

const skip = { coverage: { skip: true } };

// sokf-tests: six5536/rust:#st-2
test("a subcommand runs over the workspace with every feature", () => {
  assert.deepEqual(featureRuns(["doc", "--no-deps", "--locked"], [crate("lib")]), [
    ["doc", "--no-deps", "--locked", "--workspace", "--all-features"],
  ]);
});

test("the options of the tool stay after the --", () => {
  assert.deepEqual(
    featureRuns(["clippy", "--all-targets", "--", "-D", "warnings"], [crate("lib")]),
    [["clippy", "--all-targets", "--workspace", "--all-features", "--", "-D", "warnings"]],
  );
});

test("a skipped crate runs with its default features, in a run of its own", () => {
  const packages = [crate("lib"), crate("py", skip), crate("node", skip)];
  assert.deepEqual(featureRuns(["clippy", "--all-targets", "--", "-D", "warnings"], packages), [
    [
      "clippy",
      "--all-targets",
      "--workspace",
      "--exclude",
      "py",
      "--exclude",
      "node",
      "--all-features",
      "--",
      "-D",
      "warnings",
    ],
    ["clippy", "--all-targets", "-p", "py", "-p", "node", "--", "-D", "warnings"],
  ]);
});

test("where every crate is skipped, only the skipped crates run, and a workspace without a crate runs nothing", () => {
  assert.deepEqual(featureRuns(["test", "--doc"], [crate("py", skip)]), [
    ["test", "--doc", "-p", "py"],
  ]);
  assert.deepEqual(featureRuns(["test", "--doc"], []), []);
});

test("the doc tests leave out a run in which no crate can have doc tests, and any other subcommand keeps it", () => {
  const lib = { ...crate("lib"), docTestable: true };
  const app = { ...crate("app"), docTestable: false };
  const py = { ...crate("py", skip), docTestable: false };
  const node = { ...crate("node", skip), docTestable: true };
  const docTests = ["test", "--doc"];
  const measured = [...docTests, "--workspace", "--exclude", "py", "--all-features"];
  assert.deepEqual(featureRuns(docTests, [app, py]), []);
  assert.deepEqual(featureRuns(docTests, [lib, app, py]), [measured]);
  assert.deepEqual(featureRuns(docTests, [app, py, node]), [
    [...docTests, "-p", "py", "-p", "node"],
  ]);
  assert.deepEqual(featureRuns(["doc"], [app, py]), [
    ["doc", "--workspace", "--exclude", "py", "--all-features"],
    ["doc", "-p", "py"],
  ]);
});

// Runs the doc tests through the script with a stand-in for cargo, which lists one crate
// with a target of each kind in `kinds`, and exits with 101 from every other subcommand.
// Returns the script's exit code, and the arguments of each run of cargo after the list.
function runDocTests(kinds: string[][]) {
  const script = fileURLToPath(new URL("rust-every-feature.mts", import.meta.url));
  const targets = kinds.map((kind) => ({ kind, doctest: false }));
  const demo = { name: "demo", version: "0.1.0", manifest_path: "/w/Cargo.toml", targets };
  return inTempFolder((dir) => {
    const bin = join(dir, "bin");
    mkdirSync(bin);
    writeFileSync(join(dir, "metadata.json"), JSON.stringify({ packages: [demo] }));
    writeFileSync(join(dir, "calls.txt"), "");
    writeFileSync(
      join(bin, "cargo"),
      '#!/bin/sh\nif [ "$1" = metadata ]; then cat metadata.json; else echo "$@" >>calls.txt; exit 101; fi\n',
      { mode: 0o755 },
    );
    const env = testEnv(dir);
    const { status } = spawnSync(process.execPath, [script, "test", "--doc"], {
      cwd: dir,
      env: { ...env, PATH: `${bin}${delimiter}${env.PATH}` },
    });
    return { status, calls: readFileSync(join(dir, "calls.txt"), "utf8") };
  });
}

test(
  "the doc tests run only where a target is a library that can have doc tests, and a failure of cargo still fails the script",
  { skip: process.platform === "win32" && "native Windows runs no shell script" },
  () => {
    const none = [["bin"], ["example"], ["cdylib"], ["dylib"], ["staticlib"], ["custom-build"]];
    assert.deepEqual(runDocTests(none), { status: 0, calls: "" });
    // cargo runs the doc tests of a library with `doctest = false` too when it gets `--doc`.
    for (const kind of [["lib"], ["rlib"], ["proc-macro"], ["cdylib", "rlib"]]) {
      assert.deepEqual(
        runDocTests([["bin"], kind]),
        { status: 101, calls: "test --doc --workspace --all-features\n" },
        kind.join(", "),
      );
    }
  },
);

test("run returns the exit code of a command that fails, and prints the cause and returns 1 where a command can't start", (t) => {
  const error = t.mock.method(console, "error", () => {});
  assert.equal(run(process.execPath, ["-e", "process.exit(3)"]), 3);
  assert.equal(error.mock.callCount(), 0);
  assert.equal(run("no-such-command", []), 1);
  const message = String(error.mock.calls[0]?.arguments[0]);
  assert.ok(message.startsWith(text("notStarted", { command: "no-such-command", reason: "" })));
  assert.match(message, /ENOENT/u);
});

test("the script stops without a subcommand with its usage, before cargo runs", () => {
  const path = fileURLToPath(new URL("rust-every-feature.mts", import.meta.url));
  inTempFolder((dir) => {
    for (const args of [[], ["--locked"]]) {
      const result = spawnSync(process.execPath, [path, ...args], {
        encoding: "utf8",
        env: { ...testEnv(dir), PATH: "" },
      });
      assert.equal(result.status, 2, args.join(" "));
      assert.equal(result.stderr, `${text("usage")}\n`);
    }
  });
});
