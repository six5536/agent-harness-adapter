// Reads the package.json files and the root lock file of a project, for the scripts that
// set, check, or publish the versions of its npm packages.

import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { catalogue } from "./catalogue.mts";

export const t = catalogue({
  notParsed: "{{path}} isn't valid JSON: {{reason}}",
  notObject: "{{path}} doesn't contain a JSON object",
  staleEntry:
    "{{lock}} records the version {{recorded}} for {{folder}}, but {{folder}}/package.json has the version {{version}}",
  refresh:
    "{{entries}}\nTo update {{lock}}, run: npm install --package-lock-only --ignore-scripts\nIf npm refuses a workspace package for another platform, add --force.",
});

// The lock files that npm reads at the root of a project. Where both exist, npm reads
// and updates only the first, except that `npm version` writes the root's version to both.
export const lockFiles: readonly string[] = ["npm-shrinkwrap.json", "package-lock.json"];

// Parses the text of a JSON file, and accepts a byte order mark, as npm does.
export function parse(path: string, text: string): object {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text.replace(/^\uFEFF/u, ""));
  } catch (error) {
    throw new Error(t("notParsed", { path, reason: String(error) }), { cause: error });
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    throw new Error(t("notObject", { path }));
  }
  return parsed;
}

// The lock file that npm uses in the folder `root`, or undefined without one.
export function lockFileOf(root = "."): string | undefined {
  return lockFiles.find((name) => existsSync(join(root, name)));
}

function versionOf(value: unknown): string | undefined {
  return typeof value === "object" &&
    value !== null &&
    "version" in value &&
    typeof value.version === "string"
    ? value.version
    : undefined;
}

// Whether the key of an entry in a lock file is the folder of one of the project's own
// packages, such as packages/cli. The key of the root package is empty. The key of an
// installed package contains node_modules, and that of a linked folder outside the project
// starts with "..".
function isProjectFolder(key: string): boolean {
  const parts = key.split("/");
  return key !== "" && parts[0] !== ".." && !parts.includes("node_modules");
}

// Returns a message that lists each entry of the root lock file whose version differs from
// the one in the package.json of the entry's folder, or undefined where none differs. The
// entry is compared with its own package.json, not with the version of the release, because
// a workspace package, such as a private web app, can have its own version. The
// function skips an entry whose folder has no package.json, and an entry or a package.json
// without a version, as a private package can be.
export function staleEntries(root = "."): string | undefined {
  const lock = lockFileOf(root);
  if (lock === undefined) {
    return undefined;
  }
  const parsed = parse(lock, readFileSync(join(root, lock), "utf8"));
  // A lock file of lockfileVersion 1 has no `packages`, and records no version of a
  // workspace package.
  const packages: unknown = "packages" in parsed ? parsed.packages : undefined;
  const stale = Object.entries(packages ?? {}).flatMap(([folder, entry]) => {
    const recorded = versionOf(entry);
    const manifest = join(root, folder, "package.json");
    if (!isProjectFolder(folder) || recorded === undefined || !existsSync(manifest)) {
      return [];
    }
    const version = versionOf(parse(`${folder}/package.json`, readFileSync(manifest, "utf8")));
    return version === undefined || version === recorded
      ? []
      : [t("staleEntry", { lock, folder, recorded, version })];
  });
  return stale.length === 0 ? undefined : t("refresh", { entries: stale.join("\n"), lock });
}
