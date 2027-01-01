// Publishes the platform packages and then the launcher to npm, with the binaries
// from dist/, leaving out any version already published.

import { spawnSync } from "node:child_process";
import type { SpawnSyncOptions } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";
import { catalogue } from "./lib/catalogue.mts";
import {
  binaryName,
  platformOf,
  platformPackages,
  readManifest,
} from "./lib/launcher-packages.mts";
import type { Manifest } from "./lib/launcher-packages.mts";
import { cmdLine } from "./lib/npm-tool.mts";
import { olderLine } from "./lib/release-line.mts";
import type { OlderLine } from "./lib/release-line.mts";

export const t = catalogue({
  // The form of each error and of each other message of the task.
  line: "publish:launcher: {{message}}",
  disabled: "publishing is disabled here: {{reason}}",
  noBin: "packages/cli/package.json has no bin: add an entry for the command",
  noFolders:
    "the launcher's optionalDependencies list packages that have no folder under packages/, so add each folder, or remove its package from the list: {{packages}}",
  notBuilt: "{{path}} doesn't exist: build the platform's binary before you publish",
  alreadyPublished: "{{package}} is already published",
  olderLine:
    "{{package}} goes to the dist-tag {{tag}}, and latest stays unchanged, because {{higher}} is a higher release",
  publishFailed: "npm publish failed for {{package}}",
});

function fail(message: string): never {
  console.error(t("line", { message }));
  process.exit(1);
}

// Runs npm with the variables `extra` added to its environment. On Linux and macOS, npm
// starts without a shell, because dash, the sh of Debian and Ubuntu, doesn't pass on a
// variable whose name isn't a valid shell name, such as the token's variable. Windows
// needs a shell to start npm, because npm is a .cmd file there. The shell gets one command
// string, because Node.js warns about arguments passed with the shell option.
function npm(args: string[], inherit: boolean, extra: Record<string, string> = {}): number | null {
  const options: SpawnSyncOptions = {
    env: { ...process.env, ...extra },
    stdio: inherit ? "inherit" : "ignore",
  };
  return process.platform === "win32"
    ? spawnSync(cmdLine("npm", args), { ...options, shell: true }).status
    : spawnSync("npm", args, options).status;
}

function stageBinary(directory: string, manifest: Manifest, command: string): void {
  const platform = platformOf(manifest);
  const binary = binaryName(platform, command);
  const source = join("dist", platform, binary);
  if (!existsSync(source)) {
    fail(t("notBuilt", { path: source }));
  }
  const destination = join(directory, "bin", binary);
  mkdirSync(join(directory, "bin"), { recursive: true });
  copyFileSync(source, destination);
  chmodSync(destination, 0o755);
}

function olderLineOf(version: string): OlderLine | undefined {
  let older: OlderLine | undefined;
  try {
    older = olderLine(version);
  } catch (error) {
    fail(error instanceof Error ? error.message : String(error));
  }
  return older;
}

function main(): void {
  const disabled = process.env.PUBLISH_DISABLED ?? "";
  if (disabled !== "") {
    fail(t("disabled", { reason: disabled }));
  }

  const launcher = join("packages", "cli");
  const command = Object.keys(readManifest(launcher).bin ?? {}).at(0) ?? fail(t("noBin"));
  const { directories: platforms, missing } = platformPackages();
  if (missing.length > 0) {
    fail(t("noFolders", { packages: missing.join(", ") }));
  }
  const dryRun = process.env.PUBLISH_DRY_RUN === "true";
  const token = process.env.NPM_TOKEN ?? "";
  // npm reads the variable in `credentials` as its setting for the registry's token. The
  // token stays out of npm's arguments, because every user of the machine can read them. It
  // isn't in a temporary .npmrc either, because the task would have to delete that file even
  // after a failure or a signal.
  const credentials: Record<string, string> =
    token === "" ? {} : { "npm_config_//registry.npmjs.org/:_authToken": token };

  // The version tasks give every package the launcher's version, so that all of them go to
  // the same dist-tag.
  const { version } = readManifest(launcher);
  const older = olderLineOf(version);
  const tag = version.includes("-") ? "next" : (older?.distTag ?? "latest");

  // The launcher goes last, so that npm never offers a launcher whose platform packages are
  // missing.
  for (const directory of [...platforms, launcher]) {
    const manifest = readManifest(directory);
    const spec = `${manifest.name}@${manifest.version}`;
    // `npm view` runs without the token, so it doesn't find a restricted package. If npm
    // already has the version of such a package, `npm publish` fails.
    if (npm(["view", spec, "version"], false) === 0) {
      console.log(t("line", { message: t("alreadyPublished", { package: spec }) }));
    } else {
      if (directory !== launcher) {
        stageBinary(directory, manifest, command);
      }
      if (older !== undefined) {
        const values = { package: spec, tag, higher: older.higher };
        console.log(t("line", { message: t("olderLine", values) }));
      }
      const args = ["publish", `./${directory}`, "--tag", tag];
      if (dryRun) {
        args.push("--dry-run");
      }
      if (npm(args, true, credentials) !== 0) {
        fail(t("publishFailed", { package: spec }));
      }
    }
  }
}

if (import.meta.main) {
  main();
}
