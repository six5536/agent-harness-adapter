// Tests how rust-tests.mts builds cargo's arguments for a tier, with and without the
// coverage, and which runs of cargo a tier makes, without running cargo.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import process from "node:process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type { Package } from "./lib/cargo-metadata.mts";
import {
  cleanArgs,
  coverageArgs,
  measuredCrates,
  parseTier,
  plainArgs,
  runTier,
  selectArgs,
  skippedArgs,
  skippedCrates,
  type Tier,
  toolchainArgs,
} from "./rust-tests.mts";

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

test("the tier is fast, long, ci, or local, and any other argument is refused with the usage", () => {
  for (const tier of ["fast", "long", "ci", "local"]) {
    assert.equal(parseTier([tier]), tier);
  }
  for (const args of [[], ["platform"], ["fast", "long"]]) {
    assert.throws(() => parseTier(args), /usage: rust-tests\.mts fast\|long\|ci\|local/u);
  }
});

test("the script stops at another argument with the code of a usage error", () => {
  const path = fileURLToPath(new URL("rust-tests.mts", import.meta.url));
  const result = spawnSync(process.execPath, [path, "platform"], { encoding: "utf8" });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /^usage: rust-tests\.mts fast\|long\|ci\|local/u);
});

test("a crate whose manifest sets coverage.skip to true is skipped", () => {
  const packages = [
    crate("lib"),
    crate("py", skip),
    crate("app", { coverage: { skip: false } }),
    crate("node", { coverage: { skip: "true" } }),
  ];
  assert.deepEqual(measuredCrates(packages), ["lib", "app", "node"]);
  assert.deepEqual(skippedCrates(packages), ["py"]);
});

test("without a nightly toolchain, cargo runs its own", () => {
  assert.deepEqual(toolchainArgs(), []);
  assert.deepEqual(toolchainArgs(""), []);
  assert.deepEqual(toolchainArgs("nightly-2026-11-05"), ["+nightly-2026-11-05"]);
});

test("the fast tier selects the tests that aren't ignored, and each other tier the ignored tests of its own", () => {
  assert.deepEqual(selectArgs("fast"), []);
  assert.deepEqual(selectArgs("long"), ["--run-ignored", "only", "--no-tests=pass"]);
  assert.deepEqual(selectArgs("ci").slice(3), [
    "--ignore-default-filter",
    "-E",
    "test(/(^|::)ci_only::/) and not test(/(^|::)local_only::/)",
  ]);
  assert.deepEqual(selectArgs("local").slice(3), [
    "--ignore-default-filter",
    "-E",
    "test(/(^|::)local_only::/)",
  ]);
});

test("a tier builds the measured crates with every feature", () => {
  assert.deepEqual(plainArgs("fast", []), ["nextest", "run", "--workspace", "--all-features"]);
  assert.deepEqual(plainArgs("long", ["py"]), [
    "nextest",
    "run",
    "--workspace",
    "--exclude",
    "py",
    "--all-features",
    "--run-ignored",
    "only",
    "--no-tests=pass",
  ]);
});

test("a tier builds the skipped crates with their default features, and passes without a test", () => {
  assert.deepEqual(skippedArgs("fast", ["py", "node"]), [
    "nextest",
    "run",
    "-p",
    "py",
    "-p",
    "node",
    "--no-tests=pass",
  ]);
  assert.deepEqual(skippedArgs("long", ["py"]), [
    "nextest",
    "run",
    "-p",
    "py",
    "--run-ignored",
    "only",
    "--no-tests=pass",
  ]);
});

test("with the coverage, a tier selects the same tests, with every feature and the locked dependencies, and keeps its counts without a report", () => {
  for (const tier of ["fast", "long", "ci", "local"] as const) {
    assert.deepEqual(coverageArgs(tier, "nightly-2026-11-05", ["py"]), [
      "+nightly-2026-11-05",
      "llvm-cov",
      "nextest",
      "--workspace",
      "--exclude",
      "py",
      "--all-features",
      "--locked",
      ...selectArgs(tier),
      "--no-report",
    ]);
    // The same crates, features, and selection as without the coverage.
    assert.deepEqual(
      coverageArgs(tier, undefined, ["py"])
        .slice(2)
        .filter((arg) => arg !== "--locked" && arg !== "--no-report"),
      plainArgs(tier, ["py"]).slice(2),
    );
  }
});

test("the clean keeps the locked dependencies", () => {
  assert.deepEqual(cleanArgs("nightly"), [
    "+nightly",
    "llvm-cov",
    "clean",
    "--workspace",
    "--locked",
  ]);
});

// Runs the tier `tier` with a fake cargo, which exits with `status` from each call whose
// arguments include `failing`.
function run(tier: Tier, packages: Package[], coverage = "", failing = "", status = 100) {
  const calls: string[][] = [];
  const err: string[] = [];
  const code = runTier({
    tier,
    packages,
    coverage,
    toolchain: "nightly",
    cargo: (args) => {
      calls.push(args);
      return args.includes(failing) ? status : 0;
    },
    error: (line) => {
      err.push(line);
    },
  });
  return { code, calls, err };
}

test("without the coverage, a tier runs the measured crates, then the skipped ones", () => {
  const result = run("fast", [crate("lib"), crate("py", skip)]);
  assert.equal(result.code, 0);
  assert.deepEqual(result.calls, [plainArgs("fast", ["py"]), skippedArgs("fast", ["py"])]);
});

test("a workspace without a skipped crate makes one run", () => {
  assert.deepEqual(run("long", [crate("lib")]).calls, [plainArgs("long", [])]);
});

test("the first tier of a run with the coverage removes the earlier counts, and a later tier keeps them", () => {
  const packages = [crate("lib"), crate("py", skip)];
  assert.deepEqual(run("fast", packages, "start").calls, [
    cleanArgs("nightly"),
    coverageArgs("fast", "nightly", ["py"]),
    skippedArgs("fast", ["py"]),
  ]);
  assert.deepEqual(run("long", packages, "continue").calls, [
    coverageArgs("long", "nightly", ["py"]),
    skippedArgs("long", ["py"]),
  ]);
});

test("where every crate is skipped, a tier runs them alone, with the coverage too", () => {
  for (const coverage of ["", "start"]) {
    assert.deepEqual(run("fast", [crate("py", skip)], coverage).calls, [
      skippedArgs("fast", ["py"]),
    ]);
  }
});

test("a failed run of cargo fails the tier with its code, before the next run", () => {
  const result = run("fast", [crate("lib"), crate("py", skip)], "", "--all-features");
  assert.equal(result.code, 100);
  assert.equal(result.calls.length, 1);
});

test("a failed clean fails the tier before the tests, with a message", () => {
  const result = run("fast", [crate("lib")], "start", "clean", 1);
  assert.equal(result.code, 1);
  assert.deepEqual(result.calls, [cleanArgs("nightly")]);
  assert.deepEqual(result.err, ["cargo llvm-cov clean failed"]);
});
