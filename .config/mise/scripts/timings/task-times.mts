// Records the time of each task of a run on this machine. runTimed runs a command, such
// as a `mise run` started by a script, and asks mise for its report of the run, which
// gives the status and the duration of each task. It then appends the report, as one line
// of JSON, to the history of the machine: a file in the folder task-times/ of the
// repository's common git directory, which every worktree of the clone shares.
// timings-report.mts prints the history. A failure to record a run prints a warning, and
// never changes the result of the run. TASK_TIMES=off turns the record off.

import { spawn, spawnSync } from "node:child_process";
import type { ChildProcess } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { arch, cpus, platform, release, tmpdir, totalmem } from "node:os";
import { dirname, join, resolve } from "node:path";
import process from "node:process";
import { setImmediate } from "node:timers/promises";
import { catalogue } from "../lib/catalogue.mts";
import { failureCause } from "../lib/failure-cause.mts";

export const t = catalogue({
  notRecorded:
    "Warning: the times of this run weren't recorded: {{reason}}. TASK_TIMES=off turns the record off.",
  gitFailed: "git {{command}} failed: {{reason}}",
  badReport: "mise's report of the run has an unknown form",
});

type Env = Record<string, string | undefined>;

// The time of one task, with the fields of mise's report.
export interface TaskTime {
  name: string;
  status: string;
  exit_code: number | null;
  // Null for a task that the run never started, because it failed or was interrupted.
  duration_ms: number | null;
}

// The times of one run, with the fields of mise's report.
export interface RunTimes {
  started_at: string;
  status: string;
  duration_ms: number;
  tasks: TaskTime[];
}

// The part of a line of the history read by timings-report.mts. The entry is the name
// under which the script groups runs of the same kind, such as test or release:check.
export interface RecordedRun extends RunTimes {
  entry: string;
}

export interface Machine {
  platform: string;
  arch: string;
  cpu: string;
  cpus: number;
  memory_gib: number;
}

export interface Outcome {
  // The exit code, or null where a signal ended the command, or where it didn't start.
  status: number | null;
  // The reason why the command didn't start.
  error?: Error;
  // The time taken by the command, without the time of the record.
  seconds: number;
}

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

// The time of a task in mise's report or in a line of the history. mise lists a task once
// for each set of arguments, so the arguments are part of the name.
function taskTime(value: unknown): TaskTime | undefined {
  if (!isRecord(value)) return undefined;
  const { name, args, status, exit_code: exitCode, duration_ms: duration } = value;
  if (
    typeof name !== "string" ||
    typeof status !== "string" ||
    (typeof duration !== "number" && duration !== null)
  ) {
    return undefined;
  }
  return {
    name: Array.isArray(args) ? [name, ...args.map(String)].join(" ") : name,
    status,
    exit_code: typeof exitCode === "number" ? exitCode : null,
    duration_ms: duration,
  };
}

// The times of a run in mise's report or in a line of the history, or undefined where the
// value has another form.
function runTimes(value: unknown): RunTimes | undefined {
  if (!isRecord(value)) return undefined;
  const { started_at: started, status, duration_ms: duration, tasks: list } = value;
  if (
    typeof started !== "string" ||
    typeof status !== "string" ||
    typeof duration !== "number" ||
    !Array.isArray(list)
  ) {
    return undefined;
  }
  const tasks = list.map((task) => taskTime(task)).filter((task) => task !== undefined);
  return tasks.length === list.length
    ? { started_at: started, status, duration_ms: duration, tasks }
    : undefined;
}

export function thisMachine(): Machine {
  const list = cpus();
  return {
    platform: platform(),
    arch: arch(),
    cpu: list[0]?.model.trim() ?? "",
    cpus: list.length,
    memory_gib: Math.round(totalmem() / 2 ** 30),
  };
}

// The name of the history of the machine `machine`. It depends only on what determines
// the time of a task, and not on a version, which changes at each update.
export function fingerprint(machine: Machine): string {
  const values = [machine.platform, machine.arch, machine.cpu, machine.cpus, machine.memory_gib];
  return createHash("sha256").update(JSON.stringify(values)).digest("hex").slice(0, 12);
}

