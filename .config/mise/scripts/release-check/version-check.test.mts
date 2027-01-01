// Tests the comparison of version-check.mts. Every name in the tests is invented.

import assert from "node:assert/strict";
import { test } from "node:test";
import { t, versionProblem } from "./version-check.mts";

function versions(entries: Record<string, string>): Map<string, string> {
  return new Map(Object.entries(entries));
}

test("a given version that no task reports is a problem", () => {
  const problem = versionProblem(versions({}), "1.2.3");
  assert.equal(problem, t("noVersion", { expected: "1.2.3" }));
});

test("no given version and no reported version is no problem", () => {
  assert.equal(versionProblem(versions({})), undefined);
});

test("versions that agree are no problem, with and without a given version", () => {
  const reported = versions({ "Cargo.toml": "1.2.3", "package.json": "1.2.3" });
  assert.equal(versionProblem(reported), undefined);
  assert.equal(versionProblem(reported, "1.2.3"), undefined);
});

test("versions that differ are listed with their files", () => {
  const reported = versions({ "Cargo.toml": "1.2.3", "package.json": "1.2.4" });
  assert.deepEqual(versionProblem(reported)?.split("\n"), [
    t("differ"),
    t("version", { file: "Cargo.toml", version: "1.2.3" }),
    t("version", { file: "package.json", version: "1.2.4" }),
  ]);
});

test("a given version that differs from the reported ones is a problem", () => {
  const problem = versionProblem(versions({ "Cargo.toml": "1.2.3" }), "1.3.0") ?? "";
  assert.ok(problem.startsWith(`${t("differFrom", { expected: "1.3.0" })}\n`), problem);
});
