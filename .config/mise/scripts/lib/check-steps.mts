// Finds the tasks whose names begin with a prefix, as steps, and runs a list of tasks
// as a task group of one `mise run`. The group runs one task at a time, and goes on
// after a task that fails, so that mise lists each task that failed at the end of the
// run. The checks before a merge and of a release run their tasks with it, and pass it
// the entry under which timings/task-times.mts records the times of the tasks.
// ci-matrix-checks.mts finds the tasks of CI's jobs with it.

import { spawnSync } from "node:child_process";
import process from "node:process";
import { inCi } from "../test-tiers/run-tests.mts";
import { catalogue } from "./catalogue.mts";
import { runTimed } from "../timings/task-times.mts";

const t = catalogue({
  command: "==> {{command}}",
  noStart: "{{program}} didn't start: {{reason}}",
  listingFailed: "mise tasks ls failed: {{reason}}",
  exited: "exit {{status}}: {{output}}",
  killed: "ended with {{signal}}",
  noJson: "mise tasks ls printed no JSON: {{output}}",
});

// A step of a check: its name, which SKIP reads, the task that it runs, and whether
// it runs.
export interface Step {
  name: string;
  task: string;
  runs: boolean;
}

function isNamed(value: unknown): value is { name: string } {
  return (
    typeof value === "object" && value !== null && "name" in value && typeof value.name === "string"
  );
}

// The step that runs the task `name`.
export function taskStep(name: string): Step {
  return { name, task: name, runs: true };
}

export function taskSteps(prefix: string): Step[] {
  const listing = spawnSync("mise", ["tasks", "ls", "--json", "--hidden"], { encoding: "utf8" });
  if (listing.status !== 0) {
    const reason =
      listing.error?.message ??
      (listing.signal === null
        ? t("exited", { status: String(listing.status), output: listing.stderr })
        : t("killed", { signal: listing.signal }));
    throw new Error(t("listingFailed", { reason }));
  }
  let tasks: unknown;
  try {
    tasks = JSON.parse(listing.stdout);
  } catch {
    throw new Error(t("noJson", { output: listing.stdout.slice(0, 200) }));
  }
  const list: unknown[] = Array.isArray(tasks) ? tasks : [];
  return list
    .filter((task) => isNamed(task))
    .map((task) => task.name)
    .filter((name) => name.startsWith(prefix))
    .map((name) => taskStep(name));
}

// Returns whether `step` runs, given the names of the steps to skip.
export function willRun(step: Step, skipped: Set<string>): boolean {
  return step.runs && !skipped.has(step.name);
}

// The command of one `mise run` that runs the tasks `tasks` one at a time, `-j1`, and
// goes on after a task that fails, `-c`, separated by `:::`. mise doesn't keep their
// order.
export function groupCommand(tasks: string[]): string[] {
  return [
    "mise",
    "run",
    "-q",
    "-j1",
    "-c",
    ...tasks.flatMap((task, index) => (index === 0 ? [task] : [":::", task])),
  ];
}

// Prints a line that begins with "==> " and shows the command `command`, runs the
// command in the environment `env`, by default the process's own, and returns whether
// it passed. Outside CI, it records the times of the command's tasks under the entry
// `entry`, if one is given.
export async function runCommand(
  command: string[],
  env: NodeJS.ProcessEnv = process.env,
  entry?: string,
): Promise<boolean> {
  console.log(t("command", { command: command.join(" ") }));
  const { status, error } = await runTimed(command, env, inCi(env) ? undefined : entry);
  if (error !== undefined) {
    console.error(t("noStart", { program: command[0] ?? "", reason: error.message }));
    return false;
  }
  return status === 0;
}

// Runs the tasks `tasks` as a task group of one `mise run`, as runCommand does, and
// returns whether every task passed. An empty list runs nothing and passes, because
// `mise run` with no task would run the project's default task.
export function runSteps(
  tasks: string[],
  env: NodeJS.ProcessEnv = process.env,
  entry?: string,
): Promise<boolean> {
  return tasks.length === 0 ? Promise.resolve(true) : runCommand(groupCommand(tasks), env, entry);
}
