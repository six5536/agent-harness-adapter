// Tests the record of the times of a run: the line of the history, where the history is,
// which runs aren't recorded, and that a failure to record changes no result. Each run is
// a child process in a scratch project, because the record goes to the repository of the
// working folder. A stand-in for mise writes the reports, which come from mise 2026.11.4,
// for a passed, a failed, and an interrupted run.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { appendFileSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { release } from "node:os";
import { join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import { inScratchProject, type ScratchProject, taskStatuses } from "./task-times.fixtures.mts";
import { fingerprint, readHistory, t, thisMachine } from "./task-times.mts";

const passed = {
  version: 1,
  status: "passed",
  started_at: "2026-12-26T05:11:59.593112624Z",
  ended_at: "2026-12-26T05:12:00.709925818Z",
  duration_ms: 1116,
  tasks: [
    {
      name: "lint:check:ts",
      args: [],
      status: "passed",
      exit_code: 0,
      duration_ms: 1105,
      started_at: "2026-12-26T05:11:59.604083453Z",
      ended_at: "2026-12-26T05:12:00.709411323Z",
    },
    {
      name: "version:check",
      args: ["1.2.3"],
      status: "skipped",
      exit_code: null,
      duration_ms: 0,
      started_at: "2026-12-26T05:12:00.709500000Z",
      ended_at: "2026-12-26T05:12:00.709500000Z",
    },
  ],
};
const failed = {
  ...passed,
  status: "failed",
  tasks: [{ ...passed.tasks[0], status: "failed", exit_code: 3 }],
};
const interrupted = {
  ...passed,
  status: "cancelled",
  tasks: [
    { ...passed.tasks[0], status: "cancelled", exit_code: null },
    {
      name: "typecheck:ts",
      args: [],
      status: "not_run",
      exit_code: null,
      duration_ms: null,
      started_at: null,
      ended_at: null,
    },
  ],
};
// The statuses of the interrupted run's tasks in the history.
const cancelled = "lint:check:ts cancelled, typecheck:ts not_run";

const noShell = process.platform === "win32" && "native Windows runs no shell script";

const module = new URL("task-times.mts", import.meta.url).href;

// The arguments with which Node.js runs `command` through runTimed under the entry `test`,
// or under none, and prints the outcome.
function timed(command: string[], entry: "test" | "none" = "test"): string[] {
  const given = [JSON.stringify(command), entry === "none" ? "undefined" : JSON.stringify(entry)];
  return [
    "--input-type=module",
    "--eval",
    `import { runTimed } from ${JSON.stringify(module)};
    const { status, error } = await runTimed(${given[0]}, process.env, ${given[1]});
    console.log(JSON.stringify({ status, started: error === undefined }));`,
  ];
}

// The stand-in for a run of mise: it writes `report` to the file given by the variable
// for mise's report, where the variable is set, and exits with `status`.
function standIn(report: unknown, status = 0): string[] {
  const text = typeof report === "string" ? report : JSON.stringify(report);
  return [
    process.execPath,
    "--eval",
    `const file = process.env.MISE_TASK_REPORT_FILE;
    if (file !== undefined) require("node:fs").writeFileSync(file, ${JSON.stringify(text)});
    process.exit(${String(status)});`,
  ];
}

// Checks that the run printed the outcome, and one warning with `reason` where a reason is
// given, and that it left no temporary folder.
function assertOutcome(
  { temp }: ScratchProject,
  result: { stdout: string; stderr: string },
  outcome: { status: number | null; started: boolean },
  reason?: RegExp,
): void {
  assert.deepEqual(JSON.parse(result.stdout), outcome, result.stderr);
  if (reason === undefined) {
    assert.equal(result.stderr, "");
  } else {
    const [start = "", end = ""] = t("notRecorded", { reason: "\0" }).split("\0");
    assert.equal(result.stderr.split(start).length, 2, result.stderr);
    assert.ok(result.stderr.startsWith(start) && result.stderr.endsWith(`${end}\n`));
    assert.match(result.stderr, reason);
  }
  assert.deepEqual(readdirSync(temp), []);
}

test("a run appends one line with the time and the status of each task", () =>
  inScratchProject("", (project) => {
    const result = project.node(timed(standIn(passed)));
    assertOutcome(project, result, { status: 0, started: true });
    const machine = thisMachine();
    const folder = join(project.dir, ".git", "task-times");
    assert.deepEqual(readdirSync(folder), [`${fingerprint(machine)}.jsonl`]);
    const [run, ...others] = project.history();
    assert.deepEqual(others, []);
    const { versions, ...rest } = run;
    assert.deepEqual(rest, {
      started_at: passed.started_at,
      entry: "test",
      commit: project.git(["rev-parse", "HEAD"]).trim(),
      clean: true,
      machine,
      status: "passed",
      duration_ms: 1116,
      tasks: [
        { name: "lint:check:ts", status: "passed", exit_code: 0, duration_ms: 1105 },
        { name: "version:check 1.2.3", status: "skipped", exit_code: null, duration_ms: 0 },
      ],
    });
    assert.ok(typeof versions === "object" && versions !== null && "mise" in versions);
    const { mise, ...own } = versions;
    assert.match(String(mise), /^\d+\.\d+\.\d+$/u);
    assert.deepEqual(own, { kernel: release(), node: process.versions.node });
  }));

test("a failed and an interrupted run are recorded too, and keep their exit codes", () =>
  inScratchProject("", (project) => {
    const first = project.node(timed(standIn(failed, 3)));
    assertOutcome(project, first, { status: 3, started: true });
    const second = project.node(timed(standIn(interrupted, 130)));
    assertOutcome(project, second, { status: 130, started: true });
    assert.deepEqual(
      project.history().map((run) => [run.status, taskStatuses(run)]),
      [
        ["failed", "lint:check:ts failed"],
        ["cancelled", cancelled],
      ],
    );
  }));

test("a linked worktree and a subfolder add to the history of the clone", () =>
  inScratchProject("", (project) => {
    const worktree = join(project.dir, "..", "linked");
    project.git(["worktree", "add", "-q", "-b", "linked", worktree]);
    const sub = join(project.dir, "sub");
    mkdirSync(sub);
    for (const cwd of [project.dir, worktree, sub]) {
      const result = project.node(timed(standIn(passed)), {}, cwd);
      assertOutcome(project, result, { status: 0, started: true });
    }
    assert.equal(project.history().length, 3);
  }));

test("the line says whether the working tree had a change, and the commit where there is one", () =>
  inScratchProject("", (project) => {
    writeFileSync(join(project.dir, "new.txt"), "New.\n");
    project.node(timed(standIn(passed)));
    project.git(["switch", "-q", "--orphan", "empty"]);
    project.node(timed(standIn(passed)));
    const [first, second] = project.history();
    assert.equal(first.clean, false);
    assert.equal(first.commit, project.git(["rev-parse", "main"]).trim());
    assert.equal(second.commit, null);
  }));

test("a run records nothing where TASK_TIMES is off, or without an entry", () =>
  inScratchProject("", (project) => {
    const off = project.node(timed(standIn(passed, 3)), { TASK_TIMES: "off" });
    assertOutcome(project, off, { status: 3, started: true });
    const none = project.node(timed(standIn(passed), "none"));
    assertOutcome(project, none, { status: 0, started: true });
    assert.deepEqual(project.history(), []);
    project.node(timed(standIn(passed)), { TASK_TIMES: "on" });
    assert.equal(project.history().length, 1);
  }));

test("a failure to record prints one warning and keeps the exit code", () =>
  inScratchProject("", (project) => {
    const noReport = [process.execPath, "--eval", "process.exit(4)"];
    assertOutcome(project, project.node(timed(noReport)), { status: 4, started: true }, /ENOENT/u);
    for (const report of ["{", "null", { ...passed, tasks: [{}] }, { ...passed, status: 1 }]) {
      const result = project.node(timed(standIn(report, 5)));
      assertOutcome(project, result, { status: 5, started: true }, /./u);
    }
    // A file in the way of the folder of the history.
    writeFileSync(join(project.dir, ".git", "task-times"), "");
    const blocked = project.node(timed(standIn(passed)));
    assertOutcome(project, blocked, { status: 0, started: true }, /EEXIST|ENOTDIR/u);
  }));

test("a run outside a git repository, or without a temporary folder, warns and passes", () =>
  inScratchProject("", (project) => {
    const outside = project.node(timed(standIn(passed)), {}, join(project.dir, ".."));
    assertOutcome(project, outside, { status: 0, started: true }, /git rev-parse|git status/u);
    const missing = join(project.dir, "missing");
    const noFolder = project.node(timed(standIn(passed)), {
      TMPDIR: missing,
      TEMP: missing,
      TMP: missing,
    });
    assertOutcome(project, noFolder, { status: 0, started: true }, /mkdtemp/u);
    assert.deepEqual(project.history(), []);
  }));

test("a line has no version of mise where mise doesn't run", { skip: noShell }, () =>
  inScratchProject("", (project) => {
    const result = project.node(timed(standIn(passed)), project.shadow("mise", "exit 1"));
    assertOutcome(project, result, { status: 0, started: true });
    const [{ versions }] = project.history();
    assert.deepEqual(versions, { kernel: release(), mise: null, node: process.versions.node });
  }),
);

test("a run that ran no task, such as one with a broken mise.toml, records nothing", () =>
  inScratchProject("", (project) => {
    const none = { ...passed, status: "failed", tasks: [] };
    const result = project.node(timed(standIn(none, 1)));
    assertOutcome(project, result, { status: 1, started: true });
    assert.deepEqual(project.history(), []);
  }));

test("a command that doesn't start records nothing and prints no warning", () =>
  inScratchProject("", (project) => {
    // Node.js throws an error for an argument with a null character, and emits an event
    // for a program that doesn't exist.
    for (const command of [["no-such-program-of-task-times"], [process.execPath, "\0"]]) {
      const result = project.node(timed(command));
      assertOutcome(project, result, { status: null, started: false });
    }
    assert.deepEqual(project.history(), []);
  }));

test("the time of the command doesn't contain the time of the record", { skip: noShell }, () =>
  inScratchProject("", (project) => {
    // git runs at least twice after the command, for 0.2 s each time.
    const git = project.shadow("git", 'sleep 0.2\nPATH="$REAL_PATH" exec git "$@"');
    const result = project.node(
      [
        "--input-type=module",
        "--eval",
        `import { runTimed } from ${JSON.stringify(module)};
        const start = performance.now();
        const { seconds } = await runTimed(${JSON.stringify(standIn(passed))}, process.env, "test");
        console.log((performance.now() - start) / 1000 - seconds >= 0.4);`,
      ],
      git,
    );
    assert.equal(result.stdout, "true\n", result.stderr);
    assert.equal(project.history().length, 1);
  }),
);

test("a signal during the record ends the script after the record", { skip: noShell }, () =>
  inScratchProject("", (project) => {
    const git = project.shadow("git", 'kill -INT $PPID\nPATH="$REAL_PATH" exec git "$@"');
    const result = project.node(timed(standIn(passed)), git);
    assert.deepEqual([result.signal, result.stdout], ["SIGINT", ""], result.stderr);
    assert.equal(project.history().length, 1);
    assert.deepEqual(readdirSync(project.temp), []);
  }),
);

// Native Windows has no signal that a process can handle when another process sends it.
test(
  "a signal ends the script only after the run is recorded",
  { skip: process.platform === "win32" && "native Windows sends no signals" },
  async () => {
    for (const signal of ["SIGHUP", "SIGINT", "SIGTERM"] as const) {
      // oxlint-disable-next-line no-await-in-loop -- one scratch project at a time
      await inScratchProject("", async (project) => {
        // The stand-in for mise writes its report after a SIGINT, as mise does.
        const command = [
          process.execPath,
          "--eval",
          `process.on("SIGINT", () => {
            require("node:fs").writeFileSync(
              process.env.MISE_TASK_REPORT_FILE, ${JSON.stringify(JSON.stringify(interrupted))});
            setTimeout(() => process.exit(130), 100);
          });
          process.on("SIGTERM", () => {});
          // Ends by itself where a failed test leaves it running.
          setTimeout(() => {}, 20_000);
          console.log("ready");`,
        ];
        const child = spawn(process.execPath, timed(command), {
          cwd: project.dir,
          env: project.env,
          stdio: ["ignore", "pipe", "inherit"],
        });
        await once(child.stdout, "data");
        child.kill(signal);
        const ending: unknown[] = await once(child, "exit");
        assert.deepEqual(ending, [null, signal]);
        assert.deepEqual(taskStatuses(project.history()[0]), cancelled);
        assert.deepEqual(readdirSync(project.temp), []);
      });
    }
  },
);

test("the fingerprint changes with each value of the machine, and with nothing else", () => {
  const machine = { platform: "linux", arch: "arm64", cpu: "Example", cpus: 8, memory_gib: 16 };
  const others = [
    { ...machine, platform: "darwin" },
    { ...machine, arch: "x64" },
    { ...machine, cpu: "Another" },
    { ...machine, cpus: 4 },
    { ...machine, memory_gib: 32 },
  ];
  assert.equal(new Set([machine, ...others].map((each) => fingerprint(each))).size, 6);
  assert.equal(fingerprint({ ...machine }), fingerprint(machine));
  assert.match(fingerprint(machine), /^[0-9a-f]{12}$/u);
});

test("the history leaves out and counts each line that isn't the record of a run", () =>
  inScratchProject("", ({ dir }) => {
    const path = join(dir, "history.jsonl");
    assert.deepEqual(readHistory(path), { runs: [], broken: 0 });
    const run = {
      started_at: passed.started_at,
      status: "passed",
      duration_ms: 5,
      tasks: [],
      entry: "test",
    };
    appendFileSync(path, `${JSON.stringify(run)}\n{"started_at":"20\n`);
    appendFileSync(path, `${JSON.stringify({ ...run, entry: 1 })}\nnull\n${JSON.stringify(run)}\n`);
    assert.deepEqual(readHistory(path), { runs: [run, run], broken: 3 });
  }));
