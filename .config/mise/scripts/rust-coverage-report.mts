// Reports the coverage of the Rust tests measured by a run with --coverage, such as
// `mise run test --coverage`, from the counts left by rust-tests.mts in cargo's build
// output. It prints the line coverage of each crate of the workspace, counted over the
// crate's own lines alone, and writes the HTML report. A crate without lines to
// measure, such as a crate only for Windows in a run on Linux, gets a note. A crate
// that sets `[package.metadata.coverage] skip = true` in its Cargo.toml isn't
// measured. The report sets no minimum coverage, because the coverage shows which code
// the tests run, and no percentage is a goal.
//
// Usage: rust-coverage-report.mts

import { spawnSync } from "node:child_process";
import process from "node:process";
import { isRecord, type Package, workspacePackages } from "./lib/cargo-metadata.mts";
import { measuredCrates, skippedCrates, toolchainArgs } from "./rust-tests.mts";

export interface Lines {
  count: number;
  covered: number;
  percent: number;
}

// Runs cargo with `args`, and returns its exit status and, where `capture` is true,
// its standard output, which otherwise goes to the terminal.
export type Cargo = (args: string[], capture: boolean) => { status: number | null; stdout: string };

// The arguments with which cargo prints the summary of the crate `name` as JSON. With
// `--package`, the summary counts only the crate's own files, with the lines run by the
// tests of every crate, and leaves out the files of a crate nested in its folder.
export function summaryArgs(toolchain: string | undefined, name: string): string[] {
  return [
    ...toolchainArgs(toolchain),
    "llvm-cov",
    "report",
    "--json",
    "--summary-only",
    "--package",
    name,
    "--locked",
  ];
}

// The arguments with which cargo writes the HTML report for the crates of `measured`.
// With `--package`, the report contains only their files, because the build of the
// coverage contains each skipped crate that a measured crate depends on.
export function htmlArgs(toolchain: string | undefined, measured: string[]): string[] {
  return [
    ...toolchainArgs(toolchain),
    "llvm-cov",
    "report",
    "--html",
    ...measured.flatMap((name) => ["--package", name]),
    "--locked",
  ];
}

// Returns the totals of the lines from the JSON summary `text` of a report.
export function lineCoverage(text: string): Lines {
  let report: unknown;
  try {
    report = JSON.parse(text);
  } catch {
    report = undefined;
  }
  const data =
    isRecord(report) && Array.isArray(report.data) ? (report.data[0] as unknown) : undefined;
  const lines = isRecord(data) && isRecord(data.totals) ? data.totals.lines : undefined;
  if (
    !isRecord(lines) ||
    typeof lines.count !== "number" ||
    typeof lines.covered !== "number" ||
    typeof lines.percent !== "number"
  ) {
    throw new Error("the report holds no line coverage");
  }
  return { count: lines.count, covered: lines.covered, percent: lines.percent };
}

// sokf-implements: six5536/rust:#rust-3_ac-1
// The line printed for the crate `name` from its line totals `lines`: its coverage
// with two decimals, or the note of a crate without lines to measure.
export function coverageLine(name: string, lines: Lines): string {
  if (lines.count === 0) {
    // The note lists the causes, because one of them, code that no test binary
    // contains, is a fault of the crate's configuration.
    return `${name}: no lines to measure: it holds no code that the coverage can count, such as a crate of types alone or a crate for another platform, or no test binary holds its code, which is a fault where its targets set test = false and no other crate's tests use it`;
  }
  return `${name}: ${lines.percent.toFixed(2)}% of ${String(lines.count)} lines`;
}

export interface Report {
  packages: Package[];
  cargo: Cargo;
  toolchain: string | undefined;
  log: (line: string) => void;
  error: (line: string) => void;
}

// sokf-implements: six5536/rust:#rust-3_ac-2
// sokf-implements: six5536/rust:#rust-3_ac-3
// Prints the coverage of each measured crate and writes the HTML report, and returns
// the exit code: 1 when a run of `cargo llvm-cov report` fails, or gives a summary
// without line coverage.
export function reportCoverage({ packages, cargo, toolchain, log, error }: Report): number {
  const measured = measuredCrates(packages);
  for (const name of skippedCrates(packages)) {
    log(`${name}: skipped, as its Cargo.toml sets skip = true in [package.metadata.coverage]`);
  }
  if (measured.length === 0) {
    log("no crate is left to measure, so no Rust test ran with coverage");
    return 0;
  }
  let failed = false;
  for (const name of measured) {
    const result = cargo(summaryArgs(toolchain, name), true);
    try {
      if (result.status !== 0) {
        throw new Error("cargo llvm-cov report failed");
      }
      log(coverageLine(name, lineCoverage(result.stdout)));
    } catch (cause) {
      error(`${name}: ${cause instanceof Error ? cause.message : String(cause)}`);
      failed = true;
    }
  }
  if (cargo(htmlArgs(toolchain, measured), false).status !== 0) {
    error("cargo llvm-cov report failed, so the HTML report wasn't written");
    failed = true;
  }
  return failed ? 1 : 0;
}

// Runs cargo in this process's terminal, and captures its standard output where
// `capture` is true.
function spawnCargo(args: string[], capture: boolean): ReturnType<Cargo> {
  const result = spawnSync("cargo", args, {
    encoding: "utf8",
    maxBuffer: 256 * 1024 * 1024,
    stdio: ["ignore", capture ? "pipe" : "inherit", "inherit"],
  });
  if (result.error !== undefined) {
    console.error(`cargo failed to start: ${result.error.message}`);
  }
  return { status: result.status, stdout: capture ? result.stdout : "" };
}

if (import.meta.main) {
  process.exitCode = reportCoverage({
    packages: workspacePackages("--locked"),
    cargo: spawnCargo,
    toolchain: process.env.RUST_NIGHTLY,
    log: console.log,
    error: console.error,
  });
}
