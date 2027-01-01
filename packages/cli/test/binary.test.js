"use strict";

const assert = require("node:assert");
const { spawnSync } = require("node:child_process");
const { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const { test } = require("node:test");
const {
  t,
  packagesFrom,
  commandName,
  selectPackage,
  binaryName,
  sourceInstall,
  resolveBinary,
  exitCode,
} = require("../lib/binary");

const optional = {
  "@example/tool-linux-x64": "1.0.0",
  "@example/tool-linux-arm64": "1.0.0",
  "@example/tool-darwin-x64": "1.0.0",
  "@example/tool-darwin-arm64": "1.0.0",
  "@example/tool-win32-x64": "1.0.0",
  "unrelated-package": "1.0.0",
};
const packages = packagesFrom(optional);
const supported = "linux-x64, linux-arm64, darwin-x64, darwin-arm64, win32-x64";
const source = { repository: "https://example.com/acme/tool.git", version: "1.2.3" };
const install = sourceInstall("tool", source);

const fakeResolve = (spec) => `/modules/${spec}`;
const missingResolve = () => {
  throw new Error("Cannot find module");
};

test("each of the five platforms selects its package", () => {
  for (const [platform, arch] of [
    ["linux", "x64"],
    ["linux", "arm64"],
    ["darwin", "x64"],
    ["darwin", "arm64"],
    ["win32", "x64"],
  ]) {
    assert.strictEqual(
      selectPackage(platform, arch, packages),
      `@example/tool-${platform}-${arch}`,
    );
  }
});

test("a package that names no platform is ignored", () => {
  assert.strictEqual(Object.keys(packages).length, 5);
});

test("an unsupported platform selects nothing", () => {
  assert.strictEqual(selectPackage("win32", "arm64", packages), null);
});

test("the command name is the first key of bin", () => {
  assert.strictEqual(commandName({ tool: "bin/cli.js" }), "tool");
});

test("the binary has .exe only on Windows", () => {
  assert.strictEqual(binaryName("linux", "tool"), "tool");
  assert.strictEqual(binaryName("win32", "tool"), "tool.exe");
});

test("resolveBinary returns the path inside the platform package", () => {
  assert.strictEqual(
    resolveBinary("win32", "x64", fakeResolve, packages, "tool"),
    "/modules/@example/tool-win32-x64/bin/tool.exe",
  );
});

test("an unsupported platform gives an error that names it", () => {
  assert.throws(() => resolveBinary("win32", "arm64", () => "unused", packages, "tool", source), {
    message: t("noPlatform", { command: "tool", platform: "win32-arm64", supported, install }),
  });
});

test("a missing platform package gives an error that names it", () => {
  assert.throws(() => resolveBinary("linux", "x64", missingResolve, packages, "tool", source), {
    message: t("noPackage", { command: "tool", package: "@example/tool-linux-x64", install }),
  });
});

// sokf-tests: six5536/rust-cli-npm:#st-1
test("each error offers an install of the same version from the project's repository", () => {
  const command =
    /cargo install --locked --git https:\/\/example\.com\/acme\/tool\.git --tag v1\.2\.3 tool$/u;
  assert.throws(
    () => resolveBinary("win32", "arm64", () => "unused", packages, "tool", source),
    command,
  );
  assert.throws(
    () => resolveBinary("linux", "x64", missingResolve, packages, "tool", source),
    command,
  );
});

test("the install from source gives cargo a URL for each form of the repository", () => {
  const github = "https://github.com/acme/tool";
  for (const { repository, url } of [
    {
      repository: { type: "git", url: `git+${github}.git`, directory: "packages/cli" },
      url: `${github}.git`,
    },
    { repository: `git+${github}.git`, url: `${github}.git` },
    { repository: github, url: github },
    { repository: `${github}#main`, url: github },
    { repository: `${github}/tree/main/packages/cli`, url: github },
    { repository: "git+ssh://git@github.com/acme/tool.git", url: `${github}.git` },
    { repository: "git@github.com:acme/tool.git", url: `${github}.git` },
    { repository: "github:acme/tool", url: github },
    { repository: "acme/tool", url: github },
    {
      repository: "git+https://example.com/acme/tool.git#main",
      url: "https://example.com/acme/tool.git",
    },
  ]) {
    assert.strictEqual(
      sourceInstall("tool", { repository, version: "1.2.3" }),
      `cargo install --locked --git ${url} --tag v1.2.3 tool`,
    );
  }
});

test("without an https address of the repository, the install asks the user for its address", () => {
  const ssh = "git+ssh://git@example.com/acme/tool.git";
  for (const repository of [undefined, null, {}, "", "gitlab:acme/tool", ssh]) {
    assert.strictEqual(
      sourceInstall("tool", { repository, version: "1.2.3" }),
      t("unknownRepository", {
        install: "cargo install --locked --git REPOSITORY --tag v1.2.3 tool",
        placeholder: "REPOSITORY",
        command: "tool",
      }),
    );
  }
});

test("exitCode forwards a normal exit status", () => {
  assert.strictEqual(exitCode({ status: 2, signal: null }), 2);
});

test("a process stopped by a signal exits with 128 plus its number", () => {
  assert.strictEqual(exitCode({ status: null, signal: "SIGINT" }, { SIGINT: 2 }), 130);
});

test("an unknown signal or a null status exits with 1", () => {
  assert.strictEqual(exitCode({ status: null, signal: "SIGNOPE" }, {}), 1);
});

// The launcher is plain JavaScript, so no type check finds a wrong key or placeholder.
test("each error of resolveBinary has a value for each placeholder of its message", () => {
  for (const [platform, arch] of [
    ["win32", "arm64"],
    ["linux", "x64"],
  ]) {
    assert.throws(
      () => resolveBinary(platform, arch, missingResolve, packages, "tool", { version: "1.2.3" }),
      (error) => !/\{\{|undefined/u.test(error.message),
    );
  }
});

// The next test writes a binary without the executable bit, so that the binary can't start.
const skip = process.platform === "win32" ? "Windows has no executable bit" : false;

test("a binary that can't start gives an error with the command and the cause", { skip }, () => {
  const scratch = mkdtempSync(join(tmpdir(), "launcher-"));
  try {
    for (const folder of ["bin", "lib"]) {
      cpSync(join(__dirname, "..", folder), join(scratch, folder), { recursive: true });
    }
    const name = `@example/tool-${process.platform}-${process.arch}`;
    const manifest = { bin: { tool: "bin/cli.js" }, optionalDependencies: { [name]: "1.0.0" } };
    writeFileSync(join(scratch, "package.json"), JSON.stringify(manifest));
    const bin = join(scratch, "node_modules", name, "bin");
    mkdirSync(bin, { recursive: true });
    writeFileSync(join(bin, "tool"), "not executable", { mode: 0o644 });
    const result = spawnSync(process.execPath, [join(scratch, "bin", "cli.js")], {
      encoding: "utf8",
    });
    assert.strictEqual(result.status, 1, result.stderr);
    assert.ok(
      result.stderr.startsWith(t("noStart", { command: "tool", reason: "" })),
      result.stderr,
    );
    assert.match(result.stderr, /EACCES/u);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});
