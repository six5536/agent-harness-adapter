// Tests launcher-packages.mts on a temporary packages/ folder.

import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { binaryName, packageFor, platformPackages } from "./launcher-packages.mts";
import { writeLauncher, writePackage, writePlatformPackage } from "./launcher-scratch.mts";
import { inTempFolder } from "./test-env.mts";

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

test("the package for a platform has exactly the platform's os and cpu", () => {
  inTempFolder((project) => {
    const names = ["tool-darwin-universal", "tool-darwin-arm64"];
    writeLauncher(
      project,
      names.map((name) => `@example/${name}`),
    );
    writePackage(project, "tool-darwin-universal", {
      name: "@example/tool-darwin-universal",
      version: "1.2.3",
      os: ["darwin"],
      cpu: ["x64", "arm64"],
    });
    const arm = writePlatformPackage(project, "tool-darwin-arm64", "darwin-arm64");
    const packages = join(project, "packages");
    assert.equal(packageFor("darwin-arm64", packages), arm);
    assert.equal(packageFor("darwin-x64", packages), undefined);
  });
});

test("the package for a platform is found where its os and cpu are strings", () => {
  inTempFolder((project) => {
    writeLauncher(project, ["@example/tool-linux-x64"]);
    const linux = writePackage(project, "tool-linux-x64", {
      name: "@example/tool-linux-x64",
      version: "1.2.3",
      os: "linux",
      cpu: "x64",
    });
    assert.equal(packageFor("linux-x64", join(project, "packages")), linux);
  });
});

test("the binary has .exe only for Windows", () => {
  assert.equal(binaryName("win32-x64", "tool"), "tool.exe");
  assert.equal(binaryName("darwin-arm64", "tool"), "tool");
});
