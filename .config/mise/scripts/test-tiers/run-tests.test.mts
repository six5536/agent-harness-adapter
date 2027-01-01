// Tests what run-tests.mts chooses: which tasks a tier runs, under which limit, when the
// CI tier and the local tier are skipped, and which runs it records.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import process from "node:process";
import { after, test } from "node:test";
import { inScratchProject, taskStatuses } from "../timings/task-times.fixtures.mts";
import { testEnv } from "../lib/test-env.mts";
import {
  childEnv,
  inCoverage,
  parseOptions,
  reportTask,
  t,
  tierRun,
  tiersOf,
} from "./run-tests.mts";

const script = join(import.meta.dirname, "run-tests.mts");
// An empty folder in the scratch folder as the PATH and as the working directory, so
// that a run can't start mise. An empty PATH would make the search use the working
// directory instead.
const scratch = mkdtempSync(join(tmpdir(), "run-tests-"));
after(() => {
  rmSync(scratch, { recursive: true, force: true });
});
const empty = join(scratch, "empty");
mkdirSync(empty);

// Runs the script with the environment of a test and the variables `env`, where no mise
// can start.
function runScript(tier: string, env: Record<string, string>) {
  return spawnSync(process.execPath, [script, tier], {
    cwd: empty,
    encoding: "utf8",
    env: { ...testEnv(scratch), PATH: empty, ...env },
    timeout: 30_000,
  });
}

test("in CI the tests run nextest's CI profile, which reports every failure", () => {
  assert.equal(childEnv({ CI: "true" }).NEXTEST_PROFILE, "ci");
  assert.equal(childEnv({ CI: "1", NEXTEST_PROFILE: "mine" }).NEXTEST_PROFILE, "mine");
  for (const ci of [undefined, "", "false", "0"]) {
    assert.equal(childEnv({ CI: ci }).NEXTEST_PROFILE, undefined, `CI=${ci}`);
  }
  assert.equal(childEnv({ CI: "true", PATH: "/bin" }).PATH, "/bin");
});

test("the fast tier runs the fast members under their limit", () => {
  assert.deepEqual(tierRun("fast", {}), {
    task: "test:fast:*",
    limit: { variable: "TEST_FAST_TOTAL_SECONDS", seconds: 15 },
  });
});

test("the option --coverage stands before or after the tier, and one tier at most is given", () => {
  assert.deepEqual(parseOptions([]), { tier: undefined, coverage: false });
  assert.deepEqual(parseOptions(["slow"]), { tier: "slow", coverage: false });
  assert.deepEqual(parseOptions(["slow", "--coverage"]), { tier: "slow", coverage: true });
  assert.deepEqual(parseOptions(["--coverage", "platform"]), { tier: "platform", coverage: true });
  assert.deepEqual(parseOptions(["--coverage"]), { tier: undefined, coverage: true });
  assert.throws(() => parseOptions(["fast", "slow"]), {
    message: t("severalTiers", { tiers: `fast${t("tierJoiner")}slow` }),
  });
});

test("the doc tier runs its members without a limit of time", () => {
  assert.deepEqual(tierRun("doc", {}), { task: "test:doc:*" });
  assert.deepEqual(tierRun("doc", { CI: "true" }), { task: "test:doc:*" });
});

test("platform runs the fast, the slow, the doc, the CI, and the local tiers in that order, and any other tier itself", () => {
  assert.deepEqual(tiersOf("platform"), ["fast", "slow", "doc", "ci", "local"]);
  assert.deepEqual(tiersOf("slow"), ["slow"]);
  assert.deepEqual(tiersOf(), [undefined]);
});

test("a run with coverage reports through the tasks coverage:report:<name>", () => {
  assert.equal(reportTask, "coverage:report:*");
});

test("a run with coverage runs the fast, the slow, and the local tiers without their limits", () => {
  const env = { TEST_COVERAGE: "start" };
  assert.deepEqual(tierRun("fast", env), { task: "test:fast:*" });
  assert.deepEqual(tierRun("slow", env), { task: "test:slow:*" });
  assert.deepEqual(tierRun("local", env), { task: "test:local:*" });
  assert.equal(inCoverage(env), true);
  for (const unset of [{}, { TEST_COVERAGE: "" }]) {
    assert.equal(inCoverage(unset), false);
    assert.deepEqual(tierRun("fast", unset), {
      task: "test:fast:*",
      limit: { variable: "TEST_FAST_TOTAL_SECONDS", seconds: 15 },
    });
  }
});

