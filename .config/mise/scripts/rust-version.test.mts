// Tests which versions of a workspace's Cargo.toml rust-version.mts lists and sets. The
// test workspace has no Cargo.lock, so the script doesn't run cargo.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { inTempFolder, testEnv } from "./lib/test-env.mts";

const script = fileURLToPath(new URL("rust-version.mts", import.meta.url));

// The text of a workspace manifest whose crates have the version `version`.
function manifest(version: string): string {
  return `[workspace.package]
version = "${version}"
rust-version = "1.90.0"

[workspace.dependencies]
demo-core = { path = "crates/lib/demo-core", version = "${version}" }
serde = { version = "1.0.0", features = ["derive"] }
toml = "0.9.0"
`;
}

// Runs the script with `args` in the folder `dir`, and returns its standard output.
function run(dir: string, args: string[]): string {
  const result = spawnSync(process.execPath, [script, ...args], {
    cwd: dir,
    encoding: "utf8",
    env: testEnv(dir),
  });
  assert.equal(result.status, 0, result.stderr);
  return result.stdout;
}

test("set and list cover the workspace's version and each dependency on its own crates, and no other version", () => {
  inTempFolder((dir) => {
    const path = join(dir, "Cargo.toml");
    writeFileSync(path, manifest("0.1.0"));
    run(dir, ["set", "0.2.0-rc.1"]);
    assert.equal(readFileSync(path, "utf8"), manifest("0.2.0-rc.1"));
    assert.equal(run(dir, ["list"]), "Cargo.toml 0.2.0-rc.1\nCargo.toml#demo-core 0.2.0-rc.1\n");
  });
});
