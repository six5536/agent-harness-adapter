// Tests publish.mts in a scratch project whose publish tasks, run by mise, record their
// names, and whether PUBLISH_DRY_RUN is set, instead of publishing. Also tests that
// PUBLISH_DISABLED stops github-publish.mts. The names of the project's tasks are invented,
// except publish:github.

import assert from "node:assert/strict";
import { spawnSync, type SpawnSyncReturns } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import { testEnv } from "./lib/test-env.mts";

// The stand-in for each publish task, which adds a line to the file runs.txt.
const standIn = `import { appendFileSync } from "node:fs";
const kind = process.env.PUBLISH_DRY_RUN === "true" ? "dry" : "real";
appendFileSync("runs.txt", kind + " " + process.argv[2] + "\\n");
`;

// Runs the script `script` of the pack in the scratch project with the variables `extra`,
// and returns its result and the lines written by the publish tasks.
function run(
  script: string,
  extra: Record<string, string> = {},
): { result: SpawnSyncReturns<string>; runs: string[] } {
  // The real path, because MISE_TRUSTED_CONFIG_PATHS must match the path that mise finds.
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "publish-test-")));
  try {
    const project = join(dir, "project");
    mkdirSync(project);
    writeFileSync(join(project, "stand-in.mjs"), standIn);
    const tasks = ["publish:github", "publish:zoo", "publish:app"].map(
      (task) =>
        `[tasks."${task}"]\nhide = true\nrun = '"${process.execPath}" stand-in.mjs ${task}'\n`,
    );
    writeFileSync(join(project, "mise.toml"), tasks.join("\n"));
    const result = spawnSync(process.execPath, [join(import.meta.dirname, script)], {
      cwd: project,
      encoding: "utf8",
      env: {
        ...testEnv(dir),
        // mise reads neither the user's own mise files nor those of the folders above the
        // project, so the test can't run a publish task from them.
        MISE_CONFIG_DIR: join(dir, "mise-config"),
        MISE_CEILING_PATHS: dirname(project),
        MISE_TRUSTED_CONFIG_PATHS: project,
        ...extra,
      },
    });
    const file = join(project, "runs.txt");
    const runs = existsSync(file) ? readFileSync(file, "utf8").trim().split("\n") : [];
    return { result, runs };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

// sokf-tests: six5536/publish:#st-19
test("every publish task passes as a dry run before any publishes, with publish:github last", () => {
  const { result, runs } = run("publish.mts");
  assert.equal(result.status, 0, result.stderr);
  const order = ["publish:app", "publish:zoo", "publish:github"];
  assert.deepEqual(runs, [
    ...order.map((task) => `dry ${task}`),
    ...order.map((task) => `real ${task}`),
  ]);
});

test("PUBLISH_DISABLED stops the publish and the GitHub release, and gives its value as the reason", () => {
  for (const script of ["publish.mts", "github-publish.mts"]) {
    const { result, runs } = run(script, {
      PUBLISH_DISABLED: "the private side",
      GITHUB_REF_NAME: "v1.2.3",
    });
    assert.equal(result.status, 1, result.stderr);
    assert.ok(
      result.stderr.endsWith("publishing is disabled here: the private side\n"),
      result.stderr,
    );
    assert.deepEqual(runs, []);
  }
});
