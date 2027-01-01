// Tests launcher-version.mts on a scratch project whose root npm workspace contains the
// launcher and a platform package. Every name is invented.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import {
  runScript,
  writeLauncher,
  writePackage,
  writePlatformPackage,
} from "./lib/launcher-scratch.mts";
import type { Outcome } from "./lib/launcher-scratch.mts";
import { parse, t } from "./lib/npm-files.mts";
import { testEnv } from "./lib/test-env.mts";

// npm's registry is a closed local port, so that no test connects to a real registry.
const registry = { npm_config_registry: "http://127.0.0.1:9/" };

// Runs `body` with a new project that has no lock file.
async function inProject(body: (project: string) => Promise<void>): Promise<void> {
  const project = mkdtempSync(join(tmpdir(), "launcher-version-"));
  try {
    writeProject(project);
    await body(project);
  } finally {
    rmSync(project, { recursive: true, force: true });
  }
}

// Writes the package.json files of the project. It has a package for each of two
// platforms, so that at least one is for another platform than the machine's.
function writeProject(project: string): void {
  writeFileSync(
    join(project, "package.json"),
    JSON.stringify({ name: "example", private: true, workspaces: ["packages/*"] }),
  );
  writeLauncher(project, ["@example/tool-linux-x64", "@example/tool-darwin-arm64"]);
  writePlatformPackage(project, "tool-linux-x64", "linux-x64");
  writePlatformPackage(project, "tool-darwin-arm64", "darwin-arm64");
}

// Writes the lock file `lockFile` of the project. npm needs --force, because the project
// contains a package for another platform.
function writeLock(project: string, lockFile: string): void {
  const args = ["install", "--package-lock-only", "--force", "--no-audit", "--no-fund"];
  const result = spawnSync("npm", args, {
    cwd: project,
    env: { ...testEnv(project), ...registry },
    shell: process.platform === "win32",
    encoding: "utf8",
  });
  assert.equal(result.status, 0, result.stderr);
  renameSync(join(project, "package-lock.json"), join(project, lockFile));
}

function manifest(name: string): string {
  return join("packages", name, "package.json");
}

function run(project: string, args: string[]): Promise<Outcome> {
  return runScript(project, project, "launcher-version.mts", args, registry);
}

for (const lockFile of ["package-lock.json", "npm-shrinkwrap.json"]) {
  test(`set writes the version to each package, and to its entry in ${lockFile}`, async () => {
    await inProject(async (project) => {
      writeLock(project, lockFile);
      const set = await run(project, ["set", "2.0.0"]);
      assert.equal(set.status, 0, set.output);
      assert.partialDeepStrictEqual(
        parse(lockFile, readFileSync(join(project, lockFile), "utf8")),
        {
          packages: {
            "packages/cli": { version: "2.0.0" },
            "packages/tool-linux-x64": { version: "2.0.0" },
            "packages/tool-darwin-arm64": { version: "2.0.0" },
          },
        },
      );
      assert.deepEqual(await run(project, ["list"]), {
        status: 0,
        output: [
          `${manifest("cli")} 2.0.0`,
          `${manifest("cli")}#@example/tool-linux-x64 2.0.0`,
          `${manifest("cli")}#@example/tool-darwin-arm64 2.0.0`,
          `${manifest("tool-darwin-arm64")} 2.0.0`,
          `${manifest("tool-linux-x64")} 2.0.0`,
          "",
        ].join("\n"),
      });
    });
  });

  test(`list fails on an entry of ${lockFile} that records an old version, and names it`, async () => {
    await inProject(async (project) => {
      writeLock(project, lockFile);
      writePackage(project, "tool-linux-x64", {
        name: "@example/tool-linux-x64",
        version: "2.0.0",
        os: ["linux"],
        cpu: ["x64"],
      });
      const list = await run(project, ["list"]);
      assert.equal(list.status, 1);
      const entry = {
        lock: lockFile,
        folder: "packages/tool-linux-x64",
        recorded: "1.2.3",
        version: "2.0.0",
      };
      assert.ok(list.output.includes(t("staleEntry", entry)), list.output);
    });
  });
}

test("without a lock file, set writes none, and list passes", async () => {
  await inProject(async (project) => {
    assert.equal((await run(project, ["set", "2.0.0"])).status, 0);
    assert.equal((await run(project, ["list"])).status, 0);
    assert.equal(existsSync(join(project, "package-lock.json")), false);
  });
});
