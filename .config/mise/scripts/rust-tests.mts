// Runs one tier of the workspace's Rust tests with nextest.
//
// Usage: rust-tests.mts fast|slow|ci|local
//
// - The tests build with every feature, so that a test behind a feature that isn't a default
//   runs in every run. A crate that sets `[package.metadata.coverage] skip = true` in its
//   Cargo.toml, such as a binding tested by another language, builds with its default
//   features in a separate run, because its features needn't all be on together.
// - With TEST_COVERAGE set, the tests run through cargo-llvm-cov, and the counts stay in
//   cargo's build output for rust-coverage-report.mts.
// - A pack that runs a service, such as a database, sets RUST_TESTS_SERVICE_<NAME> to the
//   nextest filter of the tests that need the service. In CI on macOS and Windows, where no
//   service runs, every tier leaves out those tests.

import { spawnSync } from "node:child_process";
import process from "node:process";
import { isRecord, type Package, workspacePackages } from "./lib/cargo-metadata.mts";
import { catalogue } from "./lib/catalogue.mts";
import { inCi } from "./test-tiers/run-tests.mts";

export const t = catalogue({
  usage: "usage: rust-tests.mts fast|slow|ci|local",
  leftOut:
    "test:{{tier}}:rust: left out the tests of {{variable}}, {{filter}}, because CI runs no service on {{platform}}. CI runs these tests on Linux.",
  cleanFailed: "cargo llvm-cov clean failed",
  cargoNotStarted: "cargo failed to start: {{reason}}",
});

type Env = Record<string, string | undefined>;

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
    throw new RangeError(t("usage"));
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

// The prefix of the variables that give the filters of the tests that need a service.
const SERVICE_PREFIX = "RUST_TESTS_SERVICE_";

// A filter of the tests that need a service, from the variable `variable`.
export interface ServiceFilter {
  variable: string;
  filter: string;
}

// The filters of the tests that need a service, from each variable
// RUST_TESTS_SERVICE_<NAME> of `env` that isn't empty, in the order of the variables'
// names.
export function serviceFilters(env: Env): ServiceFilter[] {
  return Object.entries(env)
    .filter(([variable]) => variable.startsWith(SERVICE_PREFIX))
    .map(([variable, value]) => ({ variable, filter: (value ?? "").trim() }))
    .filter(({ filter }) => filter !== "")
    .toSorted((a, b) => (a.variable < b.variable ? -1 : a.variable > b.variable ? 1 : 0));
}

// The name of the platform `platform` on which CI runs no service, or undefined where
// CI runs the services.
function serviceless(platform: NodeJS.Platform): string | undefined {
  return platform === "darwin" ? "macOS" : platform === "win32" ? "Windows" : undefined;
}

// The filters of the tests that the tiers leave out in the environment `env` on the
// platform `platform`: each service's filter in CI on macOS and Windows, and none
// elsewhere, because a developer can run a service on a Mac outside the dev container.
export function leftOutFilters(env: Env, platform: NodeJS.Platform): ServiceFilter[] {
  return inCi(env) && serviceless(platform) !== undefined ? serviceFilters(env) : [];
}

// The line printed for each filter of `leftOut` by the tier `tier` on the platform
// `platform`.
export function leftOutLines(
  tier: Tier,
  leftOut: ServiceFilter[],
  platform: NodeJS.Platform,
): string[] {
  const name = serviceless(platform) ?? platform;
  return leftOut.map(({ variable, filter }) =>
    t("leftOut", { tier, variable, filter, platform: name }),
  );
}

// The expression that leaves out the tests of `leftOut`, or undefined for none.
function exclusion(leftOut: ServiceFilter[]): string | undefined {
  return leftOut.length === 0
    ? undefined
    : `not (${leftOut.map(({ filter }) => `(${filter})`).join(" or ")})`;
}

