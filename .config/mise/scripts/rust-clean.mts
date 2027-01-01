// Deletes the build output of the Rust workspace with `cargo clean`. In the dev container
// `target/` is a mount point, which the system refuses to delete, so `cargo clean` empties
// the folder and then fails. The script counts the empty folder as a success.
//
// Usage: rust-clean.mts

import { spawnSync } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import process from "node:process";
import { isRecord } from "./lib/cargo-metadata.mts";
import { catalogue } from "./lib/catalogue.mts";
import { run, type Run } from "./rust-every-feature.mts";

export const t = catalogue({
  emptied:
    "clean:rust: {{folder}} is empty, so the build output is gone. Ignore cargo's error, which is only about the folder itself.",
});

// Returns the folder of cargo's build output, or undefined where cargo can't give it.
function targetFolder(): string | undefined {
  const result = spawnSync("cargo", ["metadata", "--no-deps", "--format-version", "1"], {
    encoding: "utf8",
    maxBuffer: 256 * 1024 * 1024,
  });
  if (result.status !== 0) {
    return undefined;
  }
  const metadata: unknown = JSON.parse(result.stdout);
  return isRecord(metadata) && typeof metadata.target_directory === "string"
    ? metadata.target_directory
    : undefined;
}

// Runs `cargo clean`, and returns 0 where it succeeds or leaves the folder returned by
// `target` empty, and otherwise cargo's exit code.
export function clean(target: () => string | undefined = targetFolder, runner: Run = run): number {
  const status = runner("cargo", ["clean"]);
  if (status === 0) {
    return 0;
  }
  const folder = target();
  if (folder === undefined || !existsSync(folder) || readdirSync(folder).length > 0) {
    return status;
  }
  console.warn(t("emptied", { folder }));
  return 0;
}

if (import.meta.main) {
  process.exitCode = clean();
}
