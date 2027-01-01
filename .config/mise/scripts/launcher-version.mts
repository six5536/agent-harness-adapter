// Lists or sets the version in each npm package under packages/, and in the root lock
// file, where the project has one. The list fails if the lock file records an old version
// of a package.
//
// Usage: launcher-version.mts list | set <version>

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";
import { catalogue } from "./lib/catalogue.mts";
import { lockFileOf, staleEntries } from "./lib/npm-files.mts";

const t = catalogue({
  error: "launcher-version: {{message}}",
  noFields: "{{path}} must have a name and a version",
});

interface Manifest {
  name: string;
  version: string;
  optionalDependencies?: Record<string, string>;
}

const packagesDir = "packages";

function isManifest(value: unknown): value is Manifest {
  return typeof value === "object" && value !== null && "name" in value && "version" in value;
}

function manifestPaths(): string[] {
  return readdirSync(packagesDir)
    .map((name) => join(packagesDir, name, "package.json"))
    .filter((path) => existsSync(path));
}

function read(path: string): Manifest {
  const parsed: unknown = JSON.parse(readFileSync(path, "utf8"));
  if (!isManifest(parsed)) {
    throw new Error(t("noFields", { path }));
  }
  return parsed;
}

function list(): void {
  const stale = staleEntries();
  if (stale !== undefined) {
    throw new Error(stale);
  }
  for (const path of manifestPaths()) {
    const manifest = read(path);
    console.log(`${path} ${manifest.version}`);
    for (const [name, version] of Object.entries(manifest.optionalDependencies ?? {})) {
      console.log(`${path}#${name} ${version}`);
    }
  }
}

// Writes the version into each package.json without `npm version`, because that command
// doesn't change optionalDependencies, where the launcher must require its platform
// packages at the same version.
function set(version: string): void {
  for (const path of manifestPaths()) {
    const manifest = read(path);
    manifest.version = version;
    for (const name of Object.keys(manifest.optionalDependencies ?? {})) {
      if (manifest.optionalDependencies !== undefined) {
        manifest.optionalDependencies[name] = version;
      }
    }
    writeFileSync(path, `${JSON.stringify(manifest, null, 2)}\n`);
  }
  if (lockFileOf() !== undefined) {
    const npm = process.platform === "win32" ? "npm.cmd" : "npm";
    // Without --force, npm refuses to install a workspace that contains a platform package
    // for another platform. With --package-lock-only, --force otherwise only lets npm
    // accept a conflict of peer dependencies or an unsupported engine.
    const args = [
      "install",
      "--package-lock-only",
      "--force",
      "--ignore-scripts",
      "--no-audit",
      "--no-fund",
    ];
    const result = spawnSync(npm, args, { stdio: "inherit", shell: process.platform === "win32" });
    if (result.status !== 0) {
      process.exitCode = 1;
    }
  }
}

const [mode, version] = process.argv.slice(2);
try {
  if (mode === "set") {
    set(version);
  } else {
    list();
  }
} catch (error) {
  console.error(t("error", { message: error instanceof Error ? error.message : String(error) }));
  process.exitCode = 1;
}
