// Tests launcher-smoke.mts in a scratch project with the pack's launcher, a shell script
// as the command's binary, and the real npm, which only packs the packages.

import assert from "node:assert/strict";
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import {
  command,
  runScript,
  writeLauncher,
  writePlatformPackage,
} from "./lib/launcher-scratch.mts";

const launcher = join(import.meta.dirname, "..", "..", "..", "packages", "cli");
const skip = process.platform === "win32" ? "Windows can't run a shell script as a binary" : false;
const host = `${process.platform}-${process.arch}`;

// Runs the smoke test in a scratch project whose launcher lists `listed`, and whose
// packages/ contains two packages for this machine, of which only tool-<platform>
// contains a binary.
async function smoke(
  listed: string[],
  body: (status: number | null, output: string) => void,
): Promise<void> {
  const scratch = mkdtempSync(join(tmpdir(), "launcher-smoke-test-"));
  try {
    const project = join(scratch, "project");
    const cli = writeLauncher(project, listed);
    for (const folder of ["bin", "lib"]) {
      cpSync(join(launcher, folder), join(cli, folder), { recursive: true });
    }
    writePlatformPackage(project, `example-node-${host}`, host);
    const bin = join(writePlatformPackage(project, `tool-${host}`, host), "bin");
    mkdirSync(bin);
    writeFileSync(
      join(bin, command),
      '#!/bin/sh\n[ "$1" = --version ] || exit 2\necho "example-tool 1.2.3"\n',
      { mode: 0o755 },
    );
    const outcome = await runScript(scratch, project, "launcher-smoke.mts");
    body(outcome.status, outcome.output);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

// sokf-tests: six5536/rust-cli-npm:#clinpm-3_ac-1
// sokf-tests: six5536/rust-cli-npm:#clinpm-3_ac-6
test("the smoke test runs the binary of the listed package", { skip }, async () => {
  await smoke([`@example/tool-${host}`], (status, output) => {
    assert.equal(status, 0, output);
    assert.match(output, /^smoke OK: example-tool 1\.2\.3/mu);
  });
});

// sokf-tests: six5536/rust-cli-npm:#clinpm-3_ac-5
test(
  "the smoke test fails where the launcher lists no package for the machine",
  { skip },
  async () => {
    await smoke(["@example/tool-other-x64"], (status, output) => {
      assert.equal(status, 1, output);
      assert.match(output, new RegExp(`^smoke: .*${host}$`, "mu"));
    });
  },
);
