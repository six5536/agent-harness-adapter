// Fails for each source file of the project that doesn't start with a header, the comment
// that says what the file is for. It checks only that the header exists, because no script
// can judge what it says.
//
// The check leaves out tests, configuration files, declaration files, and the files that
// match a pattern in the lists of .config/oxc/ or .config/headers/. Both folders have a
// list ignore.d/<PACK>.json for each pack that needs one, and the project's own list,
// ignore.project.json. The lists of .config/oxc/ apply to the format and the lint too, and
// those of .config/headers/ only to this check, such as for files written by a generator.
//
// Usage: lint-headers.mts

import { readFileSync } from "node:fs";
import path from "node:path";
import process from "node:process";
import { extraIgnorePatterns } from "../../../oxc/ignore.mts";
import { catalogue } from "../lib/catalogue.mts";
import { isRegularFile, nulFields, spawnRunner } from "../lib/shell-files.mts";
import type { Listing, Runner } from "../lib/shell-files.mts";

export const t = catalogue({
  noList:
    "`git ls-files` failed. The header check uses it to list the files, so it runs only in a git repository that git can read.",
  noHeader:
    "{{file}} has no header. Start it with a comment whose first sentence says what the file is for.",
});

const slashComments = new Set([
  ".cjs",
  ".cts",
  ".js",
  ".jsx",
  ".mjs",
  ".mts",
  ".rs",
  ".ts",
  ".tsx",
]);
const hashComments = new Set([".bash", ".py", ".sh"]);

// The paths of the files that need no header: pakf's own copies of the packs' files, tests,
// configuration files, and declaration files. A project doesn't edit pakf's copies, and the
// titles of the tests say what they check.
const exempt = [
  /^\.pakf\//u,
  /\.(?:test|spec)\.[a-z]+$/u,
  /(?:^|\/)(?:tests|__tests__)(?:\/|\.rs$)/u,
  /(?:^|\/)(?:test_[^/]*|[^/]*_test|conftest)\.py$/u,
  /\.(?:config|project)\.[a-z]+$/u,
  /(?:^|\/)\.[^/]+rc\.[a-z]+$/u,
  /\.d\.[cm]?ts$/u,
];

// The start of a comment for a tool, or of a copyright or license notice. Neither tells a
// reader what the file is for.
const directive =
  /^(?:@ts-|biome-|(?:eslint|oxlint)-(?:disable|enable|env)|prettier-|shellcheck |sokf[:-]|SPDX-|Copyright|-\*-|<reference)/u;

// Whether a file with the path `file`, as git prints it, is of a kind that needs a header.
export function needsHeader(file: string): boolean {
  const extension = path.posix.extname(file);
  return (
    (slashComments.has(extension) || hashComments.has(extension)) &&
    !exempt.some((pattern) => pattern.test(file))
  );
}

// The docstring that the Python module `text` starts with, after any comments, or "".
function docstring(text: string): string {
  const found = /^(?:[^\S\n]*(?:#[^\n]*)?\n)*[rRuU]?("""|'''|"|')([\s\S]*?)\1/u.exec(text);
  return found?.[2] ?? "";
}

// The text of each line of the comments that `text` starts with, without the marks of the
// comments.
function leadingComment(text: string, hash: boolean): string[] {
  const found: string[] = [];
  let inBlock = false;
  // The number of brackets still open in an inner attribute of Rust, which can take several
  // lines.
  let brackets = 0;
  for (const raw of text.replace(/^\uFEFF/u, "").split(/\r?\n/u)) {
    const line = raw.trim();
    if (!inBlock && (brackets > 0 || (!hash && line.startsWith("#![")))) {
      brackets += line.split("[").length - line.split("]").length;
    } else if (inBlock) {
      found.push(line.replace(/\*\/.*$/u, "").replace(/^\*+/u, ""));
      inBlock = !line.includes("*/");
    } else if (hash ? line.startsWith("#") : line.startsWith("//")) {
      // A shebang isn't a comment for a reader.
      if (!line.startsWith("#!")) found.push(line.replace(/^(?:#+|\/\/[/!]?)/u, ""));
    } else if (!hash && line.startsWith("/*")) {
      found.push(line.replace(/^\/\*+!?/u, "").replace(/\*\/.*$/u, ""));
      inBlock = !line.includes("*/");
    } else if (line !== "" && !line.startsWith("#!") && !/^["']use [a-z]+["'];?$/u.test(line)) {
      // The code starts here. A shebang and a directive such as "use client" can come
      // before the header, as an inner attribute of Rust can.
      break;
    }
  }
  return found.map((line) => line.trim());
}

// Whether `text`, the content of the file at `file`, starts with a header. An empty file
// needs none.
export function hasHeader(file: string, text: string): boolean {
  if (text.trim() === "") return true;
  const extension = path.posix.extname(file);
  const comment = leadingComment(text, hashComments.has(extension));
  if (extension === ".py") {
    comment.push(...docstring(text.replace(/^\uFEFF/u, "").replaceAll("\r\n", "\n")).split("\n"));
  }
  return comment.some((line) => /\p{L}+\s+\p{L}+/u.test(line) && !directive.test(line));
}

// The files that git tracks or would add, without those that match `ignored`. git itself
// applies the patterns, because oxfmt and oxlint read them as git does.
export function listFiles(run: Runner, ignored: string[]): Listing {
  const patterns = ignored.map((pattern) => `--exclude=${pattern}`);
  const list = ["ls-files", "-z"];
  const listed = run(
    "git",
    [...list, "--cached", "--others", "--exclude-standard", ...patterns],
    true,
  );
  if (listed.status !== 0) return { status: listed.status, files: [] };
  // The patterns above leave out only untracked files.
  const tracked =
    patterns.length === 0
      ? { status: 0, stdout: "" }
      : run("git", [...list, "--cached", "--ignored", ...patterns], true);
  if (tracked.status !== 0) return { status: tracked.status, files: [] };
  const left = new Set(nulFields(tracked.stdout));
  // The index lists a file of a merge conflict once for each of its stages.
  const files = [...new Set(nulFields(listed.stdout))].filter((file) => !left.has(file));
  return { status: 0, files };
}

// Prints each file without a header, and returns the exit status.
export function lintHeaders(run: Runner, ignored: string[]): number {
  const listed = listFiles(run, ignored);
  if (listed.status !== 0) {
    console.error(t("noList"));
    return listed.status;
  }
  const missing = listed.files.filter(
    (file) =>
      needsHeader(file) && isRegularFile(file) && !hasHeader(file, readFileSync(file, "utf8")),
  );
  for (const file of missing) console.error(t("noHeader", { file }));
  return missing.length === 0 ? 0 : 1;
}

if (import.meta.main) {
  const own = path.join(import.meta.dirname, "..", "..", "..", "headers");
  process.exitCode = lintHeaders(spawnRunner, [
    ...extraIgnorePatterns(),
    ...extraIgnorePatterns(own),
  ]);
}
