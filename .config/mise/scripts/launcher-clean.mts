// Deletes the copies of the binaries that launcher-build.mts makes in dist/<platform> and in
// the bin/ folder of each platform package, and each of these folders that is then empty.
//
// Usage: launcher-clean.mts
//
// The script deletes only the binaries, never a whole folder with its content, because the
// project's own tasks also write to dist/, and a package can contain files tracked by git.

import { existsSync, lstatSync, readdirSync, realpathSync, rmSync, rmdirSync } from "node:fs";
import { dirname, isAbsolute, join, relative, sep } from "node:path";
import process from "node:process";
import { catalogue } from "./lib/catalogue.mts";
import {
  binaryName,
  platformOf,
  platformPackages,
  readManifest,
} from "./lib/launcher-packages.mts";

export const t = catalogue({
  error: "clean:launcher: {{message}}",
  outside: "{{path}} is in a folder outside the project, so the task keeps it: delete it by hand",
});

// The path of each copy that the builds of the listed platforms can have made, or none
// where the project has no launcher yet, or the launcher has no command.
function copies(): string[] {
  const launcher = join("packages", "cli");
  if (!existsSync(join(launcher, "package.json"))) {
    return [];
  }
  const command = Object.keys(readManifest(launcher).bin ?? {}).at(0);
  if (command === undefined) {
    return [];
  }
  return platformPackages().directories.flatMap((directory) => {
    const platform = platformOf(readManifest(directory));
    const binary = binaryName(platform, command);
    return [join("dist", platform, binary), join(directory, "bin", binary)];
  });
}

// Whether the folder `folder` is inside the project after every link in its path is resolved.
function insideProject(folder: string): boolean {
  const path = relative(realpathSync("."), realpathSync(folder));
  return !isAbsolute(path) && path.split(sep).at(0) !== "..";
}

// Deletes the file `path`, and its folder where no other file is left in it. Keeps a folder
// that is a link, because a developer made it. Throws an error where a link leads the path out
// of the project.
function deleteCopy(path: string): void {
  const folder = dirname(path);
  if (!insideProject(folder)) {
    throw new Error(t("outside", { path }));
  }
  rmSync(path);
  if (!lstatSync(folder).isSymbolicLink() && readdirSync(folder).length === 0) {
    rmdirSync(folder);
  }
}

function isMissing(error: unknown): boolean {
  return error instanceof Error && "code" in error && error.code === "ENOENT";
}

function report(error: unknown): void {
  console.error(t("error", { message: error instanceof Error ? error.message : String(error) }));
  process.exitCode = 1;
}

function main(): void {
  for (const path of copies().filter((copy) => existsSync(copy))) {
    try {
      deleteCopy(path);
    } catch (error) {
      // mise runs the members of clean in parallel, so a project's own member can delete
      // dist/ at the same time.
      if (!isMissing(error)) {
        report(error);
      }
    }
  }
}

if (import.meta.main) {
  try {
    main();
  } catch (error) {
    report(error);
  }
}
