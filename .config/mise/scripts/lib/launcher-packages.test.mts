// Tests launcher-packages.mts on a temporary packages/ folder.

import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { platformPackages } from "./launcher-packages.mts";
import { writeLauncher, writePackage, writePlatformPackage } from "./launcher-scratch.mts";
import { inTempFolder } from "./test-env.mts";

// sokf-tests: six5536/rust-cli-npm:#clinpm-2_ac-7
// sokf-tests: six5536/rust-cli-npm:#clinpm-3_ac-6
// sokf-tests: six5536/rust-cli-npm:#clinpm-5_ac-9
test("only the packages listed by the launcher are platform packages, in the list's order", () => {
  inTempFolder((project) => {
    writeLauncher(project, ["@example/tool-linux-x64", "@example/tool-darwin-arm64"]);
    writePlatformPackage(project, "example-node-linux-x64", "linux-x64");
    const mac = writePlatformPackage(project, "tool-darwin-arm64", "darwin-arm64");
    const linux = writePlatformPackage(project, "tool-linux-x64", "linux-x64");
    assert.deepEqual(platformPackages(join(project, "packages")), {
      directories: [linux, mac],
      missing: [],
    });
  });
});

test("a listed package is found by its name, whatever its folder", () => {
  inTempFolder((project) => {
    writeLauncher(project, ["@example/tool-linux-x64"]);
    const other = writePackage(project, "linux", { name: "@example/tool-linux-x64" });
    writePackage(project, "tool-linux-x64", { name: "@example/other" });
    assert.deepEqual(platformPackages(join(project, "packages")).directories, [other]);
  });
});

// sokf-tests: six5536/rust-cli-npm:#clinpm-5_ac-10
test("a listed package without a folder is missing", () => {
  inTempFolder((project) => {
    writeLauncher(project, ["@example/tool-linux-x64", "@example/tool-darwin-arm64"]);
    const linux = writePlatformPackage(project, "tool-linux-x64", "linux-x64");
    assert.deepEqual(platformPackages(join(project, "packages")), {
      directories: [linux],
      missing: ["@example/tool-darwin-arm64"],
    });
  });
});

test("an entry of packages/ without a package.json, or without a name in the file, is skipped", () => {
  inTempFolder((project) => {
    writeLauncher(project, ["@example/tool-linux-x64"]);
    const packages = join(project, "packages");
    mkdirSync(join(packages, "empty"));
    writeFileSync(join(packages, "README.md"), "# Packages\n");
    writePackage(project, "nameless", { private: true });
    const linux = writePlatformPackage(project, "tool-linux-x64", "linux-x64");
    assert.deepEqual(platformPackages(packages), { directories: [linux], missing: [] });
  });
});

test("a launcher without optionalDependencies has no platform packages", () => {
  inTempFolder((project) => {
    writePackage(project, "cli", { name: "@example/tool", version: "1.2.3" });
    writePlatformPackage(project, "tool-linux-x64", "linux-x64");
    assert.deepEqual(platformPackages(join(project, "packages")), { directories: [], missing: [] });
  });
});
