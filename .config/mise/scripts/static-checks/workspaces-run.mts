// Runs an npm script, such as lint or test, in each package of the project's npm workspace
// that has the script, so that each package checks, tests, builds, and cleans itself with its
// own settings.
//
// Usage: workspaces-run.mts <script>
//
// - The script finds the packages as npm's @npmcli/map-workspaces does. Rejected: `npm query
//   .workspace`, because it finds no packages before `npm install`.
// - Where the workspace has no package, the script exits with 0, because npm fails there with
//   "No workspaces found!". Otherwise it exits with npm's exit code.

import { existsSync, globSync, readFileSync, statSync } from "node:fs";
import { basename, join, matchesGlob } from "node:path";
import process from "node:process";
import { catalogue } from "../lib/catalogue.mts";
import { runNpmTool } from "../lib/npm-tool.mts";

export const t = catalogue({
  usage: "usage: workspaces-run.mts <script>",
  failed: "workspaces-run: {{reason}}",
  notList:
    "the workspaces field of {{file}} must be a list of paths and patterns, or an object with such a list in packages",
  noNpm: "workspaces-run: npm didn't run: {{reason}}",
});

// The patterns of the `workspaces` field of the root package.json in the folder `root`,
// or none where the file or the field is missing. npm reads the field as a list of paths
// and glob patterns, or as an object whose list `packages` contains them.
export function workspacePatterns(root: string): string[] {
  const file = join(root, "package.json");
  if (!existsSync(file)) {
    return [];
  }
  const manifest: unknown = JSON.parse(readFileSync(file, "utf8"));
  const field =
    typeof manifest === "object" && manifest !== null && "workspaces" in manifest
      ? manifest.workspaces
      : undefined;
  if (field === undefined) {
    return [];
  }
  const workspaces =
    typeof field === "object" && field !== null && !Array.isArray(field) && "packages" in field
      ? field.packages
      : field;
  if (!Array.isArray(workspaces) || !workspaces.every((item) => typeof item === "string")) {
    throw new TypeError(t("notList", { file }));
  }
  return workspaces;
}

// The pattern `pattern` without its leading ! and its leading ./ or /, and whether it
// is a negation, which an odd number of leading ! makes it, as in npm.
function readPattern(pattern: string): { glob: string; negated: boolean } {
  const marks = /^!+/u.exec(pattern)?.[0].length ?? 0;
  return {
    glob: pattern.slice(marks).replace(/^\.?\/+/u, ""),
    negated: marks % 2 === 1,
  };
}

// The positive patterns of the workspace, and the negations that still apply: npm drops
// a negation where a later positive pattern falls within it.
export function workspaceGlobs(patterns: string[]): { include: string[]; exclude: string[] } {
  const include: string[] = [];
  let exclude: string[] = [];
  for (const pattern of patterns) {
    const { glob, negated } = readPattern(pattern);
    if (negated) {
      exclude.push(glob);
    } else {
      exclude = exclude.filter((negation) => !matchesGlob(glob, negation));
      include.push(glob);
    }
  }
  return { include, exclude };
}

// The folders, relative to `root` and with / as the separator, that the patterns of the
// workspace match, and that contain a package.json, sorted. The search skips each folder
// named node_modules, as npm does.
export function workspacePackages(root: string): string[] {
  const { include, exclude } = workspaceGlobs(workspacePatterns(root));
  const folders = new Set(
    include.flatMap((glob) =>
      globSync(glob, { cwd: root, exclude: (path) => basename(path) === "node_modules" }).map(
        (folder) => folder.replaceAll("\\", "/"),
      ),
    ),
  );
  return [...folders]
    .filter((folder) => !folder.split("/").includes("node_modules"))
    .filter((folder) => !exclude.some((negation) => matchesGlob(folder, negation)))
    .filter((folder) => {
      const manifest = join(root, folder, "package.json");
      return existsSync(manifest) && statSync(manifest).isFile();
    })
    .toSorted();
}

// Runs the script, which runs npm in the folder `root` with the environment `env`.
export function main(
  args: string[],
  root: string = process.cwd(),
  env: NodeJS.ProcessEnv = process.env,
): number {
  if (args.some((arg) => arg === "-h" || arg === "--help")) {
    console.log(t("usage"));
    return 0;
  }
  const [script] = args;
  if (args.length !== 1 || script === "" || script.startsWith("-")) {
    console.error(t("usage"));
    return 2;
  }
  let packages: string[];
  try {
    packages = workspacePackages(root);
  } catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    console.error(t("failed", { reason }));
    return 1;
  }
  if (packages.length === 0) {
    return 0;
  }
  const result = runNpmTool("npm", ["run", script, "--workspaces", "--if-present"], {
    cwd: root,
    env,
    stdio: "inherit",
  });
  if (result.error !== undefined) {
    console.error(t("noNpm", { reason: result.error.message }));
    return 1;
  }
  return result.status ?? 1;
}

if (import.meta.main) {
  process.exit(main(process.argv.slice(2)));
}
