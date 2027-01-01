// The parts shared by the setup scripts of the service packs. Such a script prepares the
// pack's service, such as a database server, in one of two modes: `dev` on a developer's
// machine, and `ci` in CI. A mode uses everything outside the script through a Setup, so
// that a test can run the mode with a fake service.

import { spawnSync, type SpawnSyncReturns } from "node:child_process";
import { appendFileSync } from "node:fs";
import process from "node:process";
import { catalogue } from "./catalogue.mts";

export const t = catalogue({
  usage: "usage: {{script}} dev|ci",
  notStarted: "{{command}} didn't start: {{reason}}",
  stopped: "{{command}} was stopped by {{signal}}",
  tooMuchOutput: "{{command}} was stopped, because it wrote more than 1 MiB of output",
});

export type Env = Record<string, string | undefined>;

export type Mode = "dev" | "ci";

// The result of a command: its exit status, which is null where the command didn't start,
// its standard output, and its standard error. Where the command didn't start or was
// stopped, the standard error begins with the cause.
export interface Result {
  status: number | null;
  stdout: string;
  stderr: string;
}

// Everything that a mode uses from outside the script.
export interface Setup {
  env: Env;
  platform: NodeJS.Platform;
  // Runs `command` with `args` in the environment `env`, with `input` on its standard
  // input.
  run: (command: string, args: string[], env: Env, input?: string) => Result;
  sleep: (ms: number) => void;
  // The time, in milliseconds.
  now: () => number;
  append: (path: string, text: string) => void;
  log: (line: string) => void;
  error: (line: string) => void;
}

// The mode given by the arguments `args` of the script `script`.
export function parseMode(script: string, args: string[]): Mode {
  const mode = args.at(0);
  if (args.length !== 1 || (mode !== "dev" && mode !== "ci")) {
    throw new RangeError(t("usage", { script }));
  }
  return mode;
}

// Why the command `command` with the result `result` was stopped, or undefined where it
// exited by itself. Node.js stops a command that writes more than 1 MiB, the default of
// `maxBuffer`, and reports ENOBUFS, even where the command handles the signal and exits with
// a status. The limit stays at the default, because no command of a setup script writes
// nearly as much.
function causeOfStop(command: string, result: SpawnSyncReturns<string>): string | undefined {
  if (result.error !== undefined && "code" in result.error && result.error.code === "ENOBUFS") {
    return t("tooMuchOutput", { command });
  }
  return result.signal === null ? undefined : t("stopped", { command, signal: result.signal });
}

// Implements the `run` of a Setup with a child process.
export function runCommand(command: string, args: string[], env: Env, input?: string): Result {
  const result = spawnSync(command, args, { env, encoding: "utf8", input });
  // Node.js also reports an error for a command that did start, such as EPIPE for one that
  // exits before it reads its input. Only a command that didn't start has the process ID 0.
  if (result.error !== undefined && result.pid === 0) {
    const stderr = t("notStarted", { command, reason: result.error.message });
    return { status: null, stdout: "", stderr };
  }
  // A stopped command did start, so the result reports it as a command that ran and failed.
  // The result leaves out the command's standard output, because the stop can cut it off at
  // any point.
  const cause = causeOfStop(command, result);
  if (cause !== undefined) {
    return { status: 1, stdout: "", stderr: `${cause}\n${result.stderr}` };
  }
  return { status: result.status, stdout: result.stdout, stderr: result.stderr };
}

// Runs the mode given by the arguments `args` of the script `script`, and returns the
// mode's exit code. Where the arguments give no mode, prints the usage, and returns 2.
export function runSetup(
  script: string,
  args: string[],
  modes: Record<Mode, (setup: Setup) => number>,
): number {
  let mode: Mode;
  try {
    mode = parseMode(script, args);
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    return 2;
  }
  return modes[mode]({
    env: process.env,
    platform: process.platform,
    run: runCommand,
    sleep: (ms) => {
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
    },
    now: Date.now,
    append: (path, text) => {
      appendFileSync(path, text);
    },
    log: console.log,
    error: console.error,
  });
}
