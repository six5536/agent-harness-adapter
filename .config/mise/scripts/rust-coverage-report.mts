// Reports the coverage of the Rust tests measured by a run with --coverage, such as
// `mise run test --coverage`, from the counts left by rust-tests.mts in cargo's build
// output. It prints the line coverage of each crate of the workspace, counted over the
// crate's own lines alone, and writes the HTML report, unless no test binary contains code
// to measure. A crate without lines to measure, such as a crate only for Windows in a run
// on Linux, gets a note. A crate that sets `[package.metadata.coverage] skip = true` in its
// Cargo.toml isn't measured. The report sets no minimum coverage, because the coverage shows which code
// the tests run, and no percentage is a goal.
//
// Usage: rust-coverage-report.mts

import { spawnSync } from "node:child_process";
import process from "node:process";
import { isRecord, type Package, workspacePackages } from "./lib/cargo-metadata.mts";
import { catalogue } from "./lib/catalogue.mts";
import { measuredCrates, skippedCrates, toolchainArgs } from "./rust-tests.mts";

export const t = catalogue({
  coverage: "{{name}}: {{percent}}% of {{count}} lines",
  // The message lists the causes, because one of them, code that no test binary contains,
  // can be a fault of the crate's configuration.
  noLines:
    "{{name}}: no lines to measure. Either the crate contains no code that the coverage can count, as in a crate with only types or a crate for another platform, or no test binary contains the crate's code. The second cause is a fault if the crate's targets set test = false and no other crate's tests use the crate.",
  skipped:
    "{{name}}: skipped, because its Cargo.toml sets skip = true in [package.metadata.coverage]",
  noCrate: "no crate is left to measure, so no Rust test ran with coverage",
  noHtml: "no HTML report was written, because no test binary contains code to measure",
  crateFailed: "{{name}}: {{reason}}",
  noLineCoverage: "the report contains no line coverage",
  reportFailed: "cargo llvm-cov report failed",
  htmlFailed: "cargo llvm-cov report failed, so the HTML report wasn't written",
  cargoNotStarted: "cargo failed to start: {{reason}}",
});

export interface Lines {
  count: number;
  covered: number;
  percent: number;
}

export interface Result {
  status: number | null;
  stdout: string;
  stderr: string;
}

// Runs cargo with `args`, and returns its exit status and, where `capture` is true,
// its output and its errors, which otherwise go to the terminal.
export type Cargo = (args: string[], capture: boolean) => Result;

// The arguments with which cargo prints the summary of the crate `name` as JSON. With
// `--package`, the summary counts only the crate's own files, with the lines run by the
// tests of every crate, and leaves out the files of a crate nested in its folder.
// Rejected: --ignore-filename-regex with the folders of the other crates, because it also
// leaves out the crates nested in those folders.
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
    throw new Error(t("noLineCoverage"));
  }
  return { count: lines.count, covered: lines.covered, percent: lines.percent };
}

// Returns whether the report `result` failed because no test binary contains coverage data.
// The compiler writes such data for each function in a binary, including each test, so no
// test ran. If the tests ran without the instrumentation, they left no counts, and
// cargo-llvm-cov fails with another error, `not found *.profraw files`.
function lacksCoverageData(result: Result): boolean {
  return result.status !== 0 && /: no coverage data found\r?$/mu.test(result.stderr);
}

// The line printed for the crate `name` from its line totals `lines`: its coverage
// with two decimals, or the note of a crate without lines to measure.
export function coverageLine(name: string, lines: Lines): string {
  if (lines.count === 0) {
    return t("noLines", { name });
  }
  return t("coverage", { name, percent: lines.percent.toFixed(2), count: lines.count });
}

export interface Report {
  packages: Package[];
  cargo: Cargo;
  toolchain: string | undefined;
  log: (line: string) => void;
  error: (line: string) => void;
}

// Prints the coverage of each measured crate and writes the HTML report, and returns
// the exit code: 1 when a run of `cargo llvm-cov report` fails, or gives a summary
// without line coverage. Where no measured crate builds a test binary, cargo-llvm-cov fails
// as it does where the counts are missing, so the function then doesn't run it.
export function reportCoverage({ packages, cargo, toolchain, log, error }: Report): number {
  const measured = measuredCrates(packages);
  for (const name of skippedCrates(packages)) {
    log(t("skipped", { name }));
  }
  if (measured.length === 0) {
    log(t("noCrate"));
    return 0;
  }
  const hasBinary = packages.some((p) => measured.includes(p.name) && p.testable !== false);
  let failed = false;
  let withoutData = 0;
  for (const name of measured) {
    const result = hasBinary ? cargo(summaryArgs(toolchain, name), true) : undefined;
    if (result === undefined || lacksCoverageData(result)) {
      log(t("noLines", { name }));
      withoutData += 1;
      continue;
    }
    const messages = result.stderr.trimEnd();
    if (messages !== "") {
      error(messages);
    }
    try {
      if (result.status !== 0) {
        throw new Error(t("reportFailed"));
      }
      log(coverageLine(name, lineCoverage(result.stdout)));
    } catch (cause) {
      const reason = cause instanceof Error ? cause.message : String(cause);
      error(t("crateFailed", { name, reason }));
      failed = true;
    }
  }
  if (withoutData === measured.length) {
    log(t("noHtml"));
  } else if (cargo(htmlArgs(toolchain, measured), false).status !== 0) {
    error(t("htmlFailed"));
    failed = true;
  }
  return failed ? 1 : 0;
}

// Runs cargo in this process's terminal, and captures its output and its errors where
// `capture` is true.
function spawnCargo(args: string[], capture: boolean): Result {
  const output = capture ? "pipe" : "inherit";
  const result = spawnSync("cargo", args, {
    encoding: "utf8",
    maxBuffer: 256 * 1024 * 1024,
    stdio: ["ignore", output, output],
  });
  if (result.error !== undefined) {
    console.error(t("cargoNotStarted", { reason: result.error.message }));
  }
  // Node.js gives null for a stream that it didn't capture, such as that of a cargo that
  // didn't start.
  const { status, stdout, stderr } = result as { [K in keyof Result]: Result[K] | null };
  return { status, stdout: stdout ?? "", stderr: stderr ?? "" };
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
