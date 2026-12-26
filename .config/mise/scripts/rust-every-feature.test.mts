// Tests the runs of cargo made by rust-every-feature.mts for a subcommand, without
// running cargo.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import process from "node:process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { inTempFolder, testEnv } from "./lib/test-env.mts";
import type { Package } from "./lib/cargo-metadata.mts";
import { featureRuns } from "./rust-every-feature.mts";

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

// sokf-tests: six5536/rust:#rust-2_ac-1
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

// sokf-tests: six5536/rust:#rust-2_ac-2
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

test("the script stops without a subcommand with its usage, before cargo runs", () => {
  const path = fileURLToPath(new URL("rust-every-feature.mts", import.meta.url));
  inTempFolder((dir) => {
    for (const args of [[], ["--locked"]]) {
      const result = spawnSync(process.execPath, [path, ...args], {
        encoding: "utf8",
        env: { ...testEnv(dir), PATH: "" },
      });
      assert.equal(result.status, 2, args.join(" "));
      assert.match(result.stderr, /^usage: rust-every-feature\.mts <subcommand>/u);
    }
  });
});
