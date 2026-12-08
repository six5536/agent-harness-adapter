// Runs one tier of the Rust tests of the workspace with nextest. The fast tier runs the
// tests that aren't ignored, and the slow, the CI, and the local tiers each run the
// ignored tests of their tier. The slow, the CI, and the local tiers pass where the
// workspace has no test of the tier.
//
// The tests build with every feature, so that a test behind a feature that isn't a
// default runs in every run. A crate that sets `[package.metadata.coverage] skip =
// true` in its Cargo.toml, such as a binding tested by another language, builds with
// its default features instead, in a separate run, because its features needn't all be
// on together.
//
// With the variable TEST_COVERAGE set, as `mise run test --coverage` sets it, the same
// tests run through cargo-llvm-cov, on a build that counts lines, with the locked
// dependencies. The counts stay in cargo's build output for rust-coverage-report.mts.
// The value `start` removes the counts of an earlier run first. The tests of a skipped
// crate run as they do without the variable, because no report counts their lines.
//
// Usage: rust-tests.mts fast|slow|ci|local

import { spawnSync } from "node:child_process";
import process from "node:process";
import { isRecord, type Package, workspacePackages } from "./lib/cargo-metadata.mts";

export type Tier = "fast" | "slow" | "ci" | "local";

// Runs cargo with `args`, and returns its exit status.
export type Cargo = (args: string[]) => number | null;

// The tier given by the arguments `args`.
export function parseTier(args: string[]): Tier {
  const tier = args.at(0);
  if (
    args.length !== 1 ||
    (tier !== "fast" && tier !== "slow" && tier !== "ci" && tier !== "local")
  ) {
    throw new RangeError("usage: rust-tests.mts fast|slow|ci|local");
  }
  return tier;
}

// Returns whether the crate `p` sets `package.metadata.coverage.skip` to true.
function isSkipped(p: Package): boolean {
  return isRecord(p.metadata) && isRecord(p.metadata.coverage) && p.metadata.coverage.skip === true;
}

// Returns the names of the crates whose lines the coverage measures: each crate that
// isn't skipped.
export function measuredCrates(packages: Package[]): string[] {
  return packages.filter((p) => !isSkipped(p)).map((p) => p.name);
}

// Returns the names of the crates that set `package.metadata.coverage.skip` to true.
export function skippedCrates(packages: Package[]): string[] {
  return packages.filter((p) => isSkipped(p)).map((p) => p.name);
}

// The toolchain argument of cargo, such as `+nightly-2026-11-05`, or none.
export function toolchainArgs(toolchain?: string): string[] {
  return toolchain === undefined || toolchain === "" ? [] : [`+${toolchain}`];
}

const ignored = ["--run-ignored", "only", "--no-tests=pass"];

// The arguments of nextest that select the tests of the tier `tier`. The default filter
// of .config/nextest.toml keeps the CI and the local tiers out of the fast and the slow
// tiers. The CI and the local tiers turn the default filter off, and each selects the
// module of its tier instead. The CI tier leaves out the local tier, so a test in both
// modules is local.
export function selectArgs(tier: Tier): string[] {
  if (tier === "fast") {
    return [];
  }
  if (tier === "slow") {
    return ignored;
  }
  const filter =
    tier === "ci"
      ? "test(/(^|::)ci_only::/) and not test(/(^|::)local_only::/)"
      : "test(/(^|::)local_only::/)";
  return [...ignored, "--ignore-default-filter", "-E", filter];
}

// The arguments of cargo that select the measured crates of the workspace, without the
// crates of `skipped`, with every feature.
function measuredArgs(skipped: string[]): string[] {
  return ["--workspace", ...skipped.flatMap((name) => ["--exclude", name]), "--all-features"];
}

// The arguments of cargo that run the tier `tier` of the measured crates on the plain
// build.
export function plainArgs(tier: Tier, skipped: string[]): string[] {
  return ["nextest", "run", ...measuredArgs(skipped), ...selectArgs(tier)];
}

// The arguments of cargo that run the tier `tier` of the crates of `skipped`, with
// their default features. The run passes without a test, because the measured crates
// can contain every test of the tier.
export function skippedArgs(tier: Tier, skipped: string[]): string[] {
  const select = selectArgs(tier);
  const empty = select.includes("--no-tests=pass") ? [] : ["--no-tests=pass"];
  return ["nextest", "run", ...skipped.flatMap((name) => ["-p", name]), ...select, ...empty];
}

// The arguments of cargo that run the tier `tier` of the measured crates on the build of
// the coverage, and keep the counts without a report.
export function coverageArgs(
  tier: Tier,
  toolchain: string | undefined,
  skipped: string[],
): string[] {
  return [
    ...toolchainArgs(toolchain),
    "llvm-cov",
    "nextest",
    ...measuredArgs(skipped),
    "--locked",
    ...selectArgs(tier),
    "--no-report",
  ];
}

// The arguments of cargo that remove the counts of an earlier run. Without `--locked`,
// the clean would rewrite a stale Cargo.lock before the build.
export function cleanArgs(toolchain: string | undefined): string[] {
  return [...toolchainArgs(toolchain), "llvm-cov", "clean", "--workspace", "--locked"];
}

export interface Run {
  tier: Tier;
  packages: Package[];
  // The value of TEST_COVERAGE, or an empty text where the coverage isn't measured.
  coverage: string;
  toolchain: string | undefined;
  cargo: Cargo;
  error: (line: string) => void;
}

// Runs the tier, and returns the exit code: that of the first run of cargo that fails.
export function runTier(run: Run): number {
  const { cargo, coverage, tier, toolchain } = run;
  const measured = measuredCrates(run.packages);
  const skipped = skippedCrates(run.packages);
  const runs: string[][] = [];
  if (measured.length > 0) {
    if (coverage === "start") {
      runs.push(cleanArgs(toolchain));
    }
    runs.push(coverage === "" ? plainArgs(tier, skipped) : coverageArgs(tier, toolchain, skipped));
  }
  if (skipped.length > 0) {
    runs.push(skippedArgs(tier, skipped));
  }
  for (const args of runs) {
    const status = cargo(args);
    if (status !== 0) {
      if (args.includes("clean")) {
        run.error("cargo llvm-cov clean failed");
      }
      return status ?? 1;
    }
  }
  return 0;
}

// Runs cargo in this process's terminal.
function spawnCargo(args: string[]): number | null {
  const result = spawnSync("cargo", args, { stdio: "inherit" });
  if (result.error !== undefined) {
    console.error(`cargo failed to start: ${result.error.message}`);
  }
  return result.status;
}

function main(args: string[]): number {
  let tier: Tier;
  try {
    tier = parseTier(args);
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    return 2;
  }
  const coverage = process.env.TEST_COVERAGE ?? "";
  return runTier({
    tier,
    // The build of the coverage runs with --locked, and so does the list of the crates
    // for it.
    packages: workspacePackages(...(coverage === "" ? [] : ["--locked"])),
    coverage,
    toolchain: process.env.RUST_NIGHTLY,
    cargo: spawnCargo,
    error: console.error,
  });
}

if (import.meta.main) {
  process.exitCode = main(process.argv.slice(2));
}