test("a run with coverage still refuses a limit that isn't a number of seconds", () => {
  for (const [tier, variable] of [
    ["slow", "TEST_SLOW_TOTAL_SECONDS"],
    ["local", "TEST_LOCAL_TOTAL_SECONDS"],
  ] as const) {
    assert.throws(
      () => tierRun(tier, { TEST_COVERAGE: "continue", [variable]: "soon" }),
      { message: t("notSeconds", { variable, value: '"soon"' }) },
      tier,
    );
  }
});

test("without a tier, the script runs the fast tier", () => {
  assert.deepEqual(tierRun(undefined, {}), tierRun("fast", {}));
});

test("the slow tier runs the slow members under the limit that the variable sets", () => {
  assert.deepEqual(tierRun("slow", { TEST_SLOW_TOTAL_SECONDS: "90" }), {
    task: "test:slow:*",
    limit: { variable: "TEST_SLOW_TOTAL_SECONDS", seconds: 90 },
  });
});

test("the CI tier runs its members without a limit where the variable CI is set", () => {
  assert.deepEqual(tierRun("ci", { CI: "true" }), { task: "test:ci:*" });
});

test("the CI tier is skipped with a message where the variable CI is unset", () => {
  assert.deepEqual(tierRun("ci", {}), { skipped: t("ciSkipped") });
});

test("the CI tier is skipped where the variable CI is empty, false, or 0", () => {
  for (const value of ["", " ", "false", "FALSE", "0"]) {
    assert.ok("skipped" in tierRun("ci", { CI: value }), `CI=${value}`);
  }
});

test("the CI tier runs where the variable CI holds any other value", () => {
  for (const value of ["true", "1", "yes", "woodpecker"]) {
    assert.deepEqual(tierRun("ci", { CI: value }), { task: "test:ci:*" }, `CI=${value}`);
  }
});

test("the local tier runs the local members under their limit where the variable CI is unset", () => {
  for (const ci of [undefined, "", " ", "false", "FALSE", "0"]) {
    assert.deepEqual(
      tierRun("local", { CI: ci }),
      { task: "test:local:*", limit: { variable: "TEST_LOCAL_TOTAL_SECONDS", seconds: 60 } },
      `CI=${ci}`,
    );
  }
});

test("the local tier runs under the limit that the variable sets", () => {
  assert.deepEqual(tierRun("local", { TEST_LOCAL_TOTAL_SECONDS: "300" }), {
    task: "test:local:*",
    limit: { variable: "TEST_LOCAL_TOTAL_SECONDS", seconds: 300 },
  });
});

test("the local tier is skipped with a message where the variable CI is set", () => {
  for (const value of ["true", "1", "yes", "woodpecker"]) {
    assert.deepEqual(tierRun("local", { CI: value }), { skipped: t("localSkipped") }, value);
  }
});

test("a local limit that isn't a number of seconds is an error that names the variable", () => {
  for (const ci of [undefined, "true"]) {
    assert.throws(
      () => tierRun("local", { CI: ci, TEST_LOCAL_TOTAL_SECONDS: "1m" }),
      { message: t("notSeconds", { variable: "TEST_LOCAL_TOTAL_SECONDS", value: '"1m"' }) },
      `CI=${ci}`,
    );
  }
});

test("an empty limit counts as unset", () => {
  assert.deepEqual(tierRun("fast", { TEST_FAST_TOTAL_SECONDS: "" }), tierRun("fast", {}));
});

test("a limit that isn't a number of seconds is an error that names the variable", () => {
  for (const value of [" ", "15s", "-1", "0x10", "1e9"]) {
    assert.throws(
      () => tierRun("slow", { TEST_SLOW_TOTAL_SECONDS: value }),
      {
        message: t("notSeconds", {
          variable: "TEST_SLOW_TOTAL_SECONDS",
          value: JSON.stringify(value),
        }),
      },
      `TEST_SLOW_TOTAL_SECONDS=${value}`,
    );
  }
});

// sokf-tests: six5536/project-core:#st-46
test("the script prints the skip of the CI tier and passes without starting mise", () => {
  const result = runScript("ci", {});
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, `${t("ciSkipped")}\n`);
});

test("the script starts mise for the CI tier where the variable CI is set", () => {
  const result = runScript("ci", { CI: "true" });
  assert.equal(result.status, 1);
  const message = t("noStart", { task: "test:ci:*", reason: "" });
  assert.ok(result.stderr.includes(message), result.stderr);
});

// sokf-tests: six5536/project-core:#st-46
test("the script prints the skip of the local tier in CI and passes without starting mise", () => {
  const result = runScript("local", { CI: "true" });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, `${t("localSkipped")}\n`);
});