// The arguments of nextest that select the tests of the tier `tier`, without the tests
// of `leftOut`. The default filter of .config/nextest.toml keeps the CI and the local
// tiers out of the fast and the slow tiers, and nextest combines it with an `-E` filter
// with `and`. The arguments of the CI and the local tiers turn the default filter off,
// and each selects the module of its tier instead. The filter of the CI tier leaves out
// the tests of the local tier, so a test in both modules runs only in the local tier.
// The expression that leaves out the tests of `leftOut` joins a tier's own filter with
// `and`, because nextest takes the union of several `-E` filters. Every tier passes
// without a test, because a new crate, or a crate of types alone, has none.
export function selectArgs(tier: Tier, leftOut: ServiceFilter[] = []): string[] {
  const without = exclusion(leftOut);
  const own = without === undefined ? [] : ["-E", without];
  if (tier === "fast") {
    return ["--no-tests=pass", ...own];
  }
  if (tier === "slow") {
    return [...ignored, ...own];
  }
  const filter =
    tier === "ci"
      ? "test(/(^|::)ci_only::/) and not test(/(^|::)local_only::/)"
      : "test(/(^|::)local_only::/)";
  return [
    ...ignored,
    "--ignore-default-filter",
    "-E",
    without === undefined ? filter : `(${filter}) and ${without}`,
  ];
}

// The arguments of cargo that select the measured crates of the workspace, without the
// crates of `skipped`, with every feature.
function measuredArgs(skipped: string[]): string[] {
  return ["--workspace", ...skipped.flatMap((name) => ["--exclude", name]), "--all-features"];
}

// The arguments of cargo that run the tier `tier` of the measured crates on the plain
// build, without the tests of `leftOut`.
export function plainArgs(tier: Tier, skipped: string[], leftOut: ServiceFilter[] = []): string[] {
  return ["nextest", "run", ...measuredArgs(skipped), ...selectArgs(tier, leftOut)];
}

// The arguments of cargo that run the tier `tier` of the crates of `skipped`, with
// their default features, without the tests of `leftOut`.
export function skippedArgs(
  tier: Tier,
  skipped: string[],
  leftOut: ServiceFilter[] = [],
): string[] {
  return [
    "nextest",
    "run",
    ...skipped.flatMap((name) => ["-p", name]),
    ...selectArgs(tier, leftOut),
  ];
}

// The arguments of cargo that run the tier `tier` of the measured crates on the build of
// the coverage, without the tests of `leftOut`, and keep the counts without a report.
export function coverageArgs(
  tier: Tier,
  toolchain: string | undefined,
  skipped: string[],
  leftOut: ServiceFilter[] = [],
): string[] {
  return [
    ...toolchainArgs(toolchain),
    "llvm-cov",
    "nextest",
    ...measuredArgs(skipped),
    "--locked",
    ...selectArgs(tier, leftOut),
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
  // The filters of the tests that the tier leaves out.
  leftOut: ServiceFilter[];
  cargo: Cargo;
  error: (line: string) => void;
}

// Runs the tier, and returns the exit code: that of the first run of cargo that fails.
export function runTier(run: Run): number {
  const { cargo, coverage, leftOut, tier, toolchain } = run;
  const measured = measuredCrates(run.packages);
  const skipped = skippedCrates(run.packages);
  const runs: string[][] = [];
  if (measured.length > 0) {
    if (coverage === "start") {
      runs.push(cleanArgs(toolchain));
    }
    runs.push(
      coverage === ""
        ? plainArgs(tier, skipped, leftOut)
        : coverageArgs(tier, toolchain, skipped, leftOut),
    );
  }
  if (skipped.length > 0) {
    runs.push(skippedArgs(tier, skipped, leftOut));
  }
  for (const args of runs) {
    const status = cargo(args);
    if (status !== 0) {
      if (args.includes("clean")) {
        run.error(t("cleanFailed"));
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
    console.error(t("cargoNotStarted", { reason: result.error.message }));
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
  const leftOut = leftOutFilters(process.env, process.platform);
  for (const line of leftOutLines(tier, leftOut, process.platform)) {
    console.log(line);
  }
  return runTier({
    tier,
    // The build of the coverage runs with --locked, and so does the list of the crates
    // for it.
    packages: workspacePackages(...(coverage === "" ? [] : ["--locked"])),
    coverage,
    toolchain: process.env.RUST_NIGHTLY,
    leftOut,
    cargo: spawnCargo,
    error: console.error,
  });
}

if (import.meta.main) {
  process.exitCode = main(process.argv.slice(2));
}
