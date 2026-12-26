// Tests launcher-build.mts in a scratch project, with stand-ins for rustup and cargo. The
// stand-in for cargo writes the binary only for the arguments of the release build.

import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import {
  command,
  runScript,
  writeLauncher,
  writePlatformPackage,
  writeStandIn,
} from "./lib/launcher-scratch.mts";

// The tests build for Windows on another system, where the script runs no smoke test.
// On Windows, the tests are skipped, because the script starts rustup and cargo without
// a shell, and Windows can't run the stand-ins without one.
const skip = process.platform === "win32" ? "Windows can't run the stand-ins" : false;
const target = "x86_64-pc-windows-msvc";
const binary = `${command}.exe`;
const cargo = `const { mkdirSync, writeFileSync } = require("node:fs");
const release = ${JSON.stringify(`target/${target}/release`)};
const expected = "build --release --locked --target ${target} --bin ${command}";
if (process.argv.slice(2).join(" ") === expected) {
  mkdirSync(release, { recursive: true });
  writeFileSync(release + ${JSON.stringify(`/${binary}`)}, "the binary");
}
`;

// Runs the build of win32-x64 in a scratch project whose launcher lists `listed`, and
// whose packages/ contains two packages for win32-x64. Then calls `body` with the
// project's folder, and the script's exit code and output.
async function build(
  listed: string[],
  body: (project: string, status: number | null, output: string) => void,
): Promise<void> {
  const scratch = mkdtempSync(join(tmpdir(), "launcher-build-"));
  try {
    const project = join(scratch, "project");
    writeLauncher(project, listed);
    writePlatformPackage(project, "example-node-win32-x64", "win32-x64");
    writePlatformPackage(project, "tool-win32-x64", "win32-x64");
    writeStandIn(scratch, "rustup", "");
    writeStandIn(scratch, "cargo", cargo);
    const outcome = await runScript(scratch, project, "launcher-build.mts", [target, "win32-x64"]);
    body(project, outcome.status, outcome.output);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

// sokf-tests: six5536/rust-cli-npm:#clinpm-2_ac-2
// sokf-tests: six5536/rust-cli-npm:#clinpm-2_ac-7
test("the build copies the binary into the listed package of the platform", { skip }, async () => {
  await build(["@example/tool-win32-x64"], (project, status, output) => {
    assert.equal(status, 0, output);
    const packages = join(project, "packages");
    assert.equal(
      readFileSync(join(packages, "tool-win32-x64", "bin", binary), "utf8"),
      "the binary",
    );
    assert.equal(readFileSync(join(project, "dist", "win32-x64", binary), "utf8"), "the binary");
    assert.ok(!existsSync(join(packages, "example-node-win32-x64", "bin")));
  });
});

// sokf-tests: six5536/rust-cli-npm:#clinpm-2_ac-6
test("the build fails where the launcher lists no package for the platform", { skip }, async () => {
  await build(["@example/tool-linux-x64"], (project, status, output) => {
    assert.equal(status, 1, output);
    assert.match(output, /^build: .*win32-x64$/mu);
    assert.ok(!existsSync(join(project, "packages", "tool-win32-x64", "bin")));
  });
});
