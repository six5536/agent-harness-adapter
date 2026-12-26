// Runs an npm script, such as typecheck, lint, test, or build, in each package of the
// project's npm workspace that has the script, with `npm run <script> --workspaces
// --if-present`, so that each package checks, tests, and builds itself with its own
// settings.
//
// The packages are the folders that the `workspaces` field of the root package.json
// matches and that contain a package.json. The script reads the field as npm's
// @npmcli/map-workspaces does: as a list of patterns, or as the list `packages` of an
// object. It ignores a leading ./ or / of a pattern. A pattern with an odd number of
// leading ! leaves out the folders that it matches, unless a later positive pattern falls
// within it.
//
// Where the project has no root package.json, or the field matches no package, the
// script runs nothing and exits with 0, because npm fails with "No workspaces found!" in
// such a project. Otherwise it exits with npm's exit code. npm inherits the environment,
// such as the TEST_TIER of a test task.
//
// Usage: workspaces-run.mts <script>

import { existsSync, globSync, readFileSync, statSync } from "node:fs";
import { basename, join, matchesGlob } from "node:path";
import process from "node:process";
import { runNpmTool } from "./lib/npm-tool.mts";

const usage = "usage: workspaces-run.mts <script>";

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
    throw new TypeError(
      `the workspaces field of ${file} must be a list of paths and patterns, or an object with such a list in packages`,
    );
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
// sokf-implements: six5536/project-core:#tasks-12_ac-4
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

// sokf-implements: six5536/project-core:#tasks-12_ac-1
// sokf-implements: six5536/project-core:#tasks-12_ac-2
// sokf-implements: six5536/project-core:#tasks-12_ac-3
// sokf-implements: six5536/project-core:#tasks-12_ac-5
// Runs the script, which runs npm in the folder `root` with the environment `env`.
export function main(
  args: string[],
  root: string = process.cwd(),
  env: NodeJS.ProcessEnv = process.env,
): number {
  if (args.some((arg) => arg === "-h" || arg === "--help")) {
    console.log(usage);
    return 0;
  }
  const [script] = args;
  if (args.length !== 1 || script === "" || script.startsWith("-")) {
    console.error(usage);
    return 2;
  }
  let packages: string[];
  try {
    packages = workspacePackages(root);
  } catch (error) {
    console.error(`workspaces-run: ${error instanceof Error ? error.message : String(error)}`);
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
    console.error(`workspaces-run: npm didn't run: ${result.error.message}`);
    return 1;
  }
  return result.status ?? 1;
}

if (import.meta.main) {
  process.exit(main(process.argv.slice(2)));
}
