// Tests lib/npm-tool.mts. One test runs Node.js itself as the tool, which runNpmTool runs
// through a shell on Windows as it runs any tool. The test passes runNpmTool the path of
// Node.js, which cmdLine quotes because the path can contain a space. The tests of
// cmdLine check that it leaves a tool's bare name unquoted. Another test runs a batch
// file by its bare name, and checks that the batch file finds its own folder, as mise's
// launcher of an npm tool must. That test runs only on native Windows.

import assert from "node:assert/strict";
import { mkdirSync, realpathSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import { cmdLine, quoteForCmd, runNpmTool } from "./npm-tool.mts";
import { inTempFolder, testEnv } from "./test-env.mts";

test("an argument is quoted for cmd.exe", () => {
  assert.equal(quoteForCmd("plain"), '"plain"');
  assert.equal(quoteForCmd("two  spaces"), '"two  spaces"');
  assert.equal(quoteForCmd('a "quoted" word'), '"a ""quoted"" word"');
});

test("the command line leaves a tool's bare name unquoted and quotes each argument", () => {
  assert.equal(
    cmdLine("sokf", ["validate", "--fix", "/.worklog"]),
    'sokf "validate" "--fix" "/.worklog"',
  );
});

test("the command line quotes a tool given by its path", () => {
  assert.equal(
    cmdLine(String.raw`C:\Program Files\nodejs\node.exe`, ["-e"]),
    String.raw`"C:\Program Files\nodejs\node.exe" "-e"`,
  );
  assert.equal(cmdLine("/usr/bin/node", ["-e"]), '"/usr/bin/node" "-e"');
});

test("the tool runs with its arguments and returns its output", () => {
  inTempFolder((scratch) => {
    const result = runNpmTool(
      process.execPath,
      ["-e", "process.stdout.write(process.argv[1])", "a  b"],
      { env: testEnv(scratch) },
    );
    assert.equal(result.status, 0);
    assert.equal(result.stdout, "a  b");
  });
});

const onNativeWindows = {
  skip: process.platform !== "win32" && "this test runs only on native Windows",
};

test("a batch file run by its bare name finds its own folder", onNativeWindows, () => {
  inTempFolder((scratch) => {
    const bin = join(scratch, "bin");
    const current = join(scratch, "current");
    mkdirSync(bin);
    mkdirSync(current);
    writeFileSync(join(bin, "print-own-folder.cmd"), "@echo %~dp0\r\n");
    const env = testEnv(scratch);
    const result = runNpmTool("print-own-folder", [], {
      cwd: current,
      env: { ...env, PATH: `${bin}${delimiter}${env.PATH}` },
    });
    assert.equal(result.status, 0, result.stderr);
    // The test compares real paths, because Windows can spell one path in two ways, such
    // as with RUNNER~1 or with runneradmin, and because %~dp0 ends in a backslash.
    assert.equal(realpathSync.native(result.stdout.trim()), realpathSync.native(bin));
  });
});
