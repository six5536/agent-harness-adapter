// Tests how rust-coverage-report.mts builds cargo's arguments, reads each crate's
// summary, and reports, with stand-ins for cargo.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type { Package } from "./lib/cargo-metadata.mts";
import { inTempFolder, testEnv } from "./lib/test-env.mts";
import {
  type Cargo,
  coverageLine,
  htmlArgs,
  lineCoverage,
  reportCoverage,
  summaryArgs,
  t,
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
    assert.throws(() => lineCoverage(text), new Error(t("noLineCoverage")), text);
  }
});

test("a crate's line gives its coverage with two decimals, or the note of a crate without lines", () => {
  assert.equal(
    coverageLine("lib", { count: 300, covered: 200, percent: 66.666_666 }),
    t("coverage", { name: "lib", percent: "66.67", count: 300 }),
  );
  assert.equal(
    coverageLine("my-win", { count: 0, covered: 0, percent: 0 }),
    t("noLines", { name: "my-win" }),
  );
});

// The errors of cargo-llvm-cov 0.9.1, shortened, where no test binary contains coverage
// data, and where no test ran with coverage.
const noData = `error: failed to generate report: process didn't exit successfully: \`llvm-cov export\` (exit status: 1)
--- stderr
error: failed to load coverage: 'target/llvm-cov-target/debug/types': no coverage data found
error: could not load coverage information
`;
const noCounts =
  "error: failed to merge profile data: not found *.profraw files in /w/target/llvm-cov-target\n";

