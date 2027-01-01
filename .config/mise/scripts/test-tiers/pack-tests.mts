// Runs the tests of a pack with `node --test`. In a project that syncs the packs, it
// runs them only while the project's copy of a file of the pack's code differs from
// the pack, because the pack repository tests each pack before any project syncs it.
// `PACK_TESTS` runs them at any time: `all` for every pack, or a comma-separated list
// of pack ids. A task that skips the tests says so, and why. A pack with no base
// recorded by pakf, as in a public mirror, runs its tests, because nothing then shows
// that its files are the ones tested by the pack repository. An edit to an editable
// file, which a pack declares for a project to fill in, runs no tests, but a conflict
// in an editable file or a deletion of one does.
//
// Give a pack's test task no `sources`, because mise compares them with its last run on
// the machine, not with the files tested by the pack repository.
//
// Usage: pack-tests.mts <pack id> <argument of node --test>...

import { spawnSync } from "node:child_process";
import process from "node:process";
import { catalogue } from "../lib/catalogue.mts";
import { isDocument } from "../lib/doc-files.mts";
import { runNpmTool } from "../lib/npm-tool.mts";

export const t = catalogue({
  usage: "usage: pack-tests.mts <pack id> <argument of node --test>...",
  failed: "pack-tests: {{reason}}",
  notList: "the report isn't a list of packs",
  badEntry: "an entry of the report has no name or no list of files",
  badFile: "a file of {{pack}} has no path or no state",
  badKind: "the file {{path}} of {{pack}} has a kind that isn't a string",
  unknownPacks:
    "PACK_TESTS contains {{ids}}, which pakf status doesn't report: set PACK_TESTS to all, or to a comma-separated list of pack ids",
  noBase: "{{task}}: runs the tests of {{pack}}, because pakf records no base for the pack.",
  skipped:
    "{{task}}: skipped the tests of {{pack}}, because no file of its code differs from the pack. Set PACK_TESTS={{pack}} to run them.",
  skippedEditable:
    "{{task}}: skipped the tests of {{pack}}, because no file of its code differs from the pack other than the editable {{files}}. Set PACK_TESTS={{pack}} to run them.",
  noReport: "pakf failed to report the state of the files of {{pack}}: {{reason}}",
  ended: "it ended with {{status}}",
  noStart: "pack-tests: node --test didn't start: {{reason}}",
  stopped: "pack-tests: node --test stopped on {{signal}}",
});

type Env = Record<string, string | undefined>;

export interface PackReport {
  name: string;
  files: PackFile[];
}

// A file of a pack in the report, with its kind where pakf gives one: pakf 0.2.0 gives
// each file a kind, such as `file` or `editable`, and pakf 0.1.1 none.
export interface PackFile {
  path: string;
  state: string;
  kind?: string;
}

export type PackTests = { run: true; note?: string } | { run: false; skipped: string };

// The states of a file that differs from its base, whatever its acceptance, because an
// accepted edit is code that differs too. An accepted file whose content matches its
// base is `unchanged`, and a file shadowed by a higher pack is listed separately,
// under `shadowed`.
const DIFFERS = new Set(["edited", "conflicted", "deleted"]);