// Runs git without its optional locks, because a project's own hook can run a task
// while git holds the lock of the index.
function git(args: string[], env: Env): string {
  const result = spawnSync("git", args, {
    encoding: "utf8",
    env: { ...env, GIT_OPTIONAL_LOCKS: "0" },
    maxBuffer: 2 ** 30,
  });
  if (result.status !== 0) {
    throw new Error(t("gitFailed", { command: args[0] ?? "", reason: failureCause(result) }));
  }
  return result.stdout;
}

// The path of this machine's history in the repository of the working folder. git can
// print a path relative to that folder.
export function historyPath(env: Env): string {
  const commonDir = git(["rev-parse", "--git-common-dir"], env).replace(/\r?\n$/u, "");
  return resolve(commonDir, "task-times", `${fingerprint(thisMachine())}.jsonl`);
}

// The commit that is checked out, or null in a repository without a commit, and whether
// the working tree has no change.
function checkout(env: Env): { commit: string | null; clean: boolean } {
  const lines = git(["status", "--porcelain=v2", "--branch", "--untracked-files=normal"], env)
    .split("\n")
    .filter((line) => line !== "");
  const oid = lines
    .map((line) => /^# branch\.oid (?<oid>[0-9a-f]+)$/u.exec(line)?.groups?.oid)
    .find((each) => each !== undefined);
  return { commit: oid ?? null, clean: lines.every((line) => line.startsWith("#")) };
}

// The version of mise. MISE_OFFLINE keeps mise from looking up its latest version online.
function miseVersion(env: Env): string | null {
  const result = spawnSync("mise", ["--version"], {
    encoding: "utf8",
    env: { ...env, MISE_OFFLINE: "1" },
  });
  return result.status === 0 ? (result.stdout.split(" ")[0] ?? null) : null;
}

// Appends the run reported by mise in the file `report` to the history.
function append(entry: string, report: string, env: Env): void {
  const times = runTimes(JSON.parse(readFileSync(report, "utf8")));
  if (times === undefined) throw new Error(t("badReport"));
  // The report has no tasks where mise found none to run, such as where mise can't read its
  // configuration.
  if (times.tasks.length === 0) return;
  const { started_at, ...rest } = times;
  const run = {
    started_at,
    entry,
    ...checkout(env),
    machine: thisMachine(),
    versions: { kernel: release(), mise: miseVersion(env), node: process.versions.node },
    ...rest,
  };
  const path = historyPath(env);
  mkdirSync(dirname(path), { recursive: true });
  // One write to a file opened for appending goes to the end of the file, so that two runs
  // that end at the same time don't mix their lines.
  appendFileSync(path, `${JSON.stringify(run)}\n`);
}

function asError(error: unknown): Error {
  return error instanceof Error ? error : new Error(String(error));
}

function warn(error: unknown): void {
  console.warn(t("notRecorded", { reason: asError(error).message }));
}

// Appends the run to the history, or prints a warning where that fails.
function record(entry: string, report: string, env: Env): void {
  try {
    append(entry, report, env);
  } catch (error) {
    warn(error);
  }
}

// Removes the folder of mise's report. The run is recorded by then, so a folder that can't
// be removed stays in the system's temporary folder, without a warning.
function removeFolder(folder: string): void {
  try {
    rmSync(folder, { recursive: true, force: true });
  } catch {
    // The folder contains only the report.
  }
}

// Runs a command through `start` with mise's report turned on, and records the run. mise
// exits with 1 where it can't write its report, so the folder of the report exists before
// the command starts, and the command runs without a report where the folder can't be made.
async function recorded(
  entry: string,
  env: Env,
  start: (env: Env) => Promise<Outcome>,
): Promise<Outcome> {
  let folder: string;
  try {
    folder = mkdtempSync(join(tmpdir(), "task-times-"));
  } catch (error) {
    warn(error);
    return start(env);
  }
  const report = join(folder, "report.json");
  try {
    const outcome = await start({ ...env, MISE_TASK_REPORT_FILE: report });
    if (outcome.error === undefined) record(entry, report, env);
    return outcome;
  } finally {
    removeFolder(folder);
  }
}

function ended(child: ChildProcess): Promise<Outcome> {
  const start = performance.now();
  const seconds = (): number => (performance.now() - start) / 1000;
  return new Promise((done) => {
    child.on("error", (error) => {
      // A child with a pid has started. The error then means that a signal couldn't be sent
      // to the child, which still runs.
      if (child.pid === undefined) done({ status: null, error, seconds: seconds() });
    });
    child.on("exit", (status) => {
      done({ status, seconds: seconds() });
    });
  });
}

const SIGNALS = ["SIGHUP", "SIGINT", "SIGTERM"] as const;

// Runs the command `command` in the environment `env`, with the terminal of this process,
// and returns how it ended. If `entry` is given, it records the times of the command's
// tasks under that entry, unless TASK_TIMES is off.
//
// The default action of a signal would end this process before it records the run and
// removes the folder of the report. On a signal, it therefore stops the command, waits for
// it to end, and then ends itself with the same signal. To stop, mise needs a SIGINT, on
// which it starts no other task, and a SIGTERM, on which it ends the running tasks. After a
// SIGINT, which a Ctrl-C also sends to each task, the tasks end by themselves.
export async function runTimed(command: string[], env: Env, entry?: string): Promise<Outcome> {
  const [program = "", ...args] = command;
  let child: ChildProcess | undefined;
  let received: NodeJS.Signals | undefined;
  const onSignal = (signal: NodeJS.Signals): void => {
    received ??= signal;
    // On native Windows, kill would end mise immediately, before mise writes its report.
    if (process.platform === "win32") return;
    child?.kill("SIGINT");
    if (signal !== "SIGINT") child?.kill("SIGTERM");
  };
  const start = (childEnv: Env): Promise<Outcome> => {
    try {
      child = spawn(program, args, { env: childEnv, stdio: "inherit" });
    } catch (error) {
      // spawn throws an error for some causes, such as an environment that is too large. For
      // others, such as a program that doesn't exist, the child emits an event.
      return Promise.resolve({ status: null, error: asError(error), seconds: 0 });
    }
    return ended(child);
  };
  const records = entry !== undefined && env.TASK_TIMES !== "off";
  for (const signal of SIGNALS) process.on(signal, onSignal);
  let outcome: Outcome;
  try {
    outcome = await (records ? recorded(entry, env, start) : start(env));
    // Node.js handles a signal that arrived during the record only when it polls for
    // events, which it does between two immediates.
    await setImmediate();
    await setImmediate();
  } finally {
    for (const signal of SIGNALS) process.off(signal, onSignal);
  }
  if (received !== undefined) {
    // On native Windows, kill has no SIGHUP, and ends the process whatever the signal.
    process.kill(process.pid, process.platform === "win32" ? "SIGTERM" : received);
  }
  return outcome;
}

// The run in a line of the history, or undefined where the line has another form.
function recordedRun(line: string): RecordedRun | undefined {
  let value: unknown;
  try {
    value = JSON.parse(line);
  } catch {
    return undefined;
  }
  const times = runTimes(value);
  return times !== undefined && isRecord(value) && typeof value.entry === "string"
    ? { ...times, entry: value.entry }
    : undefined;
}

// The runs in the history at `path`, in the order in which they ended, and the number of
// lines that aren't the record of a run, such as a line cut off by a full disk. Where the
// file doesn't exist, the history has no runs.
export function readHistory(path: string): { runs: RecordedRun[]; broken: number } {
  let text: string;
  try {
    text = readFileSync(path, "utf8");
  } catch (error) {
    if (error instanceof Error && "code" in error && error.code === "ENOENT") {
      return { runs: [], broken: 0 };
    }
    throw error;
  }
  const lines = text.split("\n").filter((line) => line !== "");
  const runs = lines.map((line) => recordedRun(line)).filter((run) => run !== undefined);
  return { runs, broken: lines.length - runs.length };
}
