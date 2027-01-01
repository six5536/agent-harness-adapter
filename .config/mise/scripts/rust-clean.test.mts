// Tests the exit code of rust-clean.mts after cargo cleans, or fails to clean, a scratch
// folder, without running cargo.

import assert from "node:assert/strict";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { inTempFolder } from "./lib/test-env.mts";
import { clean, t as text } from "./rust-clean.mts";

// Runs clean on a scratch folder that contains a build. In place of `cargo clean`, the
// function `cargo` runs, and returns cargo's exit code. Returns the exit code of clean, the
// lines that it printed, and the scratch folder.
function runClean(
  t: TestContext,
  cargo: (target: string) => number,
): { status: number; lines: string[]; target: string } {
  const warn = t.mock.method(console, "warn", () => {});
  return inTempFolder((dir) => {
    const target = join(dir, "target");
    mkdirSync(join(target, "debug"), { recursive: true });
    writeFileSync(join(target, "debug", "app"), "a build");
    const status = clean(
      () => target,
      (command, args) => {
        assert.deepEqual([command, ...args], ["cargo", "clean"]);
        return cargo(target);
      },
    );
    return { status, lines: warn.mock.calls.map((c) => String(c.arguments[0])), target };
  });
}

test("a clean that deletes the folder succeeds without a message", (t) => {
  const { status, lines } = runClean(t, (target) => {
    rmSync(target, { recursive: true });
    return 0;
  });
  assert.equal(status, 0);
  assert.deepEqual(lines, []);
});

test("a clean that empties the folder but can't delete the folder itself, as at a mount point, succeeds", (t) => {
  const { status, lines, target } = runClean(t, (folder) => {
    rmSync(join(folder, "debug"), { recursive: true });
    return 101;
  });
  assert.equal(status, 0);
  assert.deepEqual(lines, [text("emptied", { folder: target })]);
});

test("a clean that leaves build output fails with cargo's exit code", (t) => {
  const { status, lines } = runClean(t, () => 101);
  assert.equal(status, 101);
  assert.deepEqual(lines, []);
});

test("a clean fails with cargo's exit code where cargo can't give the folder, or the folder is missing", () => {
  const metadata: { folder?: string } = {};
  assert.equal(
    clean(
      () => metadata.folder,
      () => 101,
    ),
    101,
  );
  inTempFolder((dir) => {
    assert.equal(
      clean(
        () => join(dir, "target"),
        () => 101,
      ),
      101,
    );
  });
});
