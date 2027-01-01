// Writes and reads the archives of the pack ci-cache-s3, which restore a tree exactly as it
// was saved. The platform's tar writes each archive, and zstd compresses it through a pipe
// run by the runner's Node.js. On Windows, the save records the links in the archive, and
// the restore makes them again.

import { spawn } from "node:child_process";
import {
  closeSync,
  existsSync,
  lstatSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  readSync,
  rmSync,
  statSync,
  symlinkSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { basename, join, win32 } from "node:path";
import { failureCause } from "../../../.config/mise/scripts/lib/failure-cause.mts";
import type { Context, Env, Result } from "./cache-s3.mts";
import { t } from "./texts.mts";

// The environment for each program other than the AWS CLI and sccache's server, without the
// store's keys. Those programs don't need the keys, and mise can run the project's code.
export function plainEnv(env: Env): Env {
  const keys = new Set([
    "CI_CACHE_S3_ACCESS_KEY_ID",
    "CI_CACHE_S3_SECRET_ACCESS_KEY",
    "INPUT_ACCESS-KEY-ID",
    "INPUT_SECRET-ACCESS-KEY",
  ]);
  return Object.fromEntries(Object.entries(env).filter(([name]) => !keys.has(name)));
}

// One program of a pipe.
export interface Step {
  command: string;
  args: string[];
  cwd?: string;
  env?: Env;
}

// Runs two programs with the output of the first as the input of the second, and returns
// each program's result without its standard output.
export type Pipe = (from: Step, to: Step) => Promise<[Result, Result]>;

// Settles with the result of a program when the program ends or fails to start.
function ended(child: ReturnType<typeof spawn>, stderr: { text: string }): Promise<Result> {
  return new Promise((resolve) => {
    child.on("error", (error) => {
      const cause = failureCause({ error, signal: null, status: null });
      resolve({ status: null, stdout: "", stderr: cause });
    });
    child.on("close", (status, signal) => {
      const { text } = stderr;
      const cause = status === 0 ? text : failureCause({ stderr: text, signal, status });
      resolve({ status, stdout: "", stderr: cause });
    });
  });
}

function started(step: Step, stdio: ["ignore" | "pipe", "ignore" | "pipe", "pipe"]) {
  const child = spawn(step.command, step.args, { cwd: step.cwd, env: step.env, stdio });
  const stderr = { text: "" };
  child.stderr?.setEncoding("utf8");
  child.stderr?.on("data", (chunk: string) => {
    stderr.text += chunk;
  });
  return { child, result: ended(child, stderr) };
}

// Pipes the output of one program into another through the runner's Node.js, without a
// shell, so that the pipe works the same on every platform.
export const runPipe: Pipe = (from, to) => {
  const second = started(to, ["pipe", "ignore", "pipe"]);
  const first = started(from, ["ignore", "pipe", "pipe"]);
  // The second program can end first, for example on an error, and then reads no more input.
  second.child.stdin?.on("error", () => {
    // The second program's result reports why it stopped reading its input.
  });
  if (first.child.stdout === null || second.child.stdin === null) {
    second.child.stdin?.end();
  } else {
    first.child.stdout.pipe(second.child.stdin);
  }
  // After the second program exits, the first would wait for ever on a full pipe that
  // nothing reads. The pipe therefore ends when the second program exits, not when its
  // streams close, because they close only after the first program ends. The code unpipes
  // the first program's output before it resumes the output, because Node.js pauses a stream
  // that loses its last pipe, as happened on macOS in run 45106982356. If the second program
  // fails, the code destroys the first program's output, which ends the first program. If
  // the second program succeeds before it reads all its input, as tar can when it stops at
  // the end of an archive before the padding, the rest of the output drains, and the first
  // program ends normally.
  second.child.on("exit", (status) => {
    const output = first.child.stdout;
    if (output !== null && second.child.stdin !== null) {
      output.unpipe(second.child.stdin);
    }
    second.child.stdin?.destroy();
    if (status === 0) {
      output?.resume();
    } else {
      output?.destroy();
    }
  });
  return Promise.all([first.result, second.result]);
};

// The path of the platform's tar: GNU tar on Linux, and bsdtar on macOS and Windows. The
// full path keeps another tar on the PATH from running instead, such as the GNU tar of Git
// for Windows, which is slow on many small files.
export function tarProgram(platform: string, env: Env): string {
  return platform === "win32"
    ? win32.join(env.SystemRoot ?? env.windir ?? "C:\\Windows", "System32", "tar.exe")
    : "/usr/bin/tar";
}

// Whether the archives of a platform are known to keep every entry exactly, including
// junctions and links that lead nowhere. They are known to be exact only after the round
// trip of archive.test.mts passes in a full run of CI on the platform. On Windows, the save
// records the links itself, and the restore makes them again. On a platform that no run has
// checked, the save writes no archive, and a later job installs the cache's contents cold.
export function archivesExact(platform: string): boolean {
  // On Windows with bsdtar 3.8.9, run 45090238477 passed the round trip and the test of a
  // save that fails midway.
  return ["linux", "darwin", "win32"].includes(platform);
}

// The file at the root of an archive made on Windows that records the archive's links.
export const linksFile = ".ci-cache-s3-links.json";

// The kind of a link in a tree on Windows: a junction, or a symbolic link to a folder or to
// a file. Windows tells the two kinds of symbolic link apart, and a link that leads nowhere
// has a kind too.
export type LinkKind = "junction" | "dir" | "file";

export interface Link {
  path: string;
  target: string;
  kind: LinkKind;
}

// The entries under the paths, each as its path relative to `base`, without following any
// link, in the order of a walk that sorts each folder. The result lists the links apart from
// the other entries, and each folder before its contents.
export function walkTree(base: string, paths: string[]): { entries: string[]; links: string[] } {
  const entries: string[] = [];
  const links: string[] = [];
  const visit = (path: string): void => {
    const stat = lstatSync(join(base, path));
    if (stat.isSymbolicLink()) {
      links.push(path);
      return;
    }
    entries.push(path);
    if (!stat.isDirectory()) {
      return;
    }
    const names = readdirSync(join(base, path)).toSorted((a, b) => (a < b ? -1 : Number(a > b)));
    for (const name of names) {
      visit(`${path}/${name}`);
    }
  };
  for (const path of paths) {
    visit(path);
  }
  return { entries, links };
}

// The members of a cache that exist under `base`, including links that lead nowhere.
export function present(base: string, members: string[]): string[] {
  return members.filter((member) => {
    try {
      lstatSync(join(base, member));
      return true;
    } catch {
      return false;
    }
  });
}

// An entry of a manifest: its path and type, the mode of a file or a folder, a file's size
// and time of change, and a link's target.
interface Listed {
  path: string;
  type: "file" | "folder" | "link";
  mode?: number;
  size?: number;
  mtime?: number;
  target?: string;
}

// A manifest of the entries under the paths, relative to `base`, without following any
// link. It has one line of JSON for each entry, in the order of the walk, so that any name,
// even one with a line break, fits on one line. It leaves out each member listed in
// `unwatched`, so that a change to such a member doesn't count as a change of the tree. It
// also leaves out a folder's time of change, because a file created and deleted in the
// folder, such as a lock, changes that time.
export function treeManifest(base: string, paths: string[], unwatched: string[] = []): string {
  const lines: string[] = [];
  const visit = (path: string): void => {
    if (unwatched.includes(path)) {
      return;
    }
    const full = join(base, path);
    const stat = lstatSync(full);
    let entry: Listed;
    if (stat.isSymbolicLink()) {
      entry = { path, type: "link", target: readlinkSync(full) };
    } else if (stat.isDirectory()) {
      entry = { path, type: "folder", mode: stat.mode };
    } else {
      entry = {
        path,
        type: "file",
        mode: stat.mode,
        size: stat.size,
        mtime: Math.trunc(stat.mtimeMs),
      };
    }
    lines.push(JSON.stringify(entry));
    if (entry.type === "folder") {
      const names = readdirSync(full).toSorted((a, b) => (a < b ? -1 : Number(a > b)));
      for (const name of names) {
        visit(`${path}/${name}`);
      }
    }
  };
  for (const path of paths) {
    visit(path);
  }
  return lines.map((line) => `${line}\n`).join("");
}

function listed(manifest: string): Map<string, Listed> {
  const map = new Map<string, Listed>();
  for (const line of manifest.split("\n")) {
    if (line === "") {
      continue;
    }
    const value: unknown = JSON.parse(line);
    if (typeof value !== "object" || value === null || !("path" in value)) {
      continue;
    }
    const field = (name: string): unknown => (name in value ? Reflect.get(value, name) : undefined);
    const number = (name: string): number | undefined => {
      const found = field(name);
      return typeof found === "number" ? found : undefined;
    };
    const type = field("type");
    const target = field("target");
    map.set(String(value.path), {
      path: String(value.path),
      type: type === "file" || type === "link" ? type : "folder",
      mode: number("mode"),
      size: number("size"),
      mtime: number("mtime"),
      target: typeof target === "string" ? target : undefined,
    });
  }
  return map;
}

// How a tree changed between two manifests, judged by the entries' metadata, as make and
// rsync judge a change. The result gives the first entry, in the order of the walk, that
// certainly changed: an entry that is new or gone, or whose type, mode, size, or link target
// differs. Otherwise, it lists as unsure each file of the same size whose time of change
// differs, because only the file's bytes can tell whether it changed.
export function compareManifests(
  before: string,
  after: string,
): { change?: string; unsure: string[] } {
  const old = listed(before);
  const now = listed(after);
  const unsure: string[] = [];
  for (const [path, entry] of now) {
    const was = old.get(path);
    if (
      was?.type !== entry.type ||
      was.mode !== entry.mode ||
      was.size !== entry.size ||
      was.target !== entry.target
    ) {
      return { change: path, unsure };
    }
    if (was.mtime !== entry.mtime) {
      unsure.push(path);
    }
  }
  const gone = [...old.keys()].find((path) => !now.has(path));
  return gone === undefined ? { unsure } : { change: gone, unsure };
}

// Whether two files have the same bytes. It reads them a part at a time, so that a file of
// any size fits in memory.
function sameBytes(first: string, second: string): boolean {
  if (statSync(first).size !== statSync(second).size) {
    return false;
  }
  const one = openSync(first, "r");
  const two = openSync(second, "r");
  try {
    const left = Buffer.alloc(1 << 20);
    const right = Buffer.alloc(1 << 20);
    for (;;) {
      const read = readSync(one, left, 0, left.length, null);
      const other = readSync(two, right, 0, right.length, null);
      if (read !== other || !left.subarray(0, read).equals(right.subarray(0, other))) {
        return false;
      }
      if (read === 0) {
        return true;
      }
    }
  } finally {
    closeSync(one);
    closeSync(two);
  }
}

// The first file whose bytes differ from its copy in the archive extracted by the restore,
// or undefined if every file is the same. It extracts only those files from the
// archive, in one pass, into a separate folder. If the extraction fails, it returns the
// first file.
export async function firstChangedFile(
  context: Context,
  base: string,
  archive: string,
  files: string[],
): Promise<string | undefined> {
  if (files.length === 0) {
    return undefined;
  }
  const cwd = join(context.temp, "ci-cache-s3");
  const folder = join(cwd, `${basename(archive)}.compare`);
  rmSync(folder, { recursive: true, force: true });
  mkdirSync(folder, { recursive: true });
  const list = join(cwd, `${basename(archive)}.compare.list`);
  writeFileSync(list, files.map((file) => `${file}\0`).join(""));
  const env = plainEnv(context.env);
  const steps: [Step, Step] = [
    { command: "zstd", args: ["-d", "-q", "-c", archive], cwd, env },
    {
      command: tarProgram(context.platform, context.env),
      args: ["-xf", "-", "-C", folder, "--null", "-T", list],
      cwd,
      env,
    },
  ];
  const failed = failure(steps, await context.pipe(...steps));
  try {
    if (failed !== undefined) {
      return files[0];
    }
    return files.find((file) => {
      const old = join(folder, file);
      return !existsSync(old) || !sameBytes(old, join(base, file));
    });
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
}

// A script for Windows PowerShell that tells a junction from a symbolic link, and a link to
// a folder from a link to a file. Node.js reports each of them as a symbolic link. The script
// reads each link as a .NET FileInfo, because Get-Item finds no item at a link that leads
// nowhere.
const kindScript = `param([string]$List)
$ErrorActionPreference = 'Stop'
$paths = Get-Content -LiteralPath $List -Raw -Encoding UTF8 | ConvertFrom-Json
$kinds = foreach ($path in $paths) {
  $item = [System.IO.FileInfo]::new($path)
  if ($item.LinkType -eq 'Junction') { 'junction' }
  elseif ($item.LinkType -eq 'SymbolicLink') {
    if ($item.Attributes -band [IO.FileAttributes]::Directory) { 'dir' } else { 'file' }
  }
  else { 'other ' + $item.LinkType }
}
ConvertTo-Json -InputObject @($kinds) -Compress
`;

// The kind of each link of a tree on Windows, from a list of the links' full paths. It
// throws if PowerShell fails or reports a kind of link that the restore can't make again.
export function linkKinds(fullPaths: string[], context: Context): LinkKind[] {
  if (fullPaths.length === 0) {
    return [];
  }
  const folder = join(context.temp, "ci-cache-s3");
  mkdirSync(folder, { recursive: true });
  const script = join(folder, "link-kinds.ps1");
  const list = join(folder, "link-kinds.json");
  writeFileSync(script, kindScript);
  writeFileSync(list, JSON.stringify(fullPaths));
  const powershell = win32.join(
    context.env.SystemRoot ?? context.env.windir ?? "C:\\Windows",
    "System32",
    "WindowsPowerShell",
    "v1.0",
    "powershell.exe",
  );
  const run = context.run(
    powershell,
    ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", script, list],
    { cwd: folder, env: plainEnv(context.env) },
  );
  if (run.status !== 0) {
    throw new Error(t("linkKindsFailed", { reason: run.stderr.trim() }));
  }
  const kinds: unknown = JSON.parse(run.stdout);
  if (!Array.isArray(kinds) || kinds.length !== fullPaths.length) {
    throw new Error(t("linkKindsUnreadable", { output: run.stdout.trim() }));
  }
  return kinds.map((kind: unknown, index) => {
    if (kind === "junction" || kind === "dir" || kind === "file") {
      return kind;
    }
    throw new Error(t("unknownLinkKind", { path: fullPaths[index] ?? "", kind: String(kind) }));
  });
}

// Makes each link again, and returns an error for each link that it couldn't make.
function makeLinks(base: string, links: Link[]): string[] {
  return links.flatMap((link) => {
    try {
      // The code removes a link already at the path, for example from an earlier restore in
      // the job, as tar replaces an entry that already exists.
      const path = join(base, link.path);
      if (present(base, [link.path]).length > 0 && lstatSync(path).isSymbolicLink()) {
        unlinkSync(path);
      }
      symlinkSync(link.target, path, link.kind);
      return [];
    } catch (error) {
      const reason = error instanceof Error ? error.message : String(error);
      return [t("linkNotMade", { path: link.path, reason })];
    }
  });
}

function isLink(value: unknown): value is Link {
  return (
    typeof value === "object" &&
    value !== null &&
    "path" in value &&
    typeof value.path === "string" &&
    "target" in value &&
    typeof value.target === "string" &&
    "kind" in value &&
    (value.kind === "junction" || value.kind === "dir" || value.kind === "file")
  );
}

// Writes an archive of the paths under `base` that restores them exactly, and returns the
// error that stopped it, or undefined. It never changes the tree: if it removed the links
// while tar ran, a job that ended at that moment would leave the tools broken. On Linux and
// macOS, the platform's tar archives each file, folder, and link as it is. On Windows, bsdtar
// follows a junction as a folder and fails at a junction that leads nowhere. The save
// therefore gives bsdtar a list of every entry except the links, with recursion off, so that
// bsdtar neither walks into a junction nor reads a link. The save records the links in a file
// of the archive. Neither 7-Zip nor node-tar can replace bsdtar and the record, because
// neither restores every kind of link exactly.
export async function writeArchive(
  context: Context,
  base: string,
  paths: string[],
  archive: string,
): Promise<string | undefined> {
  const cwd = join(context.temp, "ci-cache-s3");
  mkdirSync(cwd, { recursive: true });
  const env = plainEnv(context.env);
  const tar = tarProgram(context.platform, context.env);
  const zstd: Step = { command: "zstd", args: [...zstdCompressArgs, archive], cwd, env };
  if (context.platform !== "win32") {
    const steps: [Step, Step] = [
      { command: tar, args: ["-cf", "-", "-C", base, ...paths], cwd, env },
      zstd,
    ];
    return failure(steps, await context.pipe(...steps));
  }
  const { entries, links: found } = walkTree(base, paths);
  // bsdtar reads its list in the code page of the system, not in UTF-8.
  const unlisted = [...entries, ...found].find((path) => !/^[ -~]*$/u.test(path));
  if (unlisted !== undefined) {
    return t("notAscii", { path: unlisted });
  }
  const kinds = linkKinds(
    found.map((path) => join(base, path)),
    context,
  );
  const links = found.map((path, index): Link => ({
    path,
    target: readlinkSync(join(base, path)),
    kind: kinds[index] ?? "file",
  }));
  const record = join(cwd, `${basename(archive)}.links`);
  rmSync(record, { recursive: true, force: true });
  mkdirSync(record);
  writeFileSync(join(record, linksFile), `${JSON.stringify(links)}\n`);
  // A line `-C` in the list changes the folder for the lines after it. bsdtar reads `-C` only
  // from a list separated by line breaks, not from one separated by `--null`, and no name on
  // Windows contains a line break.
  const list = join(cwd, `${basename(archive)}.list`);
  writeFileSync(list, ["-C", base, ...entries, "-C", record, linksFile, ""].join("\n"));
  const steps: [Step, Step] = [
    { command: tar, args: ["-c", "-n", "-f", "-", "-T", list], cwd, env },
    zstd,
  ];
  return failure(steps, await context.pipe(...steps));
}

// Extracts an archive into `base` with each mode as it was saved, makes again each link
// recorded in an archive made on Windows, and returns the error that stopped it, or
// undefined.
export async function readArchive(
  context: Context,
  base: string,
  archive: string,
): Promise<string | undefined> {
  const cwd = join(context.temp, "ci-cache-s3");
  const env = plainEnv(context.env);
  const steps: [Step, Step] = [
    { command: "zstd", args: ["-d", "-q", "-c", archive], cwd, env },
    {
      command: tarProgram(context.platform, context.env),
      args: ["-xpf", "-", "-C", base],
      cwd,
      env,
    },
  ];
  const failed = failure(steps, await context.pipe(...steps));
  const record = join(base, linksFile);
  if (failed !== undefined) {
    // The record of the links is last in the archive, so a failure late in the extraction
    // can leave the record in `base`.
    rmSync(record, { force: true });
    return failed;
  }
  if (!existsSync(record)) {
    return undefined;
  }
  let links: unknown;
  try {
    links = JSON.parse(readFileSync(record, "utf8"));
  } catch (error) {
    rmSync(record, { force: true });
    const reason = error instanceof Error ? error.message : String(error);
    return t("linksNotJson", { file: linksFile, reason });
  }
  rmSync(record);
  if (!Array.isArray(links) || !links.every((link) => isLink(link))) {
    return t("linksInvalid", { file: linksFile });
  }
  const broken = makeLinks(base, links);
  return broken.length === 0 ? undefined : t("linksNotMade", { reasons: broken.join("; ") });
}

// zstd compresses on every core at a low compression level, which favours the time of a job
// over the size of the archive.
export const zstdCompressArgs = ["-T0", "-3", "-q", "-f", "-o"];

// The error of each program of a pipe that failed, after the program's name, or undefined
// if both programs succeeded. The result includes both errors, because the first program
// also fails when the second ends early, for example when the runner has no zstd.
export function failure(steps: [Step, Step], results: [Result, Result]): string | undefined {
  const errors = results.flatMap((result, index) =>
    result.status === 0
      ? []
      : [
          t("commandFailed", {
            command: steps[index]?.command ?? "",
            reason: result.stderr.trim(),
          }),
        ],
  );
  return errors.length === 0 ? undefined : errors.join("; ");
}
