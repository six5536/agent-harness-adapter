// Publishes each publishable crate of the workspace whose version crates.io lacks.
// With `needed`, prints whether a crate is left to publish.
//
// Usage: rust-publish.mts [needed]

import { spawnSync } from "node:child_process";
import process from "node:process";
import { type Package, workspacePackages } from "./lib/cargo-metadata.mts";

// Sends a request to crates.io and returns the status of the response, as `fetch`
// does. A test passes a stand-in for crates.io.
export type Fetch = (url: string, init: RequestInit) => Promise<{ status: number }>;

// Returns each crate of `crates` for which crates.io answers the request for its
// version with a status other than `200`. The promise rejects if crates.io doesn't
// answer within 30 s.
export async function unpublished(crates: Package[], fetcher: Fetch): Promise<Package[]> {
  const statuses = await Promise.all(
    crates.map(async (crate) => {
      const url = `https://crates.io/api/v1/crates/${crate.name}/${crate.version}`;
      const response = await fetcher(url, {
        headers: { "User-Agent": "pack-publish" },
        signal: AbortSignal.timeout(30_000),
      });
      return response.status;
    }),
  );
  return crates.filter((_, index) => statuses[index] !== 200);
}

// sokf-implements: six5536/rust:#rust-4_ac-1
// sokf-implements: six5536/rust:#rust-4_ac-2
// sokf-implements: six5536/rust:#rust-7_ac-1
// Returns whether any crate of `crates` is left to publish. If crates.io doesn't
// answer, it writes the error to standard error, and it returns `true` because
// `publish:rust` asks crates.io again when it runs, while a wrong `false` would make
// the publish job skip the step that obtains the token for crates.io.
export async function needed(crates: Package[], fetcher: Fetch): Promise<boolean> {
  try {
    return (await unpublished(crates, fetcher)).length > 0;
  } catch (error) {
    console.error(`rust:publish:needed: crates.io didn't answer: ${String(error)}`);
    return true;
  }
}

if (import.meta.main) {
  // A crate is publishable unless Cargo reports `publish = false`, as an empty list.
  const publishable = workspacePackages("--locked").filter((crate) => crate.publish?.length !== 0);

  if (process.argv[2] === "needed") {
    console.log((await needed(publishable, fetch)) ? "true" : "false");
  } else if ((process.env.PUBLISH_DISABLED ?? "") !== "") {
    console.error(
      `publish:rust: publishing is disabled here: ${process.env.PUBLISH_DISABLED ?? ""}`,
    );
    process.exit(1);
  } else if (publishable.length > 0) {
    const left = await unpublished(publishable, fetch);
    if (left.length > 0) {
      const excluded = publishable.filter((crate) => !left.includes(crate)).map((c) => c.name);
      const args = [
        "publish",
        "--workspace",
        "--locked",
        ...excluded.flatMap((name) => ["--exclude", name]),
      ];
      if (process.env.PUBLISH_DRY_RUN === "true") {
        args.push("--dry-run");
      }
      const result = spawnSync("cargo", args, { stdio: "inherit" });
      if (result.status !== 0) {
        process.exit(1);
      }
    }
  }
}
