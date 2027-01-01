// Tests release-line.mts in scratch repositories with release tags.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import { compareVersions, t } from "./release-line.mts";
import { inTempFolder, makeTaggedRepository, testEnv } from "./test-env.mts";

const module = import.meta.resolve("./release-line.mts");

// The result of the expression `call`, which uses the functions of release-line.mts, in a
// separate process in the folder `cwd`, because the functions use the process's folder and
// environment.
function evaluate(scratch: string, cwd: string, call: string): unknown {
  const code = `const { olderLine, releaseTags } = await import(${JSON.stringify(module)});
try {
  console.log(JSON.stringify(${call} ?? null));
} catch (error) {
  console.log(JSON.stringify(error.message));
}`;
  const run = spawnSync(process.execPath, ["--input-type=module", "--eval", code], {
    cwd,
    env: testEnv(scratch),
    encoding: "utf8",
  });
  assert.equal(run.status, 0, run.stderr);
  return JSON.parse(run.stdout);
}

// Runs `body` with a function that evaluates an expression in a repository with the tags `tags`.
function inRepository(tags: string[], body: (call: (code: string) => unknown) => void): void {
  inTempFolder((scratch) => {
    const repo = join(scratch, "repo");
    mkdirSync(repo);
    makeTaggedRepository(scratch, repo, tags);
    body((code) => evaluate(scratch, repo, code));
  });
}

test("versions sort as semantic versions", () => {
  const sorted = ["v1.0.0", "v0.10.0", "v0.2.0", "v1.0.0-rc.2", "v1.0.0-rc.10"].toSorted(
    compareVersions,
  );
  assert.deepEqual(sorted, ["v0.2.0", "v0.10.0", "v1.0.0-rc.2", "v1.0.0-rc.10", "v1.0.0"]);
  assert.equal(compareVersions("v1.2.3", "1.2.3+build-5"), 0);
});

test("the release tags are those of the repository or of the given git folder, by version", () => {
  inRepository(["v0.10.0", "v0.9.0", "v1.0.0-rc.1", "v1", "vim", "0.3.0"], (call) => {
    const tags = ["v0.9.0", "v0.10.0", "v1.0.0-rc.1"];
    assert.deepEqual(call("releaseTags()"), tags);
    assert.deepEqual(call('releaseTags(".git")'), tags);
  });
});

test("the user's setting of git's columns hides no release tag", () => {
  inTempFolder((scratch) => {
    makeTaggedRepository(scratch, scratch, ["v0.2.2", "v0.3.0"]);
    writeFileSync(join(testEnv(scratch).HOME, ".gitconfig"), "[column]\n\tui = always\n");
    assert.deepEqual(evaluate(scratch, scratch, "releaseTags()"), ["v0.2.2", "v0.3.0"]);
  });
});

test("a release below a higher release gets the higher release and its line's dist-tag", () => {
  inRepository(["v0.2.1", "v0.2.2", "v0.10.0", "v0.9.0", "v1.0.0-rc.1"], (call) => {
    const older = { higher: "v0.10.0", distTag: "release-0.2.x" };
    for (const version of ["0.2.2", "v0.2.2", "0.2.1", "0.2.2+build-5"]) {
      assert.deepEqual(call(`olderLine("${version}")`), older, version);
    }
    // A rerun of an earlier release of the highest line.
    assert.deepEqual(call('olderLine("0.9.9")'), { ...older, distTag: "release-0.9.x" });
  });
});

test("the highest release, a prerelease, and a release without tags to compare get nothing", () => {
  inRepository(["v0.2.2", "v0.3.0", "v0.4.0-rc.1"], (call) => {
    for (const version of ["0.3.0", "v0.3.0", "0.3.1", "0.2.3-rc.1"]) {
      assert.equal(call(`olderLine("${version}")`), null, version);
    }
  });
  inRepository([], (call) => {
    assert.equal(call('olderLine("0.1.0")'), null);
  });
});

test("a release outside a repository fails with git's reason, and doesn't pass as the latest", () => {
  inTempFolder((scratch) => {
    const message = evaluate(scratch, scratch, 'olderLine("0.1.0")');
    const [start = ""] = t("noTags", { reason: "|" }).split("|");
    assert.ok(typeof message === "string");
    assert.ok(message.startsWith(start), message);
    assert.match(message, /not a git repository/u);
  });
});
