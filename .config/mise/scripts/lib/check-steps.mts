// Finds the tasks whose names begin with a prefix, as steps, and runs a list of tasks
// as a task group of one `mise run`. The group runs one task at a time, and goes on
// after a task that fails, so that mise lists each task that failed at the end of the
// run. The checks of the commit hook and of a release run their tasks with it, and
// ci-matrix-checks.mts finds the tasks of CI's jobs with it.

import { spawnSync } from "node:child_process";
import process from "node:process";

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
    const cause =
      listing.error?.message ??
      (listing.signal === null
        ? `exit ${String(listing.status)}: ${listing.stderr}`
        : `killed by ${listing.signal}`);
    throw new Error(`mise tasks ls failed: ${cause}`);
  }
  let tasks: unknown;
  try {
    tasks = JSON.parse(listing.stdout);
  } catch {
    throw new Error(`mise tasks ls printed no JSON: ${listing.stdout.slice(0, 200)}`);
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
// sokf-implements: six5536/project-core:#hook-3_ac-5
// sokf-implements: six5536/project-core:#hook-3_ac-6
// sokf-implements: six5536/project-core:#hook-3_ac-7
// sokf-implements: six5536/project-core:#tasks-2_ac-3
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
// it passed.
export function runCommand(command: string[], env: NodeJS.ProcessEnv = process.env): boolean {
  console.log(`==> ${command.join(" ")}`);
  const [program = "", ...args] = command;
  const result = spawnSync(program, args, { stdio: "inherit", env });
  if (result.error !== undefined) {
    console.error(`${program} didn't start: ${result.error.message}`);
    return false;
  }
  return result.status === 0;
}

// Runs the tasks `tasks` as a task group of one `mise run`, in the environment `env`,
// by default the process's own, and returns whether every task passed. An empty list
// runs nothing and passes, because `mise run` with no task would run the project's
// default task.
export function runSteps(tasks: string[], env: NodeJS.ProcessEnv = process.env): boolean {
  return tasks.length === 0 || runCommand(groupCommand(tasks), env);
}
