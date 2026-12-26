// Tests how rust-coverage-report.mts builds cargo's arguments, reads each crate's
// summary, and reports, without running cargo.

import assert from "node:assert/strict";
import { test } from "node:test";
import type { Package } from "./lib/cargo-metadata.mts";
import {
  type Cargo,
  coverageLine,
  htmlArgs,
  lineCoverage,
  reportCoverage,
  summaryArgs,
} from "./rust-coverage-report.mts";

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

// The JSON printed by `cargo llvm-cov report --json --summary-only` for a crate with
// `count` lines, of which the tests ran `covered`.
function summary(count: number, covered: number): string {
  const percent = count === 0 ? 0 : (covered / count) * 100;
  return JSON.stringify({ data: [{ totals: { lines: { count, covered, percent } } }] });
}

test("each summary covers the files of one crate, and refuses a stale Cargo.lock", () => {
  assert.deepEqual(summaryArgs("nightly-2026-11-05", "my-core"), [
    "+nightly-2026-11-05",
    "llvm-cov",
    "report",
    "--json",
    "--summary-only",
    "--package",
    "my-core",
    "--locked",
  ]);
});

test("the HTML report covers the files of the measured crates", () => {
  assert.deepEqual(htmlArgs(undefined, ["lib", "app"]), [
    "llvm-cov",
    "report",
    "--html",
    "--package",
    "lib",
    "--package",
    "app",
    "--locked",
  ]);
});

test("the line coverage comes from the totals of the summary", () => {
  assert.deepEqual(lineCoverage(summary(200, 150)), { count: 200, covered: 150, percent: 75 });
});

test("a summary without the totals of its lines is refused", () => {
  for (const text of ["", "{}", '{"data": [{"totals": {}}]}']) {
    assert.throws(() => lineCoverage(text), /holds no line coverage/u, text);
  }
});

// sokf-tests: six5536/rust:#rust-3_ac-1
test("a crate's line gives its coverage with two decimals, or the note of a crate without lines", () => {
  assert.equal(
    coverageLine("lib", { count: 300, covered: 200, percent: 66.666_666 }),
    "lib: 66.67% of 300 lines",
  );
  assert.match(
    coverageLine("my-win", { count: 0, covered: 0, percent: 0 }),
    /^my-win: no lines to measure: /u,
  );
});

// Runs reportCoverage on the crates `packages` with a fake cargo. The fake answers the
// summary of each crate from `answers`, by the crate's name, and exits with `html` for
// the HTML report.
function run(
  packages: Package[],
  answers: Record<string, { status: number; stdout?: string }> = {},
  html = 0,
) {
  const calls: string[][] = [];
  const out: string[] = [];
  const err: string[] = [];
  const cargo: Cargo = (args) => {
    calls.push(args);
    if (args.includes("--html")) {
      return { status: html, stdout: "" };
    }
    const answer = answers[args[args.indexOf("--package") + 1] ?? ""] ?? { status: 0 };
    return { status: answer.status, stdout: answer.stdout ?? "" };
  };
  const code = reportCoverage({
    packages,
    cargo,
    toolchain: "nightly",
    log: (line) => {
      out.push(line);
    },
    error: (line) => {
      err.push(line);
    },
  });
  return { code, calls, out, err };
}

// sokf-tests: six5536/rust:#rust-3_ac-2
test("the report prints the coverage of each measured crate, whatever it is, and writes the HTML report", () => {
  const result = run([crate("lib"), crate("py", skip), crate("app")], {
    lib: { status: 0, stdout: summary(10, 10) },
    app: { status: 0, stdout: summary(10, 2) },
  });
  assert.equal(result.code, 0);
  assert.deepEqual(result.out, [
    "py: skipped, as its Cargo.toml sets skip = true in [package.metadata.coverage]",
    "lib: 100.00% of 10 lines",
    "app: 20.00% of 10 lines",
  ]);
  assert.deepEqual(result.calls, [
    summaryArgs("nightly", "lib"),
    summaryArgs("nightly", "app"),
    htmlArgs("nightly", ["lib", "app"]),
  ]);
  assert.deepEqual(result.err, []);
});

// sokf-tests: six5536/rust:#rust-3_ac-3
test("no report is read where every crate is skipped, or where the workspace lists none", () => {
  const skipped = run([crate("py", skip)]);
  assert.equal(skipped.code, 0);
  assert.deepEqual(skipped.calls, []);
  assert.equal(
    skipped.out.at(-1),
    "no crate is left to measure, so no Rust test ran with coverage",
  );
  assert.deepEqual(run([]).calls, []);
});

test("a summary that fails or can't be read fails the report and names the crate", () => {
  const result = run([crate("lib"), crate("app")], {
    lib: { status: 1 },
    app: { status: 0, stdout: "{}" },
  });
  assert.equal(result.code, 1);
  assert.deepEqual(result.err, [
    "lib: cargo llvm-cov report failed",
    "app: the report holds no line coverage",
  ]);
});

test("a failed HTML report fails the report with a message", () => {
  const result = run([crate("lib")], { lib: { status: 0, stdout: summary(1, 1) } }, 101);
  assert.equal(result.code, 1);
  assert.deepEqual(result.err, ["cargo llvm-cov report failed, so the HTML report wasn't written"]);
});
