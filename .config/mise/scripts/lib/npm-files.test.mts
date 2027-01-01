// Tests lib/npm-files.mts on scratch projects in a temporary folder. Every package name is
// invented.

import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { lockFileOf, parse, staleEntries, t } from "./npm-files.mts";
import { inTempFolder } from "./test-env.mts";

// Writes each file of `files`, given by its path in the folder `root`, as JSON.
function write(root: string, files: Record<string, unknown>): void {
  for (const [path, value] of Object.entries(files)) {
    const file = join(root, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, JSON.stringify(value));
  }
}

function lockOf(packages: Record<string, unknown>): object {
  return { name: "demo", version: "1.2.3", lockfileVersion: 3, packages };
}

// The message for the entries `stale` of the lock file `lock`.
function messageFor(
  lock: string,
  stale: { folder: string; recorded: string; version: string }[],
): string {
  const entries = stale.map((entry) => t("staleEntry", { lock, ...entry })).join("\n");
  return t("refresh", { entries, lock });
}

test("a file with a byte order mark parses, and a file that doesn't parse is named", () => {
  assert.deepEqual(parse("package.json", '\uFEFF{ "name": "demo" }'), { name: "demo" });
  // The reason comes from the JSON parser.
  const start = t("notParsed", { path: "package.json", reason: "" });
  assert.throws(
    () => parse("package.json", "{ name: demo }"),
    (error) => error instanceof Error && error.message.startsWith(start),
  );
  assert.throws(() => parse("package.json", "[]"), {
    message: t("notObject", { path: "package.json" }),
  });
});

test("npm-shrinkwrap.json is the lock file of a project that has both, as in npm", () => {
  inTempFolder((root) => {
    assert.equal(lockFileOf(root), undefined);
    write(root, { "package-lock.json": lockOf({}) });
    assert.equal(lockFileOf(root), "package-lock.json");
    write(root, { "npm-shrinkwrap.json": lockOf({}) });
    assert.equal(lockFileOf(root), "npm-shrinkwrap.json");
  });
});

test("every entry whose version differs from its package.json is stale, in either lock file", () => {
  for (const lock of ["package-lock.json", "npm-shrinkwrap.json"]) {
    inTempFolder((root) => {
      write(root, {
        [lock]: lockOf({
          "": { version: "1.2.3" },
          "apps/web": { version: "2.0.0" },
          "packages/cli": { version: "0.1.0" },
          "packages/lib": { version: "1.2.3" },
        }),
        "apps/web/package.json": { name: "web", version: "2.1.0" },
        "packages/cli/package.json": { name: "cli", version: "1.2.3" },
        "packages/lib/package.json": { name: "lib", version: "1.2.3" },
      });
      assert.equal(
        staleEntries(root),
        messageFor(lock, [
          { folder: "apps/web", recorded: "2.0.0", version: "2.1.0" },
          { folder: "packages/cli", recorded: "0.1.0", version: "1.2.3" },
        ]),
      );
    });
  }
});

test("no entry is stale", async (context) => {
  const cases: [string, Record<string, unknown>][] = [
    ["in a project without a lock file", { "packages/cli/package.json": { version: "1.2.3" } }],
    [
      "where a package has its own version, and the lock file has it too",
      {
        "package-lock.json": lockOf({ "apps/web": { version: "0.0.0" } }),
        "apps/web/package.json": { name: "web", version: "0.0.0", private: true },
      },
    ],
    [
      "where a private package has no version",
      {
        "package-lock.json": lockOf({ "packages/tools": {} }),
        "packages/tools/package.json": { name: "tools", private: true },
      },
    ],
    [
      "where only the lock file or only the package.json has a version",
      {
        "package-lock.json": lockOf({ "packages/a": { version: "0.1.0" }, "packages/b": {} }),
        "packages/a/package.json": { name: "a" },
        "packages/b/package.json": { name: "b", version: "0.1.0" },
      },
    ],
    [
      "where the folder of the entry has no package.json",
      { "package-lock.json": lockOf({ "packages/removed": { version: "0.1.0" } }) },
    ],
    [
      "for an installed package, or a linked folder outside the project",
      {
        "project/package-lock.json": lockOf({
          "../outside": { version: "0.1.0" },
          "node_modules/a": { version: "0.1.0" },
          "packages/cli/node_modules/a": { version: "0.1.0" },
        }),
        "outside/package.json": { name: "outside", version: "1.2.3" },
        "project/node_modules/a/package.json": { name: "a", version: "1.2.3" },
        "project/packages/cli/node_modules/a/package.json": { name: "a", version: "1.2.3" },
      },
    ],
    [
      "in a lock file of lockfileVersion 1, which records no version of the packages",
      {
        "package-lock.json": {
          lockfileVersion: 1,
          dependencies: { cli: { version: "file:packages/cli" } },
        },
        "packages/cli/package.json": { name: "cli", version: "1.2.3" },
      },
    ],
    [
      "in a package-lock.json that npm ignores, because npm-shrinkwrap.json exists",
      {
        "npm-shrinkwrap.json": lockOf({ "packages/cli": { version: "1.2.3" } }),
        "package-lock.json": lockOf({ "packages/cli": { version: "0.1.0" } }),
        "packages/cli/package.json": { name: "cli", version: "1.2.3" },
      },
    ],
  ];
  for (const [title, files] of cases) {
    await context.test(title, () => {
      inTempFolder((folder) => {
        write(folder, files);
        const root = Object.keys(files).some((path) => path.startsWith("project/"))
          ? join(folder, "project")
          : folder;
        assert.equal(staleEntries(root), undefined);
      });
    });
  }
});
