// A scratch project for the tests of the scripts that record the times of their tasks
// with task-times.mts: a git repository with one commit and a file of mise tasks. No
// test then writes to the history of the clone that contains the tests.

import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import type { SpawnSyncReturns } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import process from "node:process";
import { isRecord } from "./task-times.mts";
import { testEnv } from "../lib/test-env.mts";

export interface ScratchProject {
  // The root of the repository, whose branch is main.
  dir: string;
  // The folder in which the scripts make their temporary folders.
  temp: string;
  env: Record<string, string>;
  git: (args: string[], cwd?: string) => string;
  // Runs Node.js with `args` in the project, or in `cwd`, with the variables `extra`
  // added to the environment.
  node: (args: string[], extra?: Record<string, string>, cwd?: string) => SpawnSyncReturns<string>;
  // Writes a shell script with the lines `script`, which a search of the PATH finds before
  // the program `name`, and returns the variables PATH, with the script's folder first, and
  // REAL_PATH, without that folder.
  shadow: (name: string, script: string) => Record<string, string>;
  // The parsed lines of every history in the repository.
  history: () => Record<string, unknown>[];
}

// Runs `body` in a new project whose mise.toml has the text `tasks`, and removes the
// project afterwards.
export async function inScratchProject(
  tasks: string,
  body: (project: ScratchProject) => void | Promise<void>,
): Promise<void> {
  // mise compares the trusted path with the real path of each file.
  const scratch = realpathSync(mkdtempSync(join(tmpdir(), "task-times-test-")));
  try {
    const dir = join(scratch, "repo");
    const temp = join(scratch, "temp");
    mkdirSync(dir);
    mkdirSync(temp);
    const env: Record<string, string> = {
      ...testEnv(scratch),
      MISE_TRUSTED_CONFIG_PATHS: dir,
      TMPDIR: temp,
      TEMP: temp,
      TMP: temp,
    };
    const git = (args: string[], cwd = dir): string =>
      execFileSync("git", args, { cwd, env, encoding: "utf8" });
    git(["init", "-q", "-b", "main"]);
    writeFileSync(join(dir, "mise.toml"), tasks);
    git(["add", "."]);
    git(["commit", "-q", "-m", "Start"]);
    const folder = join(dir, ".git", "task-times");
    await body({
      dir,
      temp,
      env,
      git,
      node: (args, extra = {}, cwd = dir) =>
        spawnSync(process.execPath, args, {
          cwd,
          env: { ...env, ...extra },
          encoding: "utf8",
          timeout: 60_000,
        }),
      shadow: (name, script) => {
        const bin = join(scratch, "bin");
        mkdirSync(bin, { recursive: true });
        writeFileSync(join(bin, name), `#!/bin/sh\n${script}\n`, { mode: 0o755 });
        return { PATH: [bin, env.PATH].join(delimiter), REAL_PATH: env.PATH };
      },
      history: () =>
        (existsSync(folder) ? readdirSync(folder) : []).flatMap((name) =>
          readFileSync(join(folder, name), "utf8")
            .trimEnd()
            .split("\n")
            .map((line) => {
              const value: unknown = JSON.parse(line);
              assert.ok(isRecord(value));
              return value;
            }),
        ),
    });
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

// The name and the status of each task of a line of the history, in the order of the names.
export function taskStatuses(run: Record<string, unknown> | undefined): string {
  const { tasks } = run ?? {};
  assert.ok(Array.isArray(tasks));
  return tasks
    .map((task: { name: string; status: string }) => `${task.name} ${task.status}`)
    .toSorted()
    .join(", ");
}