// Whether a file is an edited editable file. The edit is the project's content, which
// belongs to no pack, and the pack's tests read their fixtures, so the edit runs no
// tests. A conflict in an editable file, or a deletion of one, still differs from the
// pack.
export function isEditableEdit(file: PackFile): boolean {
  return file.kind === "editable" && file.state === "edited";
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

// The entries of `pakf status --json`, each with the name of its pack and the path, the
// state, and the kind of each file that differs from its base or has an acceptance.
export function parseReport(text: string): PackReport[] {
  const report: unknown = JSON.parse(text);
  if (!Array.isArray(report)) {
    throw new TypeError(t("notList"));
  }
  return report.map((entry: unknown) => {
    if (!isRecord(entry) || typeof entry.name !== "string" || !Array.isArray(entry.files)) {
      throw new TypeError(t("badEntry"));
    }
    const { name } = entry;
    const files = entry.files.map((file: unknown) => {
      if (!isRecord(file) || typeof file.path !== "string" || typeof file.state !== "string") {
        throw new TypeError(t("badFile", { pack: name }));
      }
      if (file.kind === undefined) {
        return { path: file.path, state: file.state };
      }
      if (typeof file.kind !== "string") {
        throw new TypeError(t("badKind", { path: file.path, pack: name }));
      }
      return { path: file.path, state: file.state, kind: file.kind };
    });
    return { name, files };
  });
}

// The pack ids listed in PACK_TESTS, or `all`, without blanks. An empty value lists
// none, as an unset one does.
export function asked(env: Env): string[] {
  return (env.PACK_TESTS ?? "")
    .split(",")
    .map((id) => id.trim())
    .filter((id) => id !== "");
}

// Whether the tests of the pack `pack` run in the environment `env`, according to the
// report of pakf. An id in PACK_TESTS that isn't in the report is an error, because
// a mistyped id would otherwise skip the tests silently.
export function packTests(pack: string, report: PackReport[], env: Env): PackTests {
  const task =
    env.MISE_TASK_NAME === undefined || env.MISE_TASK_NAME === ""
      ? "pack-tests"
      : env.MISE_TASK_NAME;
  const ids = asked(env);
  const known = new Set(report.map((entry) => entry.name));
  const unknown = ids.filter((id) => id !== "all" && !known.has(id));
  if (unknown.length > 0) {
    throw new RangeError(t("unknownPacks", { ids: unknown.join(", ") }));
  }
  if (ids.includes("all") || ids.includes(pack)) {
    return { run: true };
  }
  const entry = report.find((candidate) => candidate.name === pack);
  if (entry === undefined) {
    return { run: true, note: t("noBase", { task, pack }) };
  }
  // A document doesn't count, because the tests read no document.
  const code = entry.files.filter((file) => DIFFERS.has(file.state) && !isDocument(file.path));
  if (code.some((file) => !isEditableEdit(file))) {
    return { run: true };
  }
  const files = code.map((file) => file.path).join(", ");
  return {
    run: false,
    skipped:
      files === "" ? t("skipped", { task, pack }) : t("skippedEditable", { task, pack, files }),
  };
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

// Reads the report of pakf, which lib/npm-tool.mts runs through a shell on Windows.
function readReport(pack: string): PackReport[] {
  const status = runNpmTool("pakf", ["status", "--json"], { maxBuffer: 2 ** 26 });
  if (status.error !== undefined) {
    throw new Error(t("noReport", { pack, reason: status.error.message }));
  }
  if (status.status !== 0) {
    const output = `${status.stderr}${status.stdout}`.trim();
    const reason =
      output === "" ? t("ended", { status: String(status.status ?? status.signal) }) : output;
    throw new Error(t("noReport", { pack, reason }));
  }
  try {
    return parseReport(status.stdout);
  } catch (error) {
    throw new Error(t("noReport", { pack, reason: messageOf(error) }), { cause: error });
  }
}

function main(): number {
  const [pack = "", ...args] = process.argv.slice(2);
  if (pack === "" || args.length === 0) {
    console.error(t("usage"));
    return 2;
  }
  // A PACK_TESTS of only `all`, as a coverage session sets it, needs no report of pakf.
  const ids = asked(process.env);
  const all = ids.length > 0 && ids.every((id) => id === "all");
  let tests: PackTests;
  try {
    tests = all ? { run: true } : packTests(pack, readReport(pack), process.env);
  } catch (error) {
    console.error(t("failed", { reason: messageOf(error) }));
    return 1;
  }
  if (!tests.run) {
    console.log(tests.skipped);
    return 0;
  }
  if (tests.note !== undefined) {
    console.log(tests.note);
  }
  const result = spawnSync(process.execPath, ["--test", ...args], { stdio: "inherit" });
  if (result.error !== undefined) {
    console.error(t("noStart", { reason: result.error.message }));
    return 1;
  }
  if (result.signal !== null) {
    console.error(t("stopped", { signal: result.signal }));
  }
  return result.status ?? 1;
}

// exitCode, not exit, so that a message to a pipe is written in full first.
if (import.meta.main) {
  process.exitCode = main();
}
