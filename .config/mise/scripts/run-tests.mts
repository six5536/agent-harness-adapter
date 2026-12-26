// Runs the fast tests, the slow tests when given `slow`, the tests of the
// documentation's examples when given `doc`, the tests that only CI can run when given
// `ci`, the tests that only a developer's machine runs when given `local`, or each of
// those tiers in that order when given `platform`. It warns if the fast, the slow, or
// the local tests take longer than their limit. Outside CI, it skips the CI tier and
// says so, because a test of that tier can change the settings of the machine that it
// runs on. In CI, it skips the local tier and says so, because a
// test of that tier, such as a measure of scale, would add its run time on every CI
// platform. In CI, it runs the tests with nextest's profile `ci`, which the Rust
// pack's `.config/nextest.toml` sets to report every failure rather than stop at the
// first.
//
// With --coverage, the same tests run with their coverage measured. The script sets
// TEST_COVERAGE for the test tasks, to `start` in the first tier that runs and to
// `continue` in each later one, so that the task of a language that measures coverage
// runs its tests on a build that counts lines, and clears the counts only in the
// first tier.
// Every other test task runs as it does without the option. After the tests pass, the
// script runs each task coverage:report:<name>, which reports what the tests covered.
// A run with coverage builds its tests first, so no time limit applies to it. The
// doc tier runs without coverage, and says so, because the tools that measure a
// language's tests don't measure the examples of its documentation.
//
// Usage: run-tests.mts [fast|slow|doc|ci|local|platform] [--coverage]

import { spawnSync } from "node:child_process";
import process from "node:process";

export type TierRun =
  | { task: string; limit?: { variable: string; seconds: number } }
  | { skipped: string };

type Env = Record<string, string | undefined>;

// The run of a tier with its time limit from `variable`, or else `seconds`. An empty
// limit counts as unset. Any other value that isn't a decimal number of seconds is an
// error, because Number would read a blank value as 0, which warns on every run, a
// word as NaN, which no time exceeds, and 0x10 or 1e9 as numbers.
// sokf-implements: six5536/project-core:#tasks-1_ac-10
function limited(task: string, variable: string, seconds: number, env: Env): TierRun {
  const text = env[variable] ?? "";
  if (text !== "" && !/^\s*\d+(?:\.\d+)?\s*$/u.test(text)) {
    throw new RangeError(`${variable} must be a number of seconds, not ${JSON.stringify(text)}`);
  }
  return { task, limit: { variable, seconds: text === "" ? seconds : Number(text) } };
}

// A CI system, such as GitHub Actions, sets CI, and a developer's shell doesn't. An
// empty value, false, or 0 counts as unset, because a developer sets CI=false to turn
// off a tool's CI mode.
export function inCi(env: Env): boolean {
  return !["", "false", "0"].includes((env.CI ?? "").trim().toLowerCase());
}

// The environment of the test tasks, made from `env`. In CI, it sets nextest's profile
// `ci`, unless the variable NEXTEST_PROFILE sets another, because a CI run costs a run
// on every platform, and each failure hidden by the first failure costs another run.
// sokf-implements: six5536/project-core:#tasks-1_ac-11
export function childEnv(env: Env): Env {
  if (!inCi(env) || env.NEXTEST_PROFILE !== undefined) {
    return { ...env };
  }
  return { ...env, NEXTEST_PROFILE: "ci" };
}

// A run with --coverage sets TEST_COVERAGE, and an empty value counts as unset.
export function inCoverage(env: Env): boolean {
  return (env.TEST_COVERAGE ?? "") !== "";
}

// The run of a tier with a time limit, which a run with coverage ignores. The limit is
// read first, so that a bad one fails with coverage too.
function measured(task: string, variable: string, seconds: number, env: Env): TierRun {
  const run = limited(task, variable, seconds, env);
  return inCoverage(env) ? { task } : run;
}

// The pattern of the members of the doc tier.
const docTask = "test:doc:*";

