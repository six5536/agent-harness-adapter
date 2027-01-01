// Tests the bound of the size of ci-cache-s3's archives: the baseline recorded by a save
// after a cold start, a save within the bound and one past it, the project's setting, and a
// save that finds the key saved by another job since its restore.

import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { parseSettings } from "./bound.mts";
import { restore, save } from "./cache-s3.mts";
import { keyOf, memoryStore, scratch, settingsEnv, sizes } from "./test-runner.mts";
import { t } from "./texts.mts";

const toolsKey = keyOf("tools");

// A job that restores the tools, installs a tool, and saves them, with archives of `size`
// bytes.
async function changedJob(objects: Map<string, string>, size: number) {
  sizes.archive = size;
  const run = scratch(memoryStore(objects));
  await restore("", run.context);
  mkdirSync(join(run.dirs.home, ".tools/mise/installs/node/26.13.1"), { recursive: true });
  await save(run.context);
  sizes.archive = 1000;
  return run;
}

test("a save after a cold start records the archive's size as its baseline", async () => {
  const objects = new Map<string, string>();
  const run = await changedJob(objects, 1500);
  assert.equal(objects.get(toolsKey), "1500");
  assert.ok(
    run.lines.includes(t("saved", { name: "tools", key: toolsKey, size: 1500, baseline: 1500 })),
    run.lines.join("\n"),
  );
});

test("a save within the bound uploads, and keeps the baseline", async () => {
  const objects = new Map([[toolsKey, "1000"]]);
  const run = await changedJob(objects, 2000);
  assert.equal(objects.get(toolsKey), "1000");
  assert.ok(
    run.lines.includes(t("saved", { name: "tools", key: toolsKey, size: 2000, baseline: 1000 })),
  );
});

// sokf-tests: six5536/ci-cache-s3:#st-3
test("a save past the bound deletes the archive and its baseline, and the next job starts cold", async () => {
  const objects = new Map([[toolsKey, "1000"]]);
  const run = await changedJob(objects, 2001);
  assert.equal(objects.has(toolsKey), false);
  assert.ok(!run.calls.some((call) => call.args[1] === "cp" && !call.args[2]?.startsWith("s3://")));
  const deleted = t("deletedPastBound", {
    name: "tools",
    key: toolsKey,
    size: 2001,
    limit: 2000,
    bound: t("boundMultiple", { multiple: 2, baseline: 1000 }),
  });
  assert.ok(run.lines.includes(`::notice::${deleted}`), run.lines.join("\n"));
  // The next job misses, builds the tools cold, and sets a new baseline.
  const next = await changedJob(objects, 1800);
  assert.ok(next.lines.includes(t("missed", { name: "tools", key: toolsKey })));
  assert.equal(objects.get(toolsKey), "1800");
});

test("a project's bound is a multiple of the baseline or a fixed size", async () => {
  assert.deepEqual(parseSettings("{}"), { bound: { multiple: 2 } });
  assert.deepEqual(parseSettings('{"bound": "3x"}'), { bound: { multiple: 3 } });
  assert.deepEqual(parseSettings('{"bound": "1.5x"}'), { bound: { multiple: 1.5 } });
  assert.deepEqual(parseSettings('{"bound": "4 GiB"}'), { bound: { bytes: 4 * 1024 ** 3 } });
  assert.deepEqual(parseSettings('{"bound": "800MB"}'), { bound: { bytes: 800e6 } });
  // A fixed bound applies to a cold save too, which writes no archive that the bound would
  // delete immediately.
  const run = scratch(memoryStore(new Map()));
  mkdirSync(join(run.dirs.workspace, ".config/ci-cache-s3"), { recursive: true });
  writeFileSync(
    join(run.dirs.workspace, ".config/ci-cache-s3/settings.project.json"),
    '{"bound": "999 B"}',
  );
  await restore("", run.context);
  mkdirSync(join(run.dirs.home, ".tools"), { recursive: true });
  await save(run.context);
  const notSaved = t("notSavedPastBound", {
    name: "tools",
    size: 1000,
    limit: 999,
    bound: t("boundFixed"),
  });
  assert.ok(run.lines.includes(`::notice::${notSaved}`), run.lines.join("\n"));
});

test("a malformed setting fails with a message that names the file, even without the store", async () => {
  const file = ".config/ci-cache-s3/settings.project.json";
  // The test compares only the start of each message, because the first message ends with a
  // reason given by the JSON parser.
  const cases: [string, string][] = [
    ["{", t("notJson", { reason: "" })],
    ["[]", t("notSettings")],
    ['{"limit": "3x"}', t("unknownSettings", { names: "limit" })],
    ['{"bound": 3}', t("invalidBound", { value: "3" })],
    ['{"bound": "1x"}', t("invalidBound", { value: '"1x"' })],
    ['{"bound": "big"}', t("invalidBound", { value: '"big"' })],
    ['{"bound": "0 GB"}', t("invalidBound", { value: '"0 GB"' })],
  ];
  for (const [text, reason] of cases) {
    assert.throws(
      () => parseSettings(text),
      (error: Error) => error.message.startsWith(t("fileError", { file, reason })),
      text,
    );
  }
  const run = scratch(() => ({}), { ...settingsEnv, CI_CACHE_S3_BUCKET: "" });
  mkdirSync(join(run.dirs.workspace, ".config/ci-cache-s3"), { recursive: true });
  writeFileSync(
    join(run.dirs.workspace, ".config/ci-cache-s3/settings.project.json"),
    '{"bound": "x"}',
  );
  const reason = t("invalidBound", { value: '"x"' });
  await assert.rejects(restore("", run.context), new Error(t("fileError", { file, reason })));
});

