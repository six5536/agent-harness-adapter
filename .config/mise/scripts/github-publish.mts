// Creates the GitHub release of the tag in GITHUB_REF_NAME, with an archive of each
// platform's build in dist/, each file of dist/assets/, their checksums, and the release notes.
// This script puts README.md, LICENSE, and the files of dist/share/ into every archive,
// and attaches each file of dist/assets/ by itself beside the archives, such as a
// schema that a user downloads.

import { spawnSync } from "node:child_process";
import {
  cpSync,
  existsSync,
  mkdirSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { basename, join } from "node:path";
import process from "node:process";
import { catalogue } from "./lib/catalogue.mts";
import { failureCause } from "./lib/failure-cause.mts";
import { olderLine } from "./lib/release-line.mts";
import type { OlderLine } from "./lib/release-line.mts";

export const t = catalogue({
  // The form of each error and of each other message of the task.
  line: "publish:github: {{message}}",
  notAFolder: "{{path}} is a file, not a folder of assets",
  notAFile: "{{path}} isn't a file: each asset must be a file directly in {{folder}}",
  badName:
    "{{path}} has a name that an asset can't have: rename it, with only ASCII letters, digits, dots, underscores, and hyphens, without a hyphen at the start, and not as SHA256SUMS or notes.md",
  nameTaken: "{{path}} has the name of an archive of the release: rename it",
  commandFailed: "{{command}} failed: {{reason}}",
  empty: "{{path}} is empty: build the platform's binary into it",
  leftOut:
    "{{path}} isn't in the release, because its name isn't a platform. If it contains a build of the command, rename it to the platform, such as linux-x64 or linux-x64-musl",
  disabled: "publishing is disabled here: {{reason}}",
  noTag: "GITHUB_REF_NAME isn't set: set it to the release's tag, such as v1.2.3",
  files: "files for the GitHub release of {{tag}}: {{count}}",
  alreadyPublished: "{{tag}} is already published",
  olderLine:
    "GitHub doesn't mark {{tag}} as the latest release, because {{higher}} is a higher release",
});

const dist = "dist";
const stage = join(dist, ".stage");
const out = join(dist, ".out");

// The names of the release's own files, in lower case. No asset can take one of them,
// whatever its case, because GitHub and a file system that ignores case treat two names
// that differ only in case as one name.
const RESERVED = new Set(["sha256sums", "notes.md"]);

// The name of an asset: one that GitHub keeps as it is, that no command reads as an
// option, and that `gh` doesn't split at a `#` into a label.
const ASSET_NAME = /^[A-Za-z0-9_][A-Za-z0-9._-]*$/u;

// The name of a build's folder: a platform and an architecture as Node.js names them in
// `process.platform` and `process.arch`, or `universal` for a macOS binary with several
// architectures, and optionally the C library or the ABI. Each part comes from a list,
// because a looser pattern also matches a folder such as linux-packages.
const PLATFORM =
  /^(?:aix|android|darwin|freebsd|linux|netbsd|openbsd|sunos|win32)-(?:arm|arm64|ia32|loong64|mips|mipsel|ppc64|riscv64|s390x|universal|x64)(?:-(?:eabi|gnu|gnueabi|gnueabihf|msvc|musl|musleabi|musleabihf))?$/u;

// The folders of dist/ that aren't builds, but that the release uses in another way.
const PARTS = new Set(["assets", "share"]);

// Returns the names of the folders of `folder` that contain a build of the command, and of
// the others, which the release leaves out. It ignores a hidden folder.
export function buildFolders(folder: string): { builds: string[]; others: string[] } {
  const names = existsSync(folder)
    ? readdirSync(folder, { withFileTypes: true })
        .filter((entry) => entry.isDirectory())
        .map((entry) => entry.name)
        .filter((name) => !name.startsWith(".") && !PARTS.has(name))
        .toSorted()
    : [];
  return {
    builds: names.filter((name) => PLATFORM.test(name)),
    others: names.filter((name) => !PLATFORM.test(name)),
  };
}

// Returns the path of each file of `folder` that the release attaches by itself, or
// none where `folder` doesn't exist. It leaves out a hidden file, as the platforms
// leave out a hidden folder. It throws on a `folder` that isn't a directory or that
// contains a folder, and on a file whose name is one of the release's own or isn't an
// asset's name.
export function releaseAssets(folder: string): string[] {
  if (!existsSync(folder)) {
    return [];
  }
  if (!statSync(folder).isDirectory()) {
    throw new Error(t("notAFolder", { path: folder }));
  }
  const files: string[] = [];
  for (const name of readdirSync(folder).toSorted()) {
    if (name.startsWith(".")) {
      continue;
    }
    const path = join(folder, name);
    if (!statSync(path).isFile()) {
      throw new Error(t("notAFile", { path, folder }));
    }
    if (RESERVED.has(name.toLowerCase()) || !ASSET_NAME.test(name)) {
      throw new Error(t("badName", { path }));
    }
    files.push(path);
  }
  return files;
}

// Copies each asset into `folder`, which already contains the release's archives, and
// throws on an asset with the name of a file in `folder`, whatever its case.
export function copyAssets(files: readonly string[], folder: string): void {
  const taken = new Set(readdirSync(folder).map((name) => name.toLowerCase()));
  for (const file of files) {
    if (taken.has(basename(file).toLowerCase())) {
      throw new Error(t("nameTaken", { path: file }));
    }
    cpSync(file, join(folder, basename(file)));
  }
}

function fail(message: string): never {
  console.error(t("line", { message }));
  process.exit(1);
}

function run(command: string, args: string[], cwd = "."): string {
  const result = spawnSync(command, args, { cwd, encoding: "utf8" });
  if (result.status !== 0) {
    const reason = failureCause(result);
    fail(t("commandFailed", { command: [command, ...args].join(" "), reason }));
  }
  return result.stdout;
}

function packPlatform(platform: string, version: string): void {
  const binary = readdirSync(join(dist, platform)).at(0);
  if (binary === undefined) {
    fail(t("empty", { path: join(dist, platform) }));
  }
  const name = `${binary.replace(/\.exe$/u, "")}-${version}-${platform}`;
  const folder = join(stage, name);
  mkdirSync(folder, { recursive: true });
  cpSync(join(dist, platform), folder, { recursive: true });
  for (const file of ["README.md", "LICENSE"].filter((path) => existsSync(path))) {
    cpSync(file, join(folder, file));
  }
  if (existsSync(join(dist, "share"))) {
    cpSync(join(dist, "share"), join(folder, "share"), { recursive: true });
  }
  run("chmod", ["-R", "a+rx", folder]);
  if (platform.startsWith("win32")) {
    run("zip", ["-qr", join("..", ".out", `${name}.zip`), name], stage);
  } else {
    run("tar", ["-czf", join("..", ".out", `${name}.tar.gz`), name], stage);
  }
}

function olderLineOf(tag: string): OlderLine | undefined {
  let older: OlderLine | undefined;
  try {
    older = olderLine(tag);
  } catch (error) {
    fail(error instanceof Error ? error.message : String(error));
  }
  return older;
}

if (import.meta.main) {
  const disabled = process.env.PUBLISH_DISABLED ?? "";
  if (disabled !== "") {
    fail(t("disabled", { reason: disabled }));
  }

  const tag = process.env.GITHUB_REF_NAME ?? fail(t("noTag"));
  const version = tag.replace(/^v/u, "");
  const dryRun = process.env.PUBLISH_DRY_RUN === "true";
  const { builds, others } = buildFolders(dist);
  for (const name of others) {
    console.log(t("line", { message: t("leftOut", { path: join(dist, name) }) }));
  }

  // A run that failed before leaves its archives and assets, which this run replaces.
  rmSync(stage, { force: true, recursive: true });
  rmSync(out, { force: true, recursive: true });
  mkdirSync(out, { recursive: true });
  try {
    const assetFiles = releaseAssets(join(dist, "assets"));
    for (const platform of builds) {
      packPlatform(platform, version);
    }
    copyAssets(assetFiles, out);
  } catch (error) {
    fail(error instanceof Error ? error.message : String(error));
  }
  const files = readdirSync(out);
  if (files.length > 0) {
    const sums = run("sha256sum", files, out);
    writeFileSync(join(out, "SHA256SUMS"), sums);
  }

  const notes = join(out, "notes.md");
  writeFileSync(notes, run("node", [".config/mise/scripts/changelog.mts", "notes", version]));
  const assets = readdirSync(out)
    .filter((file) => file !== "notes.md")
    .map((file) => join(out, file));
  console.log(t("line", { message: t("files", { tag, count: assets.length }) }));

  const exists =
    !dryRun && spawnSync("gh", ["release", "view", tag], { stdio: "ignore" }).status === 0;
  if (exists) {
    console.log(t("line", { message: t("alreadyPublished", { tag }) }));
  } else {
    const older = olderLineOf(tag);
    if (older !== undefined) {
      console.log(t("line", { message: t("olderLine", { tag, higher: older.higher }) }));
    }
    if (!dryRun) {
      const prerelease = version.includes("-") ? ["--prerelease"] : [];
      // Without this option, GitHub marks each new release that isn't a prerelease as the
      // latest one.
      const latest = older === undefined ? [] : ["--latest=false"];
      run("gh", [
        "release",
        "create",
        tag,
        "--title",
        tag,
        "--notes-file",
        notes,
        ...prerelease,
        ...latest,
        ...assets,
      ]);
    }
  }
  rmSync(stage, { force: true, recursive: true });
  rmSync(out, { force: true, recursive: true });
}
