// Tests lib/npm-tool.mts. The tests run Node.js itself as the tool, which runNpmTool runs
// through a shell on Windows as it runs any tool. The tests pass runNpmTool the path of
// Node.js, which cmdLine quotes because the path can contain a space. The tests of
// cmdLine check that it leaves a tool's bare name unquoted.

import assert from "node:assert/strict";
import process from "node:process";
import { test } from "node:test";
import { cmdLine, quoteForCmd, runNpmTool } from "./npm-tool.mts";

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
  const result = runNpmTool(process.execPath, [
    "-e",
    "process.stdout.write(process.argv[1])",
    "a  b",
  ]);
  assert.equal(result.status, 0);
  assert.equal(result.stdout, "a  b");
});
