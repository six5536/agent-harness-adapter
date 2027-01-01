// Tests how doc-files.mts tells a project's documents from its code.

import assert from "node:assert/strict";
import { test } from "node:test";
import { isDocument } from "./doc-files.mts";

test("a Markdown file is a document wherever it is", () => {
  assert.equal(isDocument("/CONTRIBUTING.md"), true);
  assert.equal(isDocument(".config/notes.md"), true);
});

test("a file under /knowledge/ is a document, with or without the leading slash", () => {
  assert.equal(isDocument("/knowledge/json/issue.schema.json"), true);
  assert.equal(isDocument("knowledge/manifest.sokf.yaml"), true);
});

test("a file under a pack's knowledge store is a document, with or without the leading slash", () => {
  assert.equal(isDocument("/.packs/@six5536/project-core/knowledge/manifest.sokf.yaml"), true);
  assert.equal(isDocument(".packs/@six5536/project-core/knowledge/json/x.json"), true);
});

test("any other file is code", () => {
  assert.equal(isDocument("/.config/mise/scripts/test-tiers/run-tests.mts"), false);
  assert.equal(isDocument("/knowledge.toml"), false);
  assert.equal(isDocument("knowledge"), false);
  assert.equal(isDocument("/.packs/@six5536/project-core/other.yaml"), false);
  assert.equal(isDocument("/.packs/@six5536/knowledge/x.json"), false);
  assert.equal(isDocument("/.packs/@six5536/project-core/files/knowledge/x.json"), false);
  assert.equal(isDocument("/src/knowledge/x.json"), false);
});