test("the script starts mise for the local tier where the variable CI is unset", () => {
  const result = runScript("local", {});
  assert.equal(result.status, 1);
  const message = t("noStart", { task: "test:local:*", reason: "" });
  assert.ok(result.stderr.includes(message), result.stderr);
});

test("a decimal limit with blanks around it is a number of seconds", () => {
  assert.deepEqual(tierRun("fast", { TEST_FAST_TOTAL_SECONDS: " 2.5 " }), {
    task: "test:fast:*",
    limit: { variable: "TEST_FAST_TOTAL_SECONDS", seconds: 2.5 },
  });
});

test("the script stops at a bad limit with a message that names the variable", () => {
  const result = runScript("fast", { TEST_FAST_TOTAL_SECONDS: "abc" });
  assert.equal(result.status, 2);
  const reason = t("notSeconds", { variable: "TEST_FAST_TOTAL_SECONDS", value: '"abc"' });
  assert.equal(result.stderr, `${t("failed", { reason })}\n`);
});

test("the script stops at an unknown tier with the code of a usage error", () => {
  const result = runScript("smoke", {});
  assert.equal(result.status, 2);
  const reason = t("unknownTier", { tier: "smoke" });
  assert.equal(result.stderr, `${t("failed", { reason })}\n`);
});

test("an unknown tier is an error", () => {
  assert.throws(() => tierRun("smoke", {}), { message: t("unknownTier", { tier: "smoke" }) });
});

const tierTasks = `
[tasks."test:fast:a"]
run = "echo a"
[tasks."test:slow:b"]
run = "exit 3"
[tasks."test:doc:c"]
run = "echo c"
[tasks."coverage:report:d"]
run = "echo d"
`;

// The task of the tests prints TEST_COVERAGE, which tells it to measure its coverage.
const coverageTasks = `
[tasks."test:fast:a"]
run = '"${process.execPath}" -p process.env.TEST_COVERAGE'
[tasks."coverage:report:b"]
run = "echo reported"
`;

// sokf-tests: six5536/project-core:#st-47
test("with --coverage, the tests run with their coverage measured, and the reports run after them", () =>
  inScratchProject(coverageTasks, (project) => {
    const measured = project.node([script, "--coverage"]);
    assert.equal(measured.status, 0, measured.stderr);
    assert.match(measured.stdout, /start[^]*reported/u);
    const plain = project.node([script]);
    assert.equal(plain.status, 0, plain.stderr);
    assert.doesNotMatch(plain.stdout, /start|reported/u);
  }));

test("the local tier warns past its limit, but not with --coverage", () =>
  inScratchProject('[tasks."test:local:a"]\nrun = "echo a"\n', (project) => {
    const env = { TEST_LOCAL_TOTAL_SECONDS: "0" };
    const plain = project.node([script, "local"], env);
    assert.equal(plain.status, 0, plain.stderr);
    assert.match(plain.stderr, /over the limit of 0 s in TEST_LOCAL_TOTAL_SECONDS/u);
    const measured = project.node([script, "local", "--coverage"], env);
    assert.doesNotMatch(measured.stderr, /over the limit/u);
    assert.match(measured.stdout, /^a$/mu);
  }));

test("each tier is recorded under the name of its task", () =>
  inScratchProject(tierTasks, (project) => {
    assert.equal(project.node([script]).status, 0);
    assert.equal(project.node([script, "slow"]).status, 3);
    assert.equal(project.node([script, "doc"]).status, 0);
    assert.deepEqual(
      project.history().map((run) => [run.entry, run.status, taskStatuses(run)]),
      [
        ["test", "passed", "test:fast:a passed"],
        ["test:slow", "failed", "test:slow:b failed"],
        ["test:doc", "passed", "test:doc:c passed"],
      ],
    );
  }));

test("a run in CI and a run with coverage record nothing", () =>
  inScratchProject(tierTasks, (project) => {
    assert.equal(project.node([script, "fast"], { CI: "true" }).status, 0);
    assert.equal(project.node([script, "fast", "--coverage"]).status, 0);
    assert.equal(project.node([script, "doc", "--coverage"]).status, 0);
    assert.deepEqual(project.history(), []);
  }));

test("a failed tier is recorded with the tasks that it didn't start", () =>
  inScratchProject(
    `[settings]\njobs = 1\n${["a", "b"]
      .map((name) => `[tasks."test:fast:${name}"]\nrun = "exit 3"\n`)
      .join("")}`,
    (project) => {
      const result = project.node([script]);
      assert.equal(result.status, 3);
      assert.doesNotMatch(result.stderr, /TASK_TIMES/u);
      const statuses = taskStatuses(project.history()[0]);
      assert.match(statuses, /failed/u);
      assert.match(statuses, /not_run/u);
    },
  ));
