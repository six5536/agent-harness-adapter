// Reads the npm packages under packages/, and finds the launcher's platform packages
// among them, for the scripts that build, clean, test, and publish the packages.

import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { catalogue } from "./catalogue.mts";

const t = catalogue({
  noFields: "{{path}} must have a name and a version",
});

export interface Manifest {
  name: string;
  version: string;
  bin?: Record<string, string>;
  // npm accepts a single value as a string or as a list.
  os?: string | string[];
  cpu?: string | string[];
  optionalDependencies?: Record<string, string>;
}

export interface PlatformPackages {
  // The folder of each platform package, in the order of the launcher's list.
  directories: string[];
  // The name of each package on the launcher's list that has no folder.
  missing: string[];
}

function parse(directory: string): unknown {
  return JSON.parse(readFileSync(join(directory, "package.json"), "utf8"));
}

function isManifest(value: unknown): value is Manifest {
  return typeof value === "object" && value !== null && "name" in value && "version" in value;
}

export function readManifest(directory: string): Manifest {
  const parsed = parse(directory);
  if (!isManifest(parsed)) {
    throw new Error(t("noFields", { path: join(directory, "package.json") }));
  }
  return parsed;
}

// The name in the folder's package.json, or undefined where the folder has no
// package.json, or the file has no name.
function nameOf(directory: string): unknown {
  if (!existsSync(join(directory, "package.json"))) {
    return undefined;
  }
  const parsed = parse(directory);
  return typeof parsed === "object" && parsed !== null && "name" in parsed
    ? parsed.name
    : undefined;
}

// The platform of a package, such as linux-x64, from the os and the cpu in its package.json.
// A platform package contains one binary, so a package with several values of os or cpu has
// the name of no platform.
export function platformOf(manifest: Manifest): string {
  return [manifest.os, manifest.cpu].map((value) => [value ?? []].flat().join("")).join("-");
}

// The file name of the command's binary for `platform`, such as linux-x64.
export function binaryName(platform: string, command: string): string {
  return platform.startsWith("win32-") ? `${command}.exe` : command;
}

// Finds the folder of each package listed in the launcher's optionalDependencies. Any
// other package under packages/ isn't a platform package, even one with an os and a cpu,
// such as the addon of a Node.js binding, because the launcher never runs its binary.
export function platformPackages(packages = "packages"): PlatformPackages {
  const folders = new Map(
    readdirSync(packages)
      .map((entry) => join(packages, entry))
      .map((directory) => [nameOf(directory), directory]),
  );
  const result: PlatformPackages = { directories: [], missing: [] };
  const launcher = readManifest(join(packages, "cli"));
  for (const name of Object.keys(launcher.optionalDependencies ?? {})) {
    const directory = folders.get(name);
    if (directory === undefined) {
      result.missing.push(name);
    } else {
      result.directories.push(directory);
    }
  }
  return result;
}

// The folder of the platform package for `platform`, such as linux-x64, or undefined
// without one.
export function packageFor(platform: string, packages = "packages"): string | undefined {
  return platformPackages(packages).directories.find(
    (directory) => platformOf(readManifest(directory)) === platform,
  );
}