// Runs reportCoverage on the crates `packages` with a fake cargo. The fake answers the
// summary of each crate from `answers`, by the crate's name, and exits with `html` for
// the HTML report.
function run(
  packages: Package[],
  answers: Record<string, { status: number; stdout?: string; stderr?: string }> = {},
  html = 0,
) {
  const calls: string[][] = [];
  const out: string[] = [];
  const err: string[] = [];
  const cargo: Cargo = (args) => {
    calls.push(args);
    if (args.includes("--html")) {
      return { status: html, stdout: "", stderr: "" };
    }
    const answer = answers[args[args.indexOf("--package") + 1] ?? ""] ?? { status: 0 };
    return { status: answer.status, stdout: answer.stdout ?? "", stderr: answer.stderr ?? "" };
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

// sokf-tests: six5536/rust:#st-3
test("the report prints the coverage of each measured crate, whatever it is, and writes the HTML report", () => {
  const result = run([crate("lib"), crate("py", skip), crate("app")], {
    lib: { status: 0, stdout: summary(10, 10) },
    app: { status: 0, stdout: summary(10, 2) },
  });
  assert.equal(result.code, 0);
  assert.deepEqual(result.out, [
    t("skipped", { name: "py" }),
    t("coverage", { name: "lib", percent: "100.00", count: 10 }),
    t("coverage", { name: "app", percent: "20.00", count: 10 }),
  ]);
  assert.deepEqual(result.calls, [
    summaryArgs("nightly", "lib"),
    summaryArgs("nightly", "app"),
    htmlArgs("nightly", ["lib", "app"]),
  ]);
  assert.deepEqual(result.err, []);
});

test("no report is read where every crate is skipped, or where the workspace lists none", () => {
  const skipped = run([crate("py", skip)]);
  assert.equal(skipped.code, 0);
  assert.deepEqual(skipped.calls, []);
  assert.equal(skipped.out.at(-1), t("noCrate"));
  assert.deepEqual(run([]).calls, []);
});

test("where no test binary contains coverage data, each measured crate gets the note of a crate without lines, and the report passes without HTML", () => {
  const result = run([crate("types"), crate("py", skip), crate("ids")], {
    types: { status: 1, stderr: noData },
    ids: { status: 1, stderr: noData.replaceAll("\n", "\r\n") },
  });
  assert.equal(result.code, 0);
  assert.deepEqual(result.out, [
    t("skipped", { name: "py" }),
    t("noLines", { name: "types" }),
    t("noLines", { name: "ids" }),
    t("noHtml"),
  ]);
  assert.deepEqual(result.err, []);
  assert.deepEqual(result.calls, [summaryArgs("nightly", "types"), summaryArgs("nightly", "ids")]);
});

test("where no measured crate builds a test binary, each gets the note of a crate without lines, and cargo doesn't run", () => {
  const untested = { ...crate("types"), testable: false };
  const result = run([untested, { ...crate("py", skip), testable: true }]);
  assert.equal(result.code, 0);
  assert.deepEqual(result.out, [
    t("skipped", { name: "py" }),
    t("noLines", { name: "types" }),
    t("noHtml"),
  ]);
  assert.deepEqual(result.calls, []);
  const mixed = run([untested, { ...crate("lib"), testable: true }], {
    types: { status: 1, stderr: noCounts },
    lib: { status: 1, stderr: noCounts },
  });
  assert.equal(mixed.code, 1);
});

test("a run that left no counts fails the report, and cargo's own error is printed", () => {
  const result = run([crate("lib")], { lib: { status: 1, stderr: noCounts } }, 1);
  assert.equal(result.code, 1);
  assert.deepEqual(result.err, [
    noCounts.trimEnd(),
    t("crateFailed", { name: "lib", reason: t("reportFailed") }),
    t("htmlFailed"),
  ]);
});

test("a warning of cargo about a summary that it writes is printed", () => {
  const answer = { status: 0, stdout: summary(1, 1), stderr: "warning: 1 function mismatched\n" };
  const result = run([crate("lib")], { lib: answer });
  assert.equal(result.code, 0);
  assert.deepEqual(result.err, ["warning: 1 function mismatched"]);
});

// Runs the script with a stand-in for cargo that lists one crate with the target `target`,
// and fails every report with the error for missing coverage data, and returns its result.
function runScript(target: { test: boolean }) {
  const script = fileURLToPath(new URL("rust-coverage-report.mts", import.meta.url));
  const types = {
    name: "types",
    version: "0.1.0",
    manifest_path: "/w/Cargo.toml",
    targets: [target],
  };
  return inTempFolder((dir) => {
    const bin = join(dir, "bin");
    mkdirSync(bin);
    writeFileSync(join(dir, "metadata.json"), JSON.stringify({ packages: [types] }));
    writeFileSync(join(dir, "error.txt"), noData);
    writeFileSync(
      join(bin, "cargo"),
      '#!/bin/sh\necho "$@" >>calls.txt\nif [ "$1" = metadata ]; then cat metadata.json; else cat error.txt >&2; exit 1; fi\n',
      { mode: 0o755 },
    );
    const env = testEnv(dir);
    const { status, stdout, stderr } = spawnSync(process.execPath, [script], {
      cwd: dir,
      encoding: "utf8",
      env: { ...env, PATH: `${bin}${delimiter}${env.PATH}` },
    });
    const calls = readFileSync(join(dir, "calls.txt"), "utf8").trimEnd().split("\n");
    return { status, stdout, stderr, calls: calls.length };
  });
}

test(
  "the script passes where no test binary contains coverage data, and where cargo lists no target with tests",
  { skip: process.platform === "win32" && "native Windows runs no shell script" },
  () => {
    const stdout = `${t("noLines", { name: "types" })}\n${t("noHtml")}\n`;
    assert.deepEqual(runScript({ test: true }), { status: 0, stdout, stderr: "", calls: 2 });
    assert.deepEqual(runScript({ test: false }), { status: 0, stdout, stderr: "", calls: 1 });
  },
);

test("a summary that fails or can't be read fails the report and names the crate", () => {
  const result = run([crate("lib"), crate("app")], {
    lib: { status: 1 },
    app: { status: 0, stdout: "{}" },
  });
  assert.equal(result.code, 1);
  assert.deepEqual(result.err, [
    t("crateFailed", { name: "lib", reason: t("reportFailed") }),
    t("crateFailed", { name: "app", reason: t("noLineCoverage") }),
  ]);
});

test("a failed HTML report fails the report with a message", () => {
  const result = run([crate("lib")], { lib: { status: 0, stdout: summary(1, 1) } }, 101);
  assert.equal(result.code, 1);
  assert.deepEqual(result.err, [t("htmlFailed")]);
});
