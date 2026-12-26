// Publishes the platform packages and then the launcher to npm, with the binaries
// from dist/, leaving out any version already published.

import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";
import { platformPackages, readManifest } from "./lib/launcher-packages.mts";
import type { Manifest } from "./lib/launcher-packages.mts";

function fail(message: string): never {
  console.error(`publish:launcher: ${message}`);
  process.exit(1);
}

// Runs npm with the variables `extra` added to its environment. On Linux and macOS, npm
// starts without a shell, because dash, the sh of Debian and Ubuntu, doesn't pass on a
// variable whose name isn't a valid shell name, such as the token's variable. Windows
// needs a shell to start npm, because npm is a .cmd file there.
function npm(args: string[], inherit: boolean, extra: Record<string, string> = {}): number | null {
  const shell = process.platform === "win32";
  const stdio = inherit ? "inherit" : "ignore";
  return spawnSync("npm", args, { env: { ...process.env, ...extra }, shell, stdio }).status;
}

// sokf-implements: six5536/rust-cli-npm:#clinpm-5_ac-3
// sokf-implements: six5536/rust-cli-npm:#clinpm-5_ac-4
function stageBinary(directory: string, manifest: Manifest, command: string): void {
  const platform = manifest.os?.join("") ?? "";
  const binary = platform === "win32" ? `${command}.exe` : command;
  const source = join("dist", `${platform}-${manifest.cpu?.join("") ?? ""}`, binary);
  if (!existsSync(source)) {
    fail(`${source} wasn't built`);
  }
  const destination = join(directory, "bin", binary);
  mkdirSync(join(directory, "bin"), { recursive: true });
  copyFileSync(source, destination);
  chmodSync(destination, 0o755);
}

// sokf-implements: six5536/rust-cli-npm:#clinpm-5_ac-6
const disabled = process.env.PUBLISH_DISABLED ?? "";
if (disabled !== "") {
  fail(`publishing is disabled here: ${disabled}`);
}

const launcher = join("packages", "cli");
const command =
  Object.keys(readManifest(launcher).bin ?? {}).at(0) ?? fail("the launcher has no bin");
// sokf-implements: six5536/rust-cli-npm:#clinpm-5_ac-9
const { directories: platforms, missing } = platformPackages();
// sokf-implements: six5536/rust-cli-npm:#clinpm-5_ac-10
if (missing.length > 0) {
  fail(
    `the launcher's optionalDependencies list packages that have no folder under packages/: ${missing.join(", ")}`,
  );
}
const dryRun = process.env.PUBLISH_DRY_RUN === "true";
const token = process.env.NPM_TOKEN ?? "";
// npm reads the variable in `credentials` as its setting for the registry's token. The
// token stays out of npm's arguments, because every user of the machine can read them.
// sokf-implements: six5536/rust-cli-npm:#clinpm-5_ac-11
const credentials: Record<string, string> =
  token === "" ? {} : { "npm_config_//registry.npmjs.org/:_authToken": token };

// sokf-implements: six5536/rust-cli-npm:#clinpm-5_ac-1
for (const directory of [...platforms, launcher]) {
  const manifest = readManifest(directory);
  const spec = `${manifest.name}@${manifest.version}`;
  // sokf-implements: six5536/rust-cli-npm:#clinpm-5_ac-2
  if (npm(["view", spec, "version"], false) === 0) {
    console.log(`publish:launcher: ${spec} is already published`);
  } else {
    if (directory !== launcher) {
      stageBinary(directory, manifest, command);
    }
    // sokf-implements: six5536/rust-cli-npm:#clinpm-5_ac-5
    const tag = manifest.version.includes("-") ? "next" : "latest";
    const args = ["publish", `./${directory}`, "--tag", tag];
    // sokf-implements: six5536/rust-cli-npm:#clinpm-5_ac-7
    if (dryRun) {
      args.push("--dry-run");
    }
    // sokf-implements: six5536/rust-cli-npm:#clinpm-5_ac-8
    if (npm(args, true, credentials) !== 0) {
      fail(`npm publish failed for ${spec}`);
    }
  }
}
