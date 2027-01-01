// The patterns of the files left out by oxlint and oxfmt in addition to their base's.
// A pack whose tool writes files that the format check must leave as written lists
// their patterns in .config/oxc/ignore.d/<PACK>.json, a file named after the pack, so
// that no pack edits a file of another pack. The project lists its own patterns in
// .config/oxc/ignore.project.json, which no pack supplies. Each file contains a JSON list
// of glob patterns, relative to the repository root, such as ["archive/**"].
//
// The header check, lint-headers.mts, leaves out the same files, and those matched by its
// own lists in .config/headers/, which have the same names and form.

import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { catalogue } from "../mise/scripts/lib/catalogue.mts";

export const t = catalogue({
  notList: "{{file}} must contain a JSON list of glob patterns",
  notJson: "{{file}} must contain a JSON list of glob patterns: {{reason}}",
});

function isPatternList(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === "string");
}

// The patterns of the file `file`. Where the file doesn't parse as JSON, or isn't a list
// of strings, the function throws an Error that gives the file's path.
function readPatterns(file: string): string[] {
  const text = readFileSync(file, "utf8");
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    throw new Error(t("notJson", { file, reason }), { cause: error });
  }
  if (!isPatternList(value)) {
    throw new Error(t("notList", { file }));
  }
  return value;
}

// The patterns of each .json file in `folder`/ignore.d/, in the order of the files' names,
// and then those of `folder`/ignore.project.json. A folder or file that doesn't exist adds
// no pattern. The function skips a hidden entry of ignore.d/, such as an editor's lock
// file, and an entry that isn't a file, so that a stray entry doesn't stop the tools.
export function extraIgnorePatterns(folder: string = import.meta.dirname): string[] {
  const dropIns = join(folder, "ignore.d");
  const files = existsSync(dropIns)
    ? readdirSync(dropIns)
        .filter((name) => !name.startsWith(".") && name.endsWith(".json"))
        .toSorted()
        .map((name) => join(dropIns, name))
        .filter((file) => statSync(file, { throwIfNoEntry: false })?.isFile() === true)
    : [];
  const project = join(folder, "ignore.project.json");
  if (existsSync(project)) {
    files.push(project);
  }
  return files.flatMap((file) => readPatterns(file));
}
