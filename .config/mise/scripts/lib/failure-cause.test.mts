// Tests failure-cause.mts with the results of real child processes, and with the fields of
// the events of `spawn`.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import type { StdioOptions } from "node:child_process";
import process from "node:process";
import { test } from "node:test";
import { failureCause, t } from "./failure-cause.mts";
import { inTempFolder, testEnv } from "./test-env.mts";

// The cause of the failure of the program `command`, by default Node.js, with the code
// `code` as its argument.
function causeOf(code: string, stdio: StdioOptions = "pipe", command = process.execPath): string {
  return inTempFolder((scratch) =>
    failureCause(
      spawnSync(command, ["-e", code], { encoding: "utf8", env: testEnv(scratch), stdio }),
    ),
  );
}

const missing = "no-such-program-of-failure-cause";
const silent = "process.exitCode = 3;";
// On native Windows, a process ended by `process.kill` has an exit status and no signal.
const skip = process.platform === "win32" ? "Windows has no signals" : false;
const killed = 'process.kill(process.pid, "SIGKILL");';

test("a program that doesn't start gives the error", () => {
  assert.equal(causeOf("", "pipe", missing), `spawnSync ${missing} ENOENT`);
});

test("a program that writes an error gives its text, without the space around it", () => {
  assert.equal(
    causeOf('console.error("\\nno space left"); process.exitCode = 3;'),
    "no space left",
  );
});

test("a program that ends on a signal without a text gives the signal", { skip }, () => {
  assert.equal(causeOf(killed), t("signal", { signal: "SIGKILL" }));
});

test("a program that fails without a text gives its exit status", () => {
  assert.equal(causeOf(silent), t("exitStatus", { status: 3 }));
  assert.equal(causeOf(`console.error(" ");${silent}`), t("exitStatus", { status: 3 }));
});

test("a program whose standard error isn't piped gives the other causes", () => {
  for (const stdio of ["ignore", "inherit"] as const) {
    assert.equal(causeOf(silent, stdio), t("exitStatus", { status: 3 }));
    assert.equal(causeOf("", stdio, missing), `spawnSync ${missing} ENOENT`);
    if (skip === false) {
      assert.equal(causeOf(killed, stdio), t("signal", { signal: "SIGKILL" }));
    }
  }
});

test("the fields of the events of spawn give the cause without a standard error", () => {
  assert.equal(
    failureCause({ signal: "SIGTERM", status: null }),
    t("signal", { signal: "SIGTERM" }),
  );
  assert.equal(failureCause({ signal: null, status: 1 }), t("exitStatus", { status: 1 }));
});
