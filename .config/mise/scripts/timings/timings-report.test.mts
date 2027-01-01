// Tests the report of the times on this machine: the trend of each entry and task, the
// layout of the table, and the script on the history of a scratch project.

import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { inScratchProject } from "./task-times.fixtures.mts";
import { fingerprint, type RecordedRun, thisMachine } from "./task-times.mts";
import { t, trends, trendTable } from "./timings-report.mts";

const script = join(import.meta.dirname, "timings-report.mts");

// A run of `entry` with one task for each time in `tasks`. Each task has the run's status.
function runOf(
  entry: string,
  duration: number,
  tasks: Record<string, number> = {},
  status = "passed",
): RecordedRun {
  return {
    started_at: "2026-12-26T05:11:59.593112624Z",
    entry,
    status,
    duration_ms: duration,
    tasks: Object.entries(tasks).map(([name, time]) => ({
      name,
      status,
      exit_code: status === "passed" ? 0 : 1,
      duration_ms: time,
    })),
  };
}

function ms(value: number): string {
  return t("milliseconds", { value });
}

function s(value: string): string {
  return t("seconds", { value });
}

function failedRun(time: string): string {
  return t("notPassed", { time, status: "failed" });
}

test("each entry and each of its tasks has its runs, its median, and its last run", () => {
  const [commit, tests, ...others] = trends([
    runOf("test", 100, { "test:fast:a": 10, "test:fast:b": 90 }),
    runOf("check (main)", 7),
    runOf("test", 300, { "test:fast:a": 30, "test:fast:b": 80 }),
    runOf("test", 200, { "test:fast:a": 20 }),
  ]);
  assert.deepEqual(others, []);
  assert.equal(commit.entry, "check (main)");
  assert.deepEqual(tests.trend, {
    runs: 3,
    median: 200,
    last: runOf("test", 200, { "test:fast:a": 20 }),
  });
  assert.deepEqual(
    tests.tasks.map(({ name, trend }) => [name, trend.runs, trend.median, trend.last.duration_ms]),
    [
      ["test:fast:b", 2, 85, 80],
      ["test:fast:a", 3, 20, 20],
    ],
  );
});

test("the median is that of the last 20 passed runs, and a failed run counts as a run", () => {
  const history = [
    ...Array.from({ length: 10 }, () => runOf("test", 1000)),
    ...Array.from({ length: 20 }, (_, index) => runOf("test", index + 1)),
    runOf("test", 5000, {}, "failed"),
  ];
  const [entry] = trends(history);
  assert.equal(entry.trend.runs, 31);
  assert.equal(entry.trend.median, 10.5);
  assert.equal(entry.trend.last.status, "failed");
});

test("a task that never passed is listed by the time of its last run", () => {
  const failed = runOf("test", 5, { b: 300 }, "failed");
  const [entry] = trends([runOf("test", 5, { a: 200, c: 400 }), failed]);
  assert.deepEqual(
    entry.tasks.map(({ name }) => name),
    ["c", "b", "a"],
  );
});

test("a run in which mise skipped or never started a task doesn't count for the task", () => {
  const skipped = runOf("test", 5);
  skipped.tasks = [
    { name: "a", status: "skipped", exit_code: null, duration_ms: 0 },
    { name: "a", status: "not_run", exit_code: null, duration_ms: null },
    { name: "b", status: "skipped", exit_code: null, duration_ms: 0 },
  ];
  const [entry] = trends([runOf("test", 5, { a: 4 }), skipped]);
  assert.deepEqual(
    entry.tasks.map(({ name, trend }) => [name, trend.runs, trend.last.duration_ms]),
    [["a", 1, 4]],
  );
});

test("the table gives each time with its unit, the change, and the status of a run that failed", () => {
  const history = [
    runOf("test", 2000, { a: 200, b: 100 }),
    runOf("test", 2000, { a: 200, b: 100 }),
    runOf("test", 3000, { a: 100, b: 100 }),
    runOf("test:slow", 60_000, { c: 0 }, "failed"),
  ];
  const cells = trendTable(trends(history)).map((line) => line.trim().split(/ {2,}/u));
  assert.deepEqual(cells, [
    [t("name"), t("runs"), t("median"), t("last"), t("change")],
    ["test", "3", s("2.0"), s("3.0"), t("percent", { value: "+50" })],
    ["a", "3", ms(200), ms(100), t("percent", { value: -50 })],
    ["b", "3", ms(100), ms(100), t("percent", { value: 0 })],
    ["test:slow", "1", t("none"), failedRun(s("60.0")), t("none")],
    ["c", "1", t("none"), failedRun(ms(0)), t("none")],
  ]);
  const widths = trendTable(trends(history)).map((line) => line.length);
  assert.equal(new Set(widths).size, 1);
});

// sokf-tests: six5536/project-core:#st-5
test("the script prints the history of this machine, and only of this one", () =>
  inScratchProject("", (project) => {
    const empty = project.node([script]);
    assert.equal(empty.stdout, `${t("noTimes")}\n`);
    assert.equal(empty.status, 0);
    const machine = thisMachine();
    const folder = join(project.dir, ".git", "task-times");
    const path = join(folder, `${fingerprint(machine)}.jsonl`);
    mkdirSync(folder);
    writeFileSync(path, `${JSON.stringify(runOf("test", 1500, { a: 20 }))}\nbroken\n`);
    writeFileSync(join(folder, "other.jsonl"), `${JSON.stringify(runOf("elsewhere", 1))}\n`);
    const result = project.node([script]);
    assert.equal(result.status, 0, result.stderr);
    const { memory_gib: memory, ...rest } = machine;
    assert.deepEqual(result.stdout.trimEnd().split("\n"), [
      t("machine", { ...rest, memory }),
      t("history", { path, since: "2026-12-26" }),
      t("broken", { count: 1 }),
      "",
      ...trendTable(trends([runOf("test", 1500, { a: 20 })])),
    ]);
  }));

test("the script exits with 2 for a wrong argument, and with 1 where it can't read the history", () =>
  inScratchProject("", (project) => {
    const help = project.node([script, "--help"]);
    assert.deepEqual([help.status, help.stdout], [0, `${t("usage")}\n`]);
    for (const args of [["--all"], ["test"]]) {
      const wrong = project.node([script, ...args]);
      assert.equal(wrong.status, 2);
      assert.ok(wrong.stderr.endsWith(`${t("usage")}\n`), wrong.stderr);
    }
    // A folder at the path of the history's file.
    const folder = join(project.dir, ".git", "task-times", `${fingerprint(thisMachine())}.jsonl`);
    mkdirSync(folder, { recursive: true });
    for (const cwd of [dirname(project.dir), project.dir]) {
      const failed = project.node([script], {}, cwd);
      assert.equal(failed.status, 1);
      assert.ok(failed.stderr.startsWith(t("failed", { reason: "" })), failed.stderr);
    }
  }));
