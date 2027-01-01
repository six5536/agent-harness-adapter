// Tests lint-headers.mts, on texts and in a scratch git repository.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { join } from "node:path";
import { describe, test } from "node:test";
import { hasHeader, listFiles, needsHeader, t } from "./lint-headers.mts";
import { inScratch, runScript } from "../lib/shell-scratch.mts";

const script = join(import.meta.dirname, "lint-headers.mts");

describe("a header is a comment before the code", () => {
  for (const [what, file, text] of [
    ["a line comment", "a.mts", "// Adds two numbers.\nexport {};\n"],
    ["a block comment", "a.ts", "/**\n * Adds two numbers.\n */\nexport {};\n"],
    ["a doc comment of a Rust module", "a.rs", "//! Adds two numbers.\nfn main() {}\n"],
    [
      "a comment after a wrapped attribute of Rust",
      "a.rs",
      "#![allow(\n    dead_code,\n    unused\n)]\n//! Adds two numbers.\nfn main() {}\n",
    ],
    ["a comment after a shebang", "a.sh", "#!/bin/sh\n# Adds two numbers.\nset -eu\n"],
    ["a comment after a lint's directive", "a.js", "/* eslint-disable */\n// Adds numbers.\n"],
    ["a comment that starts with a lint's name", "a.mts", "// oxlint rules of the project.\n"],
    ["a comment after `use client`", "a.tsx", '"use client";\n\n// Shows two numbers.\n'],
    ["a docstring of a Python module", "a.py", '"""Adds two numbers."""\n\nimport os\n'],
    ["a docstring after a shebang", "a.py", "#!/usr/bin/env python3\n'''\nAdds numbers.\n'''\n"],
    ["a comment with CRLF line endings", "a.mts", "// Adds two numbers.\r\nexport {};\r\n"],
  ] as const) {
    test(`${what} is a header`, () => {
      assert.ok(hasHeader(file, text));
    });
  }
  for (const [what, file, text] of [
    ["code alone", "a.mts", "export {};\n"],
    ["a comment after the code", "a.mts", "export {};\n// Adds two numbers.\n"],
    ["an attribute of Rust alone", "a.rs", "#![allow(\n    dead_code\n)]\nfn main() {}\n"],
    ["a shebang", "a.sh", "#!/usr/bin/env bash\nset -eu\n"],
    ["a string after the code", "a.py", 'import os\n"""Adds two numbers."""\n'],
    ["a string in code", "a.py", 'print("Adds two numbers.")\n'],
    ["a lint's directive", "a.sh", "#!/bin/sh\n# shellcheck disable=SC2086\nset -eu\n"],
    ["a licence", "a.rs", "// SPDX-License-Identifier: MIT\nfn main() {}\n"],
  ] as const) {
    test(`${what} is no header`, () => {
      assert.ok(!hasHeader(file, text));
    });
  }
  test("an empty file needs none", () => {
    assert.ok(hasHeader("a.py", "\n"));
  });
});

test("tests, configuration files, pakf's copies, and other languages need no header", () => {
  for (const file of ["a.mts", "src/a.rs", "scripts/a.sh", "a.py"]) {
    assert.ok(needsHeader(file), file);
  }
  for (const file of [
    "a.test.mts",
    "tests/a.rs",
    "src/parser/tests.rs",
    "test_a.py",
    "a_test.py",
    "conftest.py",
    ".eslintrc.js",
    ".config/vitest/vitest.project.mts",
    "vite.config.ts",
    "env.d.ts",
    ".pakf/packs/@six5536/rust/base/files/a.sh",
    "a.json",
  ]) {
    assert.ok(!needsHeader(file), file);
  }
});

test("git's own rules apply to the patterns, for tracked and for new files", () => {
  const text = "export {};\n";
  const files = Object.fromEntries(
    ["archive/.b/x.ts", "gen/sub/y.gen.ts", "out/z.ts", "src/a.ts"].flatMap((file) => [
      [file, text],
      [`new/${file}`, text],
    ]),
  );
  const listed = inScratch(files, (dir, env) => {
    const git = (args: string[]): { status: number; stdout: string } => {
      const result = spawnSync("git", args, { cwd: dir, env, encoding: "utf8" });
      return { status: result.status ?? 1, stdout: result.stdout };
    };
    assert.equal(git(["add", "archive", "gen", "out", "src"]).status, 0);
    const ignored = ["archive/**", "new/archive/**", "*.gen.ts", "out/"];
    return listFiles((_command, args) => git(args), ignored);
  });
  assert.equal(listed.status, 0);
  assert.deepEqual(listed.files.filter((file) => file.endsWith(".ts")).toSorted(), [
    "new/src/a.ts",
    "src/a.ts",
  ]);
});

test("the lint names each file without a header, old or new, and fails", () => {
  const result = inScratch(
    { "good.mts": "// Does good work.\n", "src/bad one.mts": "export {};\n" },
    (dir, env) => runScript(script, [], dir, env),
  );
  assert.equal(result.status, 1);
  assert.equal(result.stderr.trim(), t("noHeader", { file: "src/bad one.mts" }));
});

test("the lint passes where git ignores the file without a header", () => {
  const result = inScratch({ ".gitignore": "dist/\n", "dist/a.js": "x();\n" }, (dir, env) =>
    runScript(script, [], dir, env),
  );
  assert.equal(result.status, 0, result.stderr);
});

test("outside a git repository the lint fails, and says that it needs one", () => {
  const result = inScratch({}, (dir, env) => runScript(script, [], dir, env), false);
  assert.notEqual(result.status, 0);
  assert.ok(result.stderr.includes(t("noList")), result.stderr);
});
