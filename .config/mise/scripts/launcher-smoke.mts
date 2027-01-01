// Packs the launcher and this machine's platform package, then runs the built
// program through the launcher.

import { spawnSync } from "node:child_process";
import type { SpawnSyncReturns } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, renameSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import process from "node:process";
import { catalogue } from "./lib/catalogue.mts";
import { packageFor, readManifest } from "./lib/launcher-packages.mts";

export const t = catalogue({
  error: "smoke: {{message}}",
  noStart: "failed to run {{command}}: {{reason}}",
  noPackage: "the launcher's optionalDependencies list no package under packages/ for {{platform}}",
  noBin: "packages/cli/package.json has no bin: add an entry for the command",
  buildFailed: "cargo build failed",
  packFailed: "npm pack failed: {{reason}}",
  fewTarballs: "npm pack wrote too few tarballs",
  tarFailed: "tar failed on {{file}}: {{reason}}",
  binaryFailed: "{{path}} --version exited with {{status}}",
  versionDiffers:
    'with --version, the launcher failed, or printed other text than the binary: "{{output}}"',
  statusDiffers:
    "with an unknown option, the binary exited with 0, or the launcher exited with {{status}} instead of the binary's status",
  passed: "smoke OK: {{version}}, directly and through the launcher",
});

// The time limit of each program, in milliseconds. It ends a hung program, because the
// test ignores the signals that would otherwise stop it.
const TIMEOUT = 120_000;

class Failure extends Error {}

// Throws an error instead of exiting, so that `main` removes what it staged.
function fail(message: string): never {
  throw new Failure(message);
}

function ignoreSignal(): void {
  // `main` explains why a signal does nothing.
}

function run(command: string, args: string[], cwd = "."): SpawnSyncReturns<string> {
  const shell = process.platform === "win32" && command === "npm";
  const result = spawnSync(command, args, {
    cwd,
    encoding: "utf8",
    shell,
    timeout: TIMEOUT,
    killSignal: "SIGKILL",
  });
  if (result.error !== undefined) {
    fail(t("noStart", { command, reason: result.error.message }));
  }
  return result;
}

function hostPackageDirectory(): string {
  const platform = `${process.platform}-${process.arch}`;
  return packageFor(platform) ?? fail(t("noPackage", { platform }));
}

function checkLauncher(
  launcherDirectory: string,
  hostDirectory: string,
  binary: string,
  base: string,
): void {
  const launcherName = readManifest(launcherDirectory).name;
  const hostName = readManifest(hostDirectory).name;
  const packed = run("npm", [
    "pack",
    `./${launcherDirectory}`,
    `./${hostDirectory}`,
    "--pack-destination",
    base,
  ]);
  if (packed.status !== 0) {
    fail(t("packFailed", { reason: packed.stderr }));
  }
  const tarballs = packed.stdout.trim().split("\n").slice(-2);
  const destinations = [launcherName, hostName].map((name) => join(base, "node_modules", name));
  for (const [index, tarball] of tarballs.entries()) {
    const destination = destinations[index] ?? fail(t("fewTarballs"));
    const scratch = `extract-${String(index)}`;
    mkdirSync(join(base, scratch));
    // tar gets a relative path, because GNU tar takes the colon in C:\ for the mark of
    // a remote host.
    const extracted = run("tar", ["-xzf", tarball, "-C", scratch], base);
    if (extracted.status !== 0) {
      fail(t("tarFailed", { file: tarball, reason: extracted.stderr }));
    }
    mkdirSync(dirname(destination), { recursive: true });
    renameSync(join(base, scratch, "package"), destination);
  }

  const launcher = join(destinations[0] ?? "", "bin", "cli.js");
  const direct = run(binary, ["--version"]);
  const viaLauncher = run(process.execPath, [launcher, "--version"]);
  if (viaLauncher.status !== 0 || viaLauncher.stdout !== direct.stdout) {
    fail(t("versionDiffers", { output: `${viaLauncher.stdout}${viaLauncher.stderr}` }));
  }
  const directBad = run(binary, ["--definitely-not-a-flag"]);
  const launcherBad = run(process.execPath, [launcher, "--definitely-not-a-flag"]);
  if (directBad.status === 0 || launcherBad.status !== directBad.status) {
    fail(t("statusDiffers", { status: String(launcherBad.status) }));
  }
}

function main(): void {
  const launcherDirectory = join("packages", "cli");
  const command = Object.keys(readManifest(launcherDirectory).bin ?? {})[0] ?? fail(t("noBin"));
  const binaryName = process.platform === "win32" ? `${command}.exe` : command;
  const hostDirectory = hostPackageDirectory();
  const staged = join(hostDirectory, "bin", binaryName);
  const stagedHere = !existsSync(staged);

  if (stagedHere) {
    const built = spawnSync("cargo", ["build", "--release", "--locked", "--bin", command], {
      stdio: "inherit",
    });
    if (built.status !== 0) {
      fail(t("buildFailed"));
    }
  }

  const signals = ["SIGINT", "SIGTERM"] as const;
  // A signal's default action would end the process before it removes the files. This code
  // is synchronous, so the handler never runs, and the signal is ignored while the files
  // exist. A Ctrl-C also goes to the running program, whose failure stops the test.
  for (const signal of signals) {
    process.on(signal, ignoreSignal);
  }
  let base: string | undefined;
  try {
    if (stagedHere) {
      mkdirSync(dirname(staged), { recursive: true });
      copyFileSync(join("target", "release", binaryName), staged);
    }
    base = mkdtempSync(join(tmpdir(), "launcher-smoke-"));
    const version = run(resolve(staged), ["--version"]);
    if (version.status !== 0) {
      fail(t("binaryFailed", { path: staged, status: String(version.status) }));
    }
    checkLauncher(launcherDirectory, hostDirectory, resolve(staged), base);
    console.log(t("passed", { version: version.stdout.trim() }));
  } finally {
    // The staged binary goes first, because the next run would test it if an error stopped
    // the cleanup.
    if (stagedHere) {
      rmSync(staged, { force: true });
    }
    if (base !== undefined) {
      // Windows can lock a program's file for a moment after the program ends.
      rmSync(base, { force: true, recursive: true, maxRetries: 5 });
    }
    for (const signal of signals) {
      process.off(signal, ignoreSignal);
    }
  }
}

if (import.meta.main) {
  try {
    main();
  } catch (error) {
    if (!(error instanceof Failure)) {
      throw error;
    }
    console.error(t("error", { message: error.message }));
    process.exitCode = 1;
  }
}
