// Lists the crates of the Rust workspace from `cargo metadata`.

import { spawnSync } from "node:child_process";
import process from "node:process";
import { catalogue } from "./catalogue.mts";

const t = catalogue({
  metadataFailed: "cargo metadata failed",
  metadataFailedBecause: "cargo metadata failed: {{reason}}",
  incompleteCrate: "cargo metadata listed a crate without a name, a version, or a manifest",
});

export interface Package {
  name: string;
  version: string;
  manifest: string;
  publish: unknown[] | null;
  // The crate's `[package.metadata]` table, where tools keep their settings, or
  // null where the crate has none.
  metadata: unknown;
  // Whether the tests build a test binary of the crate: false where each of its targets sets
  // `test = false`. Left out where cargo doesn't say.
  testable?: boolean;
  // Whether the crate can have doc tests: false where it has no library, or only one of a
  // kind whose doc tests cargo can't run, such as a `cdylib`. Left out where cargo doesn't
  // say.
  docTestable?: boolean;
}

// The kinds of a library whose doc tests cargo can run.
const docTestKinds = new Set<unknown>(["lib", "rlib", "proc-macro"]);

// Returns whether `cargo test --doc` accepts the target `target` of `cargo metadata`. The
// target's field `doctest` doesn't say so, because with `--doc` cargo also runs the doc
// tests of a library that sets `doctest = false`.
function isDocTestable(target: unknown): boolean {
  if (!isRecord(target) || !Array.isArray(target.kind)) {
    return true;
  }
  return target.kind.some((kind) => docTestKinds.has(kind));
}

// Returns whether `value` is an object that is neither null nor an array.
export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

// Returns the package described by the entry `p` of `cargo metadata`, or
// undefined when the entry lacks a field.
function toPackage(p: unknown): Package | undefined {
  if (
    !isRecord(p) ||
    typeof p.name !== "string" ||
    typeof p.version !== "string" ||
    typeof p.manifest_path !== "string"
  ) {
    return undefined;
  }
  const publish = Array.isArray(p.publish) ? p.publish : null;
  const metadata = p.metadata ?? null;
  const found = { name: p.name, version: p.version, manifest: p.manifest_path, publish, metadata };
  const targets: unknown[] | undefined = Array.isArray(p.targets) ? p.targets : undefined;
  return targets === undefined
    ? found
    : {
        ...found,
        testable: targets.some((target) => !isRecord(target) || target.test !== false),
        docTestable: targets.some((target) => isDocTestable(target)),
      };
}

// Returns each crate of the workspace. `flags` go to `cargo metadata`, such as
// `--locked`. When cargo fails, or lists a crate without a name, a version, or
// a manifest, the process prints the cause and exits with 1.
export function workspacePackages(...flags: string[]): Package[] {
  const result = spawnSync("cargo", ["metadata", "--no-deps", "--format-version", "1", ...flags], {
    encoding: "utf8",
    maxBuffer: 256 * 1024 * 1024,
    stdio: ["ignore", "pipe", "inherit"],
  });
  if (result.status !== 0) {
    console.error(
      result.error
        ? t("metadataFailedBecause", { reason: result.error.message })
        : t("metadataFailed"),
    );
    process.exit(1);
  }
  const metadata: unknown = JSON.parse(result.stdout);
  const packages: unknown[] =
    isRecord(metadata) && Array.isArray(metadata.packages) ? metadata.packages : [];
  const listed = packages.map((p) => toPackage(p));
  if (listed.includes(undefined)) {
    console.error(t("incompleteCrate"));
    process.exit(1);
  }
  return listed.filter((p) => p !== undefined);
}
