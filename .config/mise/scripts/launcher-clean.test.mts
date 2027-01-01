// Tests launcher-clean.mts in a scratch project whose dist/ and packages/ contain copies of
// the binaries beside files that the script has to keep.

import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import {
  command,
  runScript,
  writeLauncher,
  writePackage,
  writePlatformPackage,
} from "./lib/launcher-scratch.mts";
import type { Outcome } from "./lib/launcher-scratch.mts";
import { t } from "./launcher-clean.mts";

interface Scratch {
  scratch: string;
  project: string;
  clean: () => Promise<Outcome>;
  // Writes each file of the project, given by its path from the project's folder.
  write: (...paths: string[]) => void;
  // The paths of `paths` that exist in the project.
  existing: (paths: string[]) => string[];
}

const windowsBinary = `${command}.exe`;

// Runs `body` with a scratch project whose launcher lists a package for linux-x64, one for
// win32-x64, and one that has no folder. packages/ also contains a package for linux-x64
// that the launcher doesn't list.
async function inProject(body: (context: Scratch) => Promise<void>): Promise<void> {
  const scratch = mkdtempSync(join(tmpdir(), "launcher-clean-"));
  try {
    const project = join(scratch, "project");
    const listed = ["tool-linux-x64", "tool-win32-x64", "tool-darwin-arm64"];
    writeLauncher(
      project,
      listed.map((name) => `@example/${name}`),
    );
    writePlatformPackage(project, "tool-linux-x64", "linux-x64");
    writePlatformPackage(project, "tool-win32-x64", "win32-x64");
    writePlatformPackage(project, "example-node-linux-x64", "linux-x64");
    await body({
      scratch,
      project,
      clean: () => runScript(scratch, project, "launcher-clean.mts"),
      write: (...paths) => {
        for (const path of paths) {
          mkdirSync(dirname(join(project, path)), { recursive: true });
          writeFileSync(join(project, path), "a file");
        }
      },
      existing: (paths) => paths.filter((path) => existsSync(join(project, path))),
    });
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

test("the script deletes the copies of the binaries with their empty folders, and no other file", async () => {
  await inProject(async ({ clean, write, existing }) => {
    const copies = [
      `dist/linux-x64/${command}`,
      `dist/win32-x64/${windowsBinary}`,
      `packages/tool-linux-x64/bin/${command}`,
      `packages/tool-win32-x64/bin/${windowsBinary}`,
    ];
    const others = [
      "dist/share/man/example-tool.1",
      "dist/assets/logo.svg",
      "dist/win32-x64/notes.txt",
      "packages/cli/bin/cli.js",
      `packages/example-node-linux-x64/bin/${command}`,
      "packages/tool-linux-x64/README.md",
    ];
    write(...copies, ...others);
    const { status, output } = await clean();
    assert.equal(status, 0, output);
    assert.equal(output, "");
    assert.deepEqual(existing(copies), []);
    assert.deepEqual(existing(others), others);
    assert.deepEqual(existing(["dist/linux-x64", "packages/tool-linux-x64/bin"]), []);
  });
});

test("without a copy of a binary, or without a launcher, the script passes", async (context) => {
  await context.test("no copy of a binary", async () => {
    await inProject(async ({ clean }) => {
      assert.deepEqual(await clean(), { status: 0, output: "" });
    });
  });
  await context.test("no command in the launcher's package.json", async () => {
    await inProject(async ({ project, clean }) => {
      writePackage(project, "cli", { name: "@example/tool", version: "1.2.3" });
      assert.deepEqual(await clean(), { status: 0, output: "" });
    });
  });
  await context.test("no launcher", async () => {
    await inProject(async ({ project, clean }) => {
      rmSync(join(project, "packages"), { recursive: true });
      assert.deepEqual(await clean(), { status: 0, output: "" });
    });
  });
});

// Windows lets only some users make a link.
const skip = process.platform === "win32" ? "Windows can refuse to make the link" : false;

test(
  "the script deletes a binary through a link inside the project, and keeps the link",
  { skip },
  async () => {
    await inProject(async ({ project, clean, write, existing }) => {
      const copy = `out/${command}`;
      write(copy);
      mkdirSync(join(project, "dist"));
      symlinkSync(join(project, "out"), join(project, "dist", "linux-x64"));
      assert.deepEqual(await clean(), { status: 0, output: "" });
      assert.deepEqual(existing([copy, "dist/linux-x64"]), ["dist/linux-x64"]);
    });
  },
);

test("the script keeps a binary outside the project, and fails", { skip }, async () => {
  await inProject(async ({ scratch, project, clean, write, existing }) => {
    const outside = join(scratch, "outside");
    mkdirSync(join(outside, "linux-x64"), { recursive: true });
    writeFileSync(join(outside, "linux-x64", command), "a file");
    symlinkSync(outside, join(project, "dist"));
    const staged = `packages/tool-linux-x64/bin/${command}`;
    write(staged);
    const { status, output } = await clean();
    assert.equal(status, 1, output);
    const message = t("outside", { path: join("dist", "linux-x64", command) });
    assert.equal(output, `${t("error", { message })}\n`);
    assert.ok(existsSync(join(outside, "linux-x64", command)));
    assert.deepEqual(existing([staged]), []);
  });
});

test("the script fails with a short message where it can't read a package.json", async () => {
  await inProject(async ({ project, clean }) => {
    writeFileSync(join(project, "packages", "cli", "package.json"), "{");
    const { status, output } = await clean();
    assert.equal(status, 1, output);
    assert.ok(output.startsWith(t("error", { message: "" })), output);
    assert.doesNotMatch(output, /^\s+at /mu);
  });
});
