// Runs the tests of one tier, the fast one by default, or of every tier.
//
// Usage: run-tests.mts [fast|slow|doc|ci|local|platform] [--coverage]
//
//   platform    every tier, in the order fast, slow, doc, ci, local
//   --coverage  measure the coverage of the tests, and report it after they pass
//
// - The CI tier runs only in CI, because its tests can change the settings of the machine.
// - The local tier runs only outside CI, because a test such as a measure of scale would add
//   its time to the run on every CI platform.
// - The doc tier never measures coverage, because the tools that measure a language's tests
//   don't measure the examples of its documentation.
// - The fast, the slow, and the local tiers each have a time limit, and a tier that takes
//   longer prints a warning. A run with coverage has no time limits, because measuring the
//   coverage makes the tests slower.
// - Only a person asks for coverage: no CI job, no release check, and no agent gives the
//   option.
//
// A test task finds TEST_COVERAGE set where the coverage is measured: to `start` in the first
// tier, where the task clears the counts of earlier runs, and to `continue` in later tiers.

import process from "node:process";
import { catalogue } from "../lib/catalogue.mts";
import { runTimed } from "../timings/task-times.mts";

export const t = catalogue({
  failed: "run-tests: {{reason}}",
  notSeconds: "{{variable}} must be a number of seconds, not {{value}}",
  ciSkipped:
    "test:ci: skipped the CI tier, because the variable CI is unset, empty, false, or 0. CI runs it.",
  localSkipped:
    "test:local: skipped the local tier, because the variable CI is set. A developer's machine runs it.",
  unknownTier: "the tier must be fast, slow, doc, ci, local, or platform, not {{tier}}",
  severalTiers: "give one tier at most, not {{tiers}}",
  tierJoiner: " and ",
  noStart: "run-tests: mise run {{task}} didn't start: {{reason}}",
  docWithoutCoverage: "test:doc: the doc tier runs without coverage.",
  overLimit: "Warning: {{task}} took {{seconds}} s, over the limit of {{limit}} s in {{variable}}.",
});

export type TierRun =
  | { task: string; limit?: { variable: string; seconds: number } }
  | { skipped: string };

type Env = Record<string, string | undefined>;

// The run of a tier with its time limit from `variable`, or else `seconds`, or without
// a limit in a run with coverage. An empty limit counts as unset. Any other value that
// isn't a decimal number of seconds is an error, with coverage too, because Number would
// read a blank value as 0, which warns on every run, a word as NaN, which no time
// exceeds, and 0x10 or 1e9 as numbers.
function limited(task: string, variable: string, seconds: number, env: Env): TierRun {
  const text = env[variable] ?? "";
  if (text !== "" && !/^\s*\d+(?:\.\d+)?\s*$/u.test(text)) {
    throw new RangeError(t("notSeconds", { variable, value: JSON.stringify(text) }));
  }
  if (inCoverage(env)) {
    return { task };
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

// The pattern of the members of the doc tier.
const docTask = "test:doc:*";

// What the tier `tier` runs in the environment `env`: the pattern of the tier's
// members, which mise runs together, or the message of a skipped tier.
export function tierRun(tier: string | undefined, env: Env): TierRun {
  switch (tier ?? "fast") {
    case "fast":
      return limited("test:fast:*", "TEST_FAST_TOTAL_SECONDS", 15, env);
    case "slow":
      return limited("test:slow:*", "TEST_SLOW_TOTAL_SECONDS", 60, env);
    case "doc":
      return { task: docTask };
    case "ci":
      if (!inCi(env)) {
        return { skipped: t("ciSkipped") };
      }
      return { task: "test:ci:*" };
    case "local": {
      // The limit is read first, so that a bad one fails in CI too.
      const run = limited("test:local:*", "TEST_LOCAL_TOTAL_SECONDS", 60, env);
      if (inCi(env)) {
        return { skipped: t("localSkipped") };
      }
      return run;
    }
    default:
      throw new RangeError(t("unknownTier", { tier: String(tier) }));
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
    throw new RangeError(t("severalTiers", { tiers: tiers.join(t("tierJoiner")) }));
  }
  return { tier: tiers.at(0), coverage: tiers.length < args.length };
}

// The tiers that the tier `tier` runs, in their order.
export function tiersOf(tier?: string): (string | undefined)[] {
  return tier === "platform" ? ["fast", "slow", "doc", "ci", "local"] : [tier];
}

// The pattern of the tasks that report the coverage after the tests of a run with
// --coverage. The reports set no minimum of coverage, so no run fails for the coverage
// that it measures, because a minimum leads developers to write tests only to reach it.
export const reportTask = "coverage:report:*";

// The entry under which the times of the tier `tier` are recorded: the name of the task
// that runs the tier.
function entryOf(tier: string | undefined): string {
  return tier === undefined || tier === "fast" ? "test" : `test:${tier}`;
}

// Runs the task `task` in the environment `env`, and returns its exit code and the time
// that it took. If `entry` is given, the times of the tasks are recorded under it.
async function runTask(
  task: string,
  env: Env,
  entry?: string,
): Promise<{ status: number; seconds: number }> {
  const { status, error, seconds } = await runTimed(["mise", "run", "-q", task], env, entry);
  if (error !== undefined) {
    console.error(t("noStart", { task, reason: error.message }));
    return { status: 1, seconds };
  }
  return { status: status ?? 1, seconds };
}

async function main(): Promise<number> {
  let runs: { run: TierRun; entry: string }[];
  let coverage: boolean;
  const env = childEnv(process.env);
  // The environment of the doc tier, which runs without coverage.
  const plain = { ...env };
  delete plain.TEST_COVERAGE;
  try {
    const options = parseOptions(process.argv.slice(2));
    coverage = options.coverage;
    if (coverage) {
      env.TEST_COVERAGE = "start";
    } else {
      delete env.TEST_COVERAGE;
    }
    runs = tiersOf(options.tier).map((tier) => ({
      run: tierRun(tier, tier === "doc" ? plain : env),
      entry: entryOf(tier),
    }));
  } catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    console.error(t("failed", { reason }));
    return 2;
  }
  // Whether a tier ran with its coverage measured, so that a report has counts to read.
  let counted = false;
  const records = !coverage && !inCi(env);
  for (const { run, entry } of runs) {
    if ("skipped" in run) {
      console.log(run.skipped);
      continue;
    }
    const measures = coverage && run.task !== docTask;
    if (coverage && !measures) {
      console.log(t("docWithoutCoverage"));
    }
    const { status, seconds } = await runTask(
      run.task,
      measures || !coverage ? env : plain,
      records ? entry : undefined,
    );
    if (run.limit !== undefined && seconds > run.limit.seconds) {
      console.warn(
        t("overLimit", {
          task: run.task,
          seconds: seconds.toFixed(1),
          limit: run.limit.seconds,
          variable: run.limit.variable,
        }),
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
  return counted ? (await runTask(reportTask, env)).status : 0;
}

// exitCode, not exit, so that a message to a pipe is written in full first.
if (import.meta.main) {
  process.exitCode = await main();
}
