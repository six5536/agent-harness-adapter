// Tests lib/service-setup.mts with Node.js as the command of a setup script. The tests of
// each service pack run its modes with a fake service.

import assert from "node:assert/strict";
import { spawnSync, type SpawnSyncReturns } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { parseMode, type Result, runCommand, t } from "./service-setup.mts";
import { inTempFolder, testEnv } from "./test-env.mts";

const script = "service-example.mts";
// On native Windows, a process ended by `process.kill` has an exit status and no signal.
const skip = process.platform === "win32" ? "Windows has no signals" : false;

// The result of the command `command`, by default Node.js, with the code `code` as its
// argument and `input` on its standard input.
function resultOf(code: string, input?: string, command = process.execPath): Result {
  return inTempFolder((scratch) => runCommand(command, ["-e", code], testEnv(scratch), input));
}

test("the mode is dev or ci, and any other argument is refused with the script's usage", () => {
  assert.equal(parseMode(script, ["dev"]), "dev");
  assert.equal(parseMode(script, ["ci"]), "ci");
  for (const args of [[], ["setup"], ["dev", "ci"]]) {
    assert.throws(() => parseMode(script, args), new RangeError(t("usage", { script })));
  }
});

test("a command gets the input, and gives its exit status and each of its outputs", () => {
  const code =
    "process.stdin.pipe(process.stdout); console.error('refused'); process.exitCode = 3;";
  assert.deepEqual(resultOf(code, "user = ada"), {
    status: 3,
    stdout: "user = ada",
    stderr: "refused\n",
  });
});

test("a command gets the environment given to it", () => {
  const code = "console.log(process.env.SERVICE_SETUP_TEST, process.env.HOME);";
  const { stdout } = inTempFolder((scratch) =>
    runCommand(process.execPath, ["-e", code], {
      ...testEnv(scratch),
      HOME: "home of the test",
      SERVICE_SETUP_TEST: "set",
    }),
  );
  assert.equal(stdout, "set home of the test\n");
});

test("a command that can't start has no exit status, and gives the cause", () => {
  const command = "no-such-program-of-service-setup";
  assert.deepEqual(resultOf("", undefined, command), {
    status: null,
    stdout: "",
    stderr: t("notStarted", { command, reason: `spawnSync ${command} ENOENT` }),
  });
});

test(
  "a command stopped by a signal has failed, and gives the signal before its error",
  { skip },
  () => {
    const code =
      'const { writeSync } = require("node:fs"); writeSync(1, "half"); writeSync(2, "why"); process.kill(process.pid, "SIGKILL");';
    assert.deepEqual(resultOf(code), {
      status: 1,
      stdout: "",
      stderr: `${t("stopped", { command: process.execPath, signal: "SIGKILL" })}\nwhy`,
    });
  },
);

test("a command that writes too much output has failed, and gives the cause before its error", () => {
  const result = resultOf("process.stderr.write('x'.repeat(2_000_000));");
  assert.equal(result.status, 1);
  assert.equal(result.stdout, "");
  const cause = t("tooMuchOutput", { command: process.execPath });
  assert.equal(result.stderr.slice(0, cause.length + 2), `${cause}\nx`);
});

test("a command that exits before it reads its input keeps its exit status and its error", () => {
  // The input is larger than the buffer of a pipe, so Node.js always fails to write it.
  assert.deepEqual(
    resultOf("console.error('why'); process.exitCode = 2;", "x".repeat(10_000_000)),
    {
      status: 2,
      stdout: "",
      stderr: "why\n",
    },
  );
});

// Runs a setup script with the arguments `args` in the folder `scratch`. Each of its modes
// prints its name, waits, and appends its name to the file `appended`. The mode `ci` fails.
function runScript(scratch: string, args: string[]): SpawnSyncReturns<string> {
  const path = join(scratch, script);
  const module = pathToFileURL(join(import.meta.dirname, "service-setup.mts")).href;
  writeFileSync(
    path,
    `import { runSetup } from ${JSON.stringify(module)};
const mode = (name, code) => (setup) => {
  const start = setup.now();
  setup.sleep(20);
  setup.log(\`\${name} \${setup.env.SERVICE_SETUP_TEST} \${setup.platform}\`);
  setup.error(String(setup.now() - start >= 15));
  setup.append("appended", name);
  return code;
};
process.exitCode = runSetup(${JSON.stringify(script)}, process.argv.slice(2), {
  dev: mode("dev", 0),
  ci: mode("ci", 1),
});
`,
  );
  return spawnSync(process.execPath, [path, ...args], {
    cwd: scratch,
    encoding: "utf8",
    env: { ...testEnv(scratch), SERVICE_SETUP_TEST: "set" },
  });
}

test("a setup script runs the mode of its argument, and exits with the mode's exit code", () => {
  inTempFolder((scratch) => {
    for (const [mode, status] of [
      ["dev", 0],
      ["ci", 1],
    ] as const) {
      const run = runScript(scratch, [mode]);
      assert.equal(run.stdout, `${mode} set ${process.platform}\n`);
      assert.equal(run.stderr, "true\n");
      assert.equal(run.status, status);
    }
    assert.equal(readFileSync(join(scratch, "appended"), "utf8"), "devci");
  });
});

test("a setup script without a valid mode runs none, and exits with 2 and its usage", () => {
  inTempFolder((scratch) => {
    const run = runScript(scratch, ["setup"]);
    assert.equal(run.stdout, "");
    assert.equal(run.stderr, `${t("usage", { script })}\n`);
    assert.equal(run.status, 2);
  });
});
