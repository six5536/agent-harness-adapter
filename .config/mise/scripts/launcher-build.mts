// Builds the release binary for one Rust target, and copies it to dist/<platform> and
// to the bin/ folder of the platform's package under packages/. On the host's
// platform, it then runs the smoke tests.
//
// Usage: launcher-build.mts <rust-target> <platform>

import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";
import { platformPackages, readManifest } from "./lib/launcher-packages.mts";

function fail(message: string): never {
  console.error(`build: ${message}`);
  process.exit(1);
}

function run(command: string, args: string[]): void {
  const result = spawnSync(command, args, { stdio: "inherit" });
  if (result.status !== 0) {
    fail(`${command} ${args.join(" ")} failed`);
  }
}

const target = process.argv.at(2);
const platform = process.argv.at(3);
if (target === undefined || platform === undefined) {
  fail("usage: launcher-build.mts <rust-target> <platform>");
}

const command =
  Object.keys(readManifest(join("packages", "cli")).bin ?? {}).at(0) ?? fail("no bin");
const binary = target.includes("windows") ? `${command}.exe` : command;
const musl = target.endsWith("-musl");

// sokf-implements: six5536/rust-cli-npm:#clinpm-2_ac-2
// sokf-implements: six5536/rust-cli-npm:#clinpm-2_ac-3
run("rustup", ["target", "add", target]);
run("cargo", [
  musl ? "zigbuild" : "build",
  "--release",
  "--locked",
  "--target",
  target,
  "--bin",
  command,
]);

const built = join("target", target, "release", binary);
// sokf-implements: six5536/rust-cli-npm:#clinpm-2_ac-4
if (musl) {
  const headers = spawnSync("readelf", ["-l", built], { encoding: "utf8" });
  if (headers.stdout.includes("program interpreter")) {
    fail(`${built} is dynamically linked, but it should be a static musl build`);
  }
}

mkdirSync(join("dist", platform), { recursive: true });
copyFileSync(built, join("dist", platform, binary));

// sokf-implements: six5536/rust-cli-npm:#clinpm-2_ac-6
// sokf-implements: six5536/rust-cli-npm:#clinpm-2_ac-7
const packageDirectory = platformPackages().directories.find((directory) => {
  const manifest = readManifest(directory);
  return `${manifest.os?.join("") ?? ""}-${manifest.cpu?.join("") ?? ""}` === platform;
});
if (packageDirectory === undefined) {
  fail(`the launcher's optionalDependencies list no package under packages/ for ${platform}`);
}
mkdirSync(join(packageDirectory, "bin"), { recursive: true });
copyFileSync(built, join(packageDirectory, "bin", binary));
chmodSync(join(packageDirectory, "bin", binary), 0o755);

// sokf-implements: six5536/rust-cli-npm:#clinpm-2_ac-5
// Only the host's own binary can run here.
if (platform === `${process.platform}-${process.arch}`) {
  run("mise", ["run", "-q", "test:smoke"]);
}