// What the tier `tier` runs in the environment `env`: the pattern of the tier's
// members, which mise runs together, or the message of a skipped tier.
export function tierRun(tier: string | undefined, env: Env): TierRun {
  switch (tier ?? "fast") {
    case "fast":
      return measured("test:fast:*", "TEST_FAST_TOTAL_SECONDS", 15, env);
    case "slow":
      return measured("test:slow:*", "TEST_SLOW_TOTAL_SECONDS", 60, env);
    case "doc":
      return { task: docTask };
    // sokf-implements: six5536/project-core:#tasks-1_ac-2
    // sokf-implements: six5536/project-core:#tasks-1_ac-3
    // sokf-implements: six5536/project-core:#tasks-1_ac-4
    case "ci":
      if (!inCi(env)) {
        return {
          skipped:
            "test:ci: skipped the CI tier, because the variable CI is unset, empty, false, or 0; CI runs it.",
        };
      }
      return { task: "test:ci:*" };
    // sokf-implements: six5536/project-core:#tasks-1_ac-5
    // sokf-implements: six5536/project-core:#tasks-1_ac-6
    // sokf-implements: six5536/project-core:#tasks-1_ac-7
    // sokf-implements: six5536/project-core:#tasks-1_ac-9
    case "local": {
      // The limit is read first, so that a bad one fails in CI too.
      const run = limited("test:local:*", "TEST_LOCAL_TOTAL_SECONDS", 60, env);
      if (inCi(env)) {
        return {
          skipped:
            "test:local: skipped the local tier, because the variable CI is set; a developer's machine runs it.",
        };
      }
      return run;
    }
    default:
      throw new RangeError(`the tier must be fast, slow, doc, ci, local, or platform, not ${tier}`);
  }
}

export interface Options {
  tier: string | undefined;
  coverage: boolean;
}

// The tier and the option given in the arguments `args`.
export function parseOptions(args: string[]): Options {
  const tiers = args.filter((arg) => arg !== "--coverage");
  if (tiers.length > 1) {
    throw new RangeError(`one tier at most, not ${tiers.join(" and ")}`);
  }
  return { tier: tiers.at(0), coverage: tiers.length < args.length };
}

// The tiers that the tier `tier` runs, in their order.
// sokf-implements: six5536/project-core:#tasks-1_ac-1
export function tiersOf(tier?: string): (string | undefined)[] {
  return tier === "platform" ? ["fast", "slow", "doc", "ci", "local"] : [tier];
}

// The pattern of the tasks that report the coverage after the tests of a run with
// --coverage. The reports set no minimum of coverage, so no run fails for the coverage
// that it measures.
// sokf-implements: six5536/project-core:#tasks-1_ac-13
export const reportTask = "coverage:report:*";

// Runs the task `task` in the environment `env`, and returns its exit code.
function runTask(task: string, env: Env): number {
  const result = spawnSync("mise", ["run", "-q", task], { env, stdio: "inherit" });
  if (result.error !== undefined) {
    console.error(`run-tests: mise run ${task} didn't start: ${result.error.message}`);
    return 1;
  }
  return result.status ?? 1;
}

function main(): number {
  let runs: TierRun[];
  let coverage: boolean;
  const env = childEnv(process.env);
  // The environment of the doc tier, which runs without coverage.
  const plain = { ...env };
  delete plain.TEST_COVERAGE;
  try {
    const options = parseOptions(process.argv.slice(2));
    coverage = options.coverage;
    if (coverage) {
      // sokf-implements: six5536/project-core:#tasks-1_ac-12
      env.TEST_COVERAGE = "start";
    } else {
      delete env.TEST_COVERAGE;
    }
    runs = tiersOf(options.tier).map((tier) => tierRun(tier, tier === "doc" ? plain : env));
  } catch (error) {
    console.error(`run-tests: ${error instanceof Error ? error.message : String(error)}`);
    return 2;
  }
  // Whether a tier ran with its coverage measured, so that a report has counts to read.
  let counted = false;
  for (const run of runs) {
    if ("skipped" in run) {
      console.log(run.skipped);
      continue;
    }
    const measures = coverage && run.task !== docTask;
    if (coverage && !measures) {
      console.log("test:doc: the doc tier runs without coverage.");
    }
    const start = performance.now();
    const status = runTask(run.task, measures || !coverage ? env : plain);
    const seconds = (performance.now() - start) / 1000;
    // sokf-implements: six5536/project-core:#tasks-1_ac-8
    if (run.limit !== undefined && seconds > run.limit.seconds) {
      console.warn(
        `Warning: ${run.task} took ${seconds.toFixed(1)}s, over the limit of ${run.limit.seconds}s in ${run.limit.variable}.`,
      );
    }
    if (status !== 0) {
      return status;
    }
    if (measures) {
      env.TEST_COVERAGE = "continue";
      counted = true;
    }
  }
  return counted ? runTask(reportTask, env) : 0;
}

// exitCode, not exit, so that a message to a pipe is written in full first.
if (import.meta.main) {
  process.exitCode = main();
}
