// Reads the npm packages under packages/, and finds the launcher's platform packages
// among them, for the scripts that build, test, and publish the packages.

import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

export interface Manifest {
  name: string;
  version: string;
  bin?: Record<string, string>;
  os?: string[];
  cpu?: string[];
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
    throw new Error(`${directory}/package.json has no name or version`);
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
