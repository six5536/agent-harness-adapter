// Tests launcher-smoke.mts in a scratch project with the pack's launcher, a shell script
// as the command's binary, and the real npm, which only packs the packages.

import assert from "node:assert/strict";
import { cpSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import {
  command,
  runScript,
  writeLauncher,
  writePackage,
  writePlatformPackage,
  writeStandIn,
} from "./lib/launcher-scratch.mts";
import { t } from "./launcher-smoke.mts";

const launcher = join(import.meta.dirname, "..", "..", "..", "packages", "cli");
const skip = process.platform === "win32" ? "Windows can't run a shell script as a binary" : false;
const host = `${process.platform}-${process.arch}`;

// A binary that passes the smoke test.
const working = '#!/bin/sh\n[ "$1" = --version ] || exit 2\necho "example-tool 1.2.3"\n';

// Runs the smoke test in a scratch project whose launcher lists `listed`, and whose
// packages/ contains two packages for this machine, of which only tool-<platform>
// contains a binary. With `built`, neither contains one, and a stand-in for cargo builds
// a binary with the text `built`. `left` lists what the run left in the bin/ folder of
// tool-<platform> and in the temporary folder.
async function smoke(
  listed: string[],
  body: (status: number | null, output: string, left: string[]) => void,
  built?: string,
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
    if (built === undefined) {
      writeFileSync(join(bin, command), working, { mode: 0o755 });
    } else {
      const code = `const { mkdirSync, writeFileSync } = require("node:fs");
mkdirSync("target/release", { recursive: true });
writeFileSync("target/release/${command}", ${JSON.stringify(built)}, { mode: 0o755 });
`;
      writeStandIn(scratch, "cargo", code);
    }
    const temporary = join(scratch, "tmp");
    mkdirSync(temporary);
    const extra = { TMPDIR: temporary };
    const outcome = await runScript(scratch, project, "launcher-smoke.mts", [], extra);
    // Node.js and npm can keep files of their own in the temporary folder.
    const folders = readdirSync(temporary).filter((name) => name.startsWith("launcher-smoke-"));
    body(outcome.status, outcome.output, [...readdirSync(bin), ...folders]);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

// sokf-tests: six5536/rust-cli-npm:#st-1
// sokf-tests: six5536/rust-cli-npm:#st-3
test(
  "the smoke test runs the binary of the listed package through the packed launcher",
  { skip },
  async () => {
    await smoke([`@example/tool-${host}`], (status, output) => {
      assert.equal(status, 0, output);
      assert.ok(output.includes(t("passed", { version: "example-tool 1.2.3" })), output);
    });
  },
);

test(
  "the smoke test fails where the launcher lists no package for the machine",
  { skip },
  async () => {
    await smoke(["@example/tool-other-x64"], (status, output) => {
      assert.equal(status, 1, output);
      const message = t("noPackage", { platform: host });
      assert.ok(output.includes(t("error", { message })), output);
    });
  },
);

test(
  "the smoke test refuses a package for two processors, as the build does",
  { skip },
  async () => {
    const scratch = mkdtempSync(join(tmpdir(), "launcher-smoke-test-"));
    try {
      const project = join(scratch, "project");
      writeLauncher(project, ["@example/tool-universal"]);
      writePackage(project, "tool-universal", {
        name: "@example/tool-universal",
        version: "1.2.3",
        os: [process.platform],
        cpu: [process.arch, "other"],
      });
      const { status, output } = await runScript(scratch, project, "launcher-smoke.mts");
      assert.equal(status, 1, output);
      const message = t("noPackage", { platform: host });
      assert.ok(output.includes(t("error", { message })), output);
    } finally {
      rmSync(scratch, { recursive: true, force: true });
    }
  },
);

for (const [title, built, status] of [
  ["passes", working, 0],
  // The binary accepts an unknown option.
  ["fails", "#!/bin/sh\necho example-tool\n", 1],
  // The binary sends the signal to the program that runs it, first the smoke test and then
  // the launcher.
  ["gets a signal", `#!/bin/sh\nkill -TERM "$PPID"\necho example-tool\n`, 1],
] as const) {
  test(`a smoke test that ${title} removes the binary that it built`, { skip }, async () => {
    await smoke(
      [`@example/tool-${host}`],
      (actual, output, left) => {
        assert.equal(actual, status, output);
        assert.deepEqual(left, [], output);
      },
      built,
    );
  });
}
