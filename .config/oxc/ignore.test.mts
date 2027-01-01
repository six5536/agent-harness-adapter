// Tests the patterns read by ignore.mts from the packs' files in ignore.d/ and from the
// project's list, and checks that oxfmt and oxlint, with the project's settings, leave out
// the files listed by a pack's file.

import assert from "node:assert/strict";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { runNpmTool } from "../mise/scripts/lib/npm-tool.mts";
import { testEnv } from "../mise/scripts/lib/test-env.mts";
import { extraIgnorePatterns, t } from "./ignore.mts";

const root = join(import.meta.dirname, "..", "..");

// Runs `body` with a new temporary folder, which it then removes.
function withFolder(body: (folder: string) => void): void {
  // The folder is in a scratch folder, which also contains the home folder of the
  // environment of a test, so that the tools check no file of the home folder.
  const scratch = mkdtempSync(join(tmpdir(), "oxc-ignore-"));
  const folder = join(scratch, "project");
  try {
    mkdirSync(folder);
    body(folder);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

// Writes `text` to the file `path` of `folder`, and creates the file's folders.
function write(folder: string, path: string, text: string): void {
  mkdirSync(dirname(join(folder, path)), { recursive: true });
  writeFileSync(join(folder, path), text);
}

test("without ignore.d/ and the project's list, there are no extra patterns", () => {
  withFolder((folder) => {
    assert.deepEqual(extraIgnorePatterns(folder), []);
  });
});

test("the patterns of each .json file in ignore.d/ come in the order of the names, before the project's", () => {
  withFolder((folder) => {
    write(folder, "ignore.d/b-pack.json", '["b/**"]');
    write(folder, "ignore.d/a-pack.json", '["a/**", "a.txt"]');
    write(folder, "ignore.d/notes.txt", "not a list");
    write(folder, "ignore.project.json", '["archive/**"]');
    assert.deepEqual(extraIgnorePatterns(folder), ["a/**", "a.txt", "b/**", "archive/**"]);
  });
});

test("a hidden file and a folder in ignore.d/ add no pattern", () => {
  withFolder((folder) => {
    write(folder, "ignore.d/pack.json", '["a/**"]');
    write(folder, "ignore.d/._pack.json", "\u0000\u0005binary");
    mkdirSync(join(folder, "ignore.d", "folder.json"));
    assert.deepEqual(extraIgnorePatterns(folder), ["a/**"]);
  });
});

test("an empty ignore.d/ adds no pattern to the project's", () => {
  withFolder((folder) => {
    mkdirSync(join(folder, "ignore.d"));
    write(folder, "ignore.project.json", '["archive/**"]');
    assert.deepEqual(extraIgnorePatterns(folder), ["archive/**"]);
  });
});

test("a file that isn't a JSON list of strings fails with the file's path", () => {
  for (const [path, text] of [
    ["ignore.d/pack.json", '{"patterns": ["a/**"]}'],
    ["ignore.d/pack.json", '["a/**", 1]'],
    ["ignore.d/pack.json", "[not json"],
    ["ignore.project.json", '"archive/**"'],
    ["ignore.project.json", "[not json"],
  ]) {
    withFolder((folder) => {
      write(folder, path, text);
      assert.throws(
        () => extraIgnorePatterns(folder),
        (error: unknown) =>
          error instanceof Error &&
          error.message.startsWith(t("notList", { file: join(folder, path) })),
        `${path}: ${text}`,
      );
    });
  }
});

// The paths, relative to the project's root, of the project's settings of oxfmt and oxlint,
// and of the module of the message catalogues, imported by ignore.mts.
const settings = [
  "oxfmt.config.mts",
  "oxlint.config.mts",
  ".config/oxc/oxfmt.base.json",
  ".config/oxc/oxlint.base.json",
  ".config/oxc/ignore.mts",
  ".config/mise/scripts/lib/catalogue.mts",
];

// Runs `body` with a temporary project that has the project's settings of oxfmt and
// oxlint, a Markdown file that oxfmt would change, and a script that fails oxlint, both
// in vendor/.
function withProject(body: (folder: string) => void): void {
  withFolder((folder) => {
    for (const path of settings) {
      mkdirSync(dirname(join(folder, path)), { recursive: true });
      copyFileSync(join(root, path), join(folder, path));
    }
    write(folder, "vendor/page.md", "#  Page\n*  item\n");
    write(folder, "vendor/script.js", "debugger;\n");
    body(folder);
  });
}

function oxfmt(folder: string): ReturnType<typeof runNpmTool> {
  return runNpmTool("oxfmt", ["--check", "."], {
    cwd: folder,
    env: testEnv(dirname(folder)),
    timeout: 60_000,
  });
}

function oxlint(folder: string): ReturnType<typeof runNpmTool> {
  return runNpmTool("oxlint", ["--disable-nested-config"], {
    cwd: folder,
    env: testEnv(dirname(folder)),
    timeout: 60_000,
  });
}

// sokf-tests: six5536/project-core:#st-51
test("oxfmt and oxlint leave out the files that a pack's file in ignore.d/ lists", () => {
  withProject((folder) => {
    const formatBefore = oxfmt(folder);
    assert.equal(formatBefore.error, undefined, "oxfmt didn't run");
    assert.notEqual(formatBefore.status, 0, "oxfmt passed the file before the pattern");
    const lintBefore = oxlint(folder);
    assert.equal(lintBefore.error, undefined, "oxlint didn't run");
    assert.notEqual(lintBefore.status, 0, "oxlint passed the file before the pattern");

    write(folder, ".config/oxc/ignore.d/pack.json", '["vendor/**"]\n');
    const format = oxfmt(folder);
    assert.equal(format.status, 0, `${format.stdout}${format.stderr}`);
    const lint = oxlint(folder);
    assert.equal(lint.status, 0, `${lint.stdout}${lint.stderr}`);
  });
});

test("oxfmt and oxlint fail with the path of a pack's file that isn't a list", () => {
  withProject((folder) => {
    write(folder, ".config/oxc/ignore.d/pack.json", '{"patterns": ["vendor/**"]}\n');
    // The path alone doesn't show that oxfmt refused the file, because oxfmt also prints
    // the path of each file that it finds unformatted.
    const message = t("notList", { file: join("ignore.d", "pack.json") });
    for (const result of [oxfmt(folder), oxlint(folder)]) {
      assert.equal(result.error, undefined);
      assert.notEqual(result.status, 0);
      const output = `${result.stdout}${result.stderr}`;
      assert.ok(output.includes(message), output);
    }
  });
});
