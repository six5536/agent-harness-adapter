// Tests what run-tests.mts chooses: which tasks a tier runs, under which limit, and
// when the CI tier and the local tier are skipped.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import process from "node:process";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { testEnv } from "./lib/test-env.mts";
import { childEnv, inCoverage, parseOptions, reportTask, tierRun, tiersOf } from "./run-tests.mts";

const script = fileURLToPath(new URL("run-tests.mts", import.meta.url));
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

// sokf-tests: six5536/project-core:#tasks-1_ac-11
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
  assert.throws(() => parseOptions(["fast", "slow"]), /one tier at most, not fast and slow/u);
});

test("the doc tier runs its members without a limit of time", () => {
  assert.deepEqual(tierRun("doc", {}), { task: "test:doc:*" });
  assert.deepEqual(tierRun("doc", { CI: "true" }), { task: "test:doc:*" });
});

// sokf-tests: six5536/project-core:#tasks-1_ac-1
test("platform runs the fast, the slow, the doc, the CI, and the local tiers in that order, and any other tier itself", () => {
  assert.deepEqual(tiersOf("platform"), ["fast", "slow", "doc", "ci", "local"]);
  assert.deepEqual(tiersOf("slow"), ["slow"]);
  assert.deepEqual(tiersOf(), [undefined]);
});

// sokf-tests: six5536/project-core:#tasks-1_ac-12
test("a run with coverage reports through the tasks coverage:report:<name>", () => {
  assert.equal(reportTask, "coverage:report:*");
});

test("a run with coverage runs the fast and the slow tiers without their limits", () => {
  const env = { TEST_COVERAGE: "start" };
  assert.deepEqual(tierRun("fast", env), { task: "test:fast:*" });
  assert.deepEqual(tierRun("slow", env), { task: "test:slow:*" });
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
  assert.throws(
    () => tierRun("slow", { TEST_COVERAGE: "continue", TEST_SLOW_TOTAL_SECONDS: "soon" }),
    /TEST_SLOW_TOTAL_SECONDS must be a number of seconds/u,
  );
});

test("a run with coverage leaves the local tier under its limit", () => {
  assert.deepEqual(tierRun("local", { TEST_COVERAGE: "continue" }), {
    task: "test:local:*",
    limit: { variable: "TEST_LOCAL_TOTAL_SECONDS", seconds: 60 },
  });
});

test("no tier is the fast tier", () => {
  assert.deepEqual(tierRun(undefined, {}), tierRun("fast", {}));
});

test("the slow tier runs the slow members under the limit that the variable sets", () => {
  assert.deepEqual(tierRun("slow", { TEST_SLOW_TOTAL_SECONDS: "90" }), {
    task: "test:slow:*",
    limit: { variable: "TEST_SLOW_TOTAL_SECONDS", seconds: 90 },
  });
});

// sokf-tests: six5536/project-core:#tasks-1_ac-4
test("the CI tier runs its members without a limit where the variable CI is set", () => {
  assert.deepEqual(tierRun("ci", { CI: "true" }), { task: "test:ci:*" });
});

// sokf-tests: six5536/project-core:#tasks-1_ac-2
// sokf-tests: six5536/project-core:#tasks-1_ac-3
test("the CI tier is skipped with a message where the variable CI is unset", () => {
  const run = tierRun("ci", {});
  assert.ok("skipped" in run);
  assert.match(run.skipped, /skipped the CI tier/u);
  assert.match(run.skipped, /CI is unset, empty, false, or 0/u);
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

// sokf-tests: six5536/project-core:#tasks-1_ac-7
// sokf-tests: six5536/project-core:#tasks-1_ac-9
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

// sokf-tests: six5536/project-core:#tasks-1_ac-5
// sokf-tests: six5536/project-core:#tasks-1_ac-6
test("the local tier is skipped with a message where the variable CI is set", () => {
  for (const value of ["true", "1", "yes", "woodpecker"]) {
    const run = tierRun("local", { CI: value });
    assert.ok("skipped" in run, `CI=${value}`);
    assert.match(run.skipped, /test:local: skipped the local tier/u);
    assert.match(run.skipped, /CI is set/u);
  }
});

test("a local limit that isn't a number of seconds is an error that names the variable", () => {
  for (const ci of [undefined, "true"]) {
    assert.throws(
      () => tierRun("local", { CI: ci, TEST_LOCAL_TOTAL_SECONDS: "1m" }),
      /TEST_LOCAL_TOTAL_SECONDS must be a number of seconds, not "1m"/u,
      `CI=${ci}`,
    );
  }
});

test("an empty limit counts as unset", () => {
  assert.deepEqual(tierRun("fast", { TEST_FAST_TOTAL_SECONDS: "" }), tierRun("fast", {}));
});

// sokf-tests: six5536/project-core:#tasks-1_ac-10
test("a limit that isn't a number of seconds is an error that names the variable", () => {
  for (const value of [" ", "15s", "-1", "0x10", "1e9"]) {
    assert.throws(
      () => tierRun("slow", { TEST_SLOW_TOTAL_SECONDS: value }),
      /TEST_SLOW_TOTAL_SECONDS must be a number of seconds/u,
      `TEST_SLOW_TOTAL_SECONDS=${value}`,
    );
  }
});

test("the script prints the skip of the CI tier and passes without starting mise", () => {
  const result = runScript("ci", {});
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /skipped the CI tier/u);
});

test("the script starts mise for the CI tier where the variable CI is set", () => {
  const result = runScript("ci", { CI: "true" });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /mise run test:ci:\* didn't start/u);
});

test("the script prints the skip of the local tier in CI and passes without starting mise", () => {
  const result = runScript("local", { CI: "true" });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /skipped the local tier/u);
});

test("the script starts mise for the local tier where the variable CI is unset", () => {
  const result = runScript("local", {});
  assert.equal(result.status, 1);
  assert.match(result.stderr, /mise run test:local:\* didn't start/u);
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
  assert.match(result.stderr, /TEST_FAST_TOTAL_SECONDS must be a number of seconds, not "abc"/u);
});

test("the script stops at an unknown tier with the code of a usage error", () => {
  const result = runScript("smoke", {});
  assert.equal(result.status, 2);
  assert.match(
    result.stderr,
    /the tier must be fast, slow, doc, ci, local, or platform, not smoke/u,
  );
});

test("an unknown tier is an error", () => {
  assert.throws(() => tierRun("smoke", {}), /fast, slow, doc, ci, local, or platform, not smoke/u);
});
