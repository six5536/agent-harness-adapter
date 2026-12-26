// A scratch git repository in a temporary folder for the tests of format-shell.mts,
// lint-shell.mts, and lib/shell-files.mts, which run the real git, shfmt, and
// shellcheck.

import { spawnSync } from "node:child_process";
import type { SpawnSyncReturns } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import process from "node:process";
import { testEnv } from "./test-env.mts";

// Runs `body` in a new folder that contains `files`, each path relative to the folder,
// an empty .shellcheckrc, which shellcheck reads instead of any in a folder above or in
// the home folder, and an .editorconfig with `root = true`, which keeps shfmt from
// reading one in a folder above. No setting of the machine then changes a finding or a
// format. A test's own .editorconfig starts with `root = true` too. The folder is a git
// repository with no commit, unless `git` is false. `body` gets the folder and the
// environment to run git and the scripts in, from testEnv, so that no setting of the
// machine, such as a global `core.excludesFile` that ignores `bin/`, changes what git
// lists, and no variable of a commit hook, such as the GIT_DIR of a linked worktree,
// points git at the hook's repository.
export function inScratch<T>(
  files: Record<string, string>,
  body: (dir: string, env: NodeJS.ProcessEnv) => T,
  git: boolean = true,
): T {
  const base = realpathSync(mkdtempSync(join(tmpdir(), "shell-scratch-")));
  try {
    const env = testEnv(base);
    const dir = join(base, "repo");
    mkdirSync(dir);
    if (git) {
      const init = spawnSync("git", ["init", "-q"], { cwd: dir, env, encoding: "utf8" });
      if (init.status !== 0) {
        throw new Error(`git init failed: ${init.stderr}`);
      }
    }
    for (const [name, text] of Object.entries({
      ".shellcheckrc": "",
      ".editorconfig": "root = true\n",
      ...files,
    })) {
      mkdirSync(dirname(join(dir, name)), { recursive: true });
      writeFileSync(join(dir, name), text);
    }
    return body(dir, env);
  } finally {
    rmSync(base, { recursive: true, force: true });
  }
}

// Runs the script `script` with Node.js in `dir`, with `args` and `env`.
export function runScript(
  script: string,
  args: string[],
  dir: string,
  env: NodeJS.ProcessEnv,
): SpawnSyncReturns<string> {
  return spawnSync(process.execPath, [script, ...args], { cwd: dir, env, encoding: "utf8" });
}