test("a save finds the key saved by another job since its restore, and uploads nothing", async () => {
  const objects = new Map([[toolsKey, "1000"]]);
  const etags = new Map<string, string>();
  const run = scratch(memoryStore(objects, etags));
  await restore("", run.context);
  mkdirSync(join(run.dirs.home, ".tools/mise/installs/node/26.13.1"), { recursive: true });
  // Another job uploads the key after this one's restore, in the same second.
  etags.set(toolsKey, '"another job"');
  objects.set(toolsKey, "900");
  run.calls.length = 0;
  await save(run.context);
  assert.ok(
    run.lines.includes(t("savedElsewhere", { name: "tools", key: toolsKey })),
    run.lines.join("\n"),
  );
  assert.equal(objects.get(toolsKey), "900");
  assert.ok(!run.calls.some((call) => call.args[1] === "cp" || call.args[1] === "rm"));
});

test("a save after a miss finds the key that another job wrote meanwhile, and uploads nothing", async () => {
  const objects = new Map<string, string>();
  const run = scratch(memoryStore(objects));
  await restore("", run.context);
  mkdirSync(join(run.dirs.home, ".tools"), { recursive: true });
  objects.set(toolsKey, "800");
  await save(run.context);
  assert.ok(run.lines.includes(t("savedElsewhere", { name: "tools", key: toolsKey })));
  assert.equal(objects.get(toolsKey), "800");
});

test("a broken archive that a save past a fixed bound would replace is deleted", async () => {
  const objects = new Map([[toolsKey, "500"]]);
  const run = scratch((call) =>
    call.command === "/usr/bin/tar" && call.args[0] === "-xpf"
      ? { status: 2, stderr: "broken" }
      : memoryStore(objects)(call),
  );
  mkdirSync(join(run.dirs.workspace, ".config/ci-cache-s3"), { recursive: true });
  writeFileSync(
    join(run.dirs.workspace, ".config/ci-cache-s3/settings.project.json"),
    '{"bound": "999 B"}',
  );
  await restore("", run.context);
  mkdirSync(join(run.dirs.home, ".tools"), { recursive: true });
  await save(run.context);
  assert.equal(objects.has(toolsKey), false);
  const deleted = t("deletedPastBound", {
    name: "tools",
    key: toolsKey,
    size: 1000,
    limit: 999,
    bound: t("boundFixed"),
  });
  assert.ok(run.lines.includes(`::notice::${deleted}`), run.lines.join("\n"));
});

test("a save uploads where the key holds the archive that its restore found", async () => {
  // The archive downloaded by the restore was written long before, by memoryStore's time of
  // writing.
  const objects = new Map([[toolsKey, "1000"]]);
  const run = await changedJob(objects, 1200);
  assert.ok(
    run.lines.includes(t("saved", { name: "tools", key: toolsKey, size: 1200, baseline: 1000 })),
  );
});

test("an archive whose baseline the store doesn't give is deleted past a fixed bound", async () => {
  const objects = new Map([[toolsKey, ""]]);
  const run = scratch(memoryStore(objects));
  mkdirSync(join(run.dirs.workspace, ".config/ci-cache-s3"), { recursive: true });
  writeFileSync(
    join(run.dirs.workspace, ".config/ci-cache-s3/settings.project.json"),
    '{"bound": "999 B"}',
  );
  await restore("", run.context);
  mkdirSync(join(run.dirs.home, ".tools/new"), { recursive: true });
  await save(run.context);
  assert.equal(objects.has(toolsKey), false);
});

test("a key that another job deletes between the restore's HEAD and its download counts as a miss", async () => {
  const objects = new Map([[toolsKey, "1000"]]);
  const store = memoryStore(objects);
  const run = scratch((call) => {
    if (call.args[1] === "cp" && call.args[2] === `s3://ci-cache/${toolsKey}`) {
      objects.delete(toolsKey);
    }
    return store(call);
  });
  await restore("", run.context);
  assert.ok(
    run.lines.includes(t("missed", { name: "tools", key: toolsKey })),
    run.lines.join("\n"),
  );
  mkdirSync(join(run.dirs.home, ".tools"), { recursive: true });
  await save(run.context);
  assert.equal(objects.get(toolsKey), "1000");
});
