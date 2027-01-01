// Publishes to crates.io each crate of the workspace whose version crates.io lacks, except
// a crate whose `publish` setting doesn't allow crates.io. Where cargo's default registry
// is another one, it publishes nothing if a crate left to publish lists no registry.
// With `needed`, prints whether a crate is left to publish.
//
// Usage: rust-publish.mts [needed]

import { spawnSync } from "node:child_process";
import process from "node:process";
import { isRecord, type Package, workspacePackages } from "./lib/cargo-metadata.mts";
import { catalogue } from "./lib/catalogue.mts";
import { failureCause } from "./lib/failure-cause.mts";

export const t = catalogue({
  lookupFailed: "{{task}}: can't look up the crates on crates.io: {{reason}}",
  // Each of `crates` is a crate's name, its version, and the status in brackets.
  errorStatus: "crates.io answered with an unexpected status: {{crates}}",
  leftOut: "publish:rust: left out, because their `publish` lists lack crates-io: {{crates}}",
  noRegistry:
    'publish:rust: published nothing, because the cargo configuration sets "{{registry}}" as the default registry instead of crates-io, and these crates list no registry in `publish`: {{crates}}. In the Cargo.toml of each, set `publish = ["crates-io"]` to publish the crate to crates.io, or `publish = false` or a list of other registries to leave it out.',
  defaultFailed:
    "publish:rust: published nothing, because cargo didn't give its default registry: {{reason}}",
  notAName: "the key `{{key}}` of the cargo configuration isn't a string",
  disabled: "publish:rust: publishing is disabled here: {{reason}}",
});

// Sends a request to crates.io and returns the status of the response, as `fetch`
// does. A test passes a stand-in for crates.io.
export type Fetch = (url: string, init: RequestInit) => Promise<{ status: number }>;

// Runs cargo with `args` and returns its exit status, or null where cargo doesn't start
// or ends on a signal. A test passes a stand-in for cargo.
export type Cargo = (args: string[]) => number | null;

// Returns whether the `publish` setting of `crate` allows crates.io. Cargo reports null for
// a crate that any registry can take, an empty list for `publish = false`, and otherwise
// the names of the registries, where crates.io is `crates-io`.
function allowsCratesIo(crate: Package): boolean {
  return crate.publish === null || crate.publish.includes("crates-io");
}

// Returns each crate of `crates` that can be published to crates.io and whose version
// crates.io lacks, which crates.io reports with the status `404`. The promise rejects if
// crates.io doesn't answer within 30 s, or answers with a status other than `200` and
// `404`, such as `429`, because crates.io can then already have the version, and
// `cargo publish` fails on such a version.
export async function unpublished(crates: Package[], fetcher: Fetch): Promise<Package[]> {
  const answers = await Promise.all(
    crates
      .filter((crate) => allowsCratesIo(crate))
      .map(async (crate) => {
        const url = `https://crates.io/api/v1/crates/${crate.name}/${crate.version}`;
        const { status } = await fetcher(url, {
          headers: { "User-Agent": "pack-publish" },
          signal: AbortSignal.timeout(30_000),
        });
        return { crate, status };
      }),
  );
  const errors = answers.filter(({ status }) => status !== 200 && status !== 404);
  if (errors.length > 0) {
    const listed = errors.map((e) => `${e.crate.name} ${e.crate.version} (${String(e.status)})`);
    throw new Error(t("errorStatus", { crates: listed.join(", ") }));
  }
  return answers.filter(({ status }) => status === 404).map(({ crate }) => crate);
}

// Returns the message of `error`, with the detail of its cause where it has one. When the
// network fails, the message of the error thrown by `fetch` is only `fetch failed`, and the
// cause gives the detail. Where each address of the host refused the connection, the cause
// has an empty message, and only its code, such as `ECONNREFUSED`, gives the detail.
function reasonOf(error: unknown): string {
  if (!(error instanceof Error)) {
    return String(error);
  }
  const { cause } = error;
  if (!(cause instanceof Error)) {
    return error.message;
  }
  const detail = cause.message === "" && "code" in cause ? String(cause.code) : cause.message;
  return `${error.message}: ${detail}`;
}

// Returns the string at `key` in the table `name` of `tables`, or undefined where the key
// isn't set. Throws where the value isn't a string, because `cargo publish --registry`
// ignores such a mistake, and the crates would then go to crates.io.
function nameAt(tables: unknown, name: string, key: string): string | undefined {
  const table = isRecord(tables) ? tables[name] : undefined;
  const value = isRecord(table) ? table[key] : undefined;
  if (value !== undefined && typeof value !== "string") {
    throw new Error(t("notAName", { key: `${name}.${key}` }));
  }
  return value;
}

// Returns the default registry of the cargo configuration that applies in the folder `cwd`
// with the environment `env`, or undefined where neither sets one, which means crates.io.
// Where no default is set, a source that replaces crates.io counts as the default, because
// cargo refuses to publish there without `--registry`. Throws if cargo can't read its
// configuration.
//
// `cargo config get` is unstable, and RUSTC_BOOTSTRAP makes a stable cargo accept it. No
// stable command gives the default registry, and only cargo knows every file that it reads.
// The pinned nightly doesn't need the variable, but a publish job may not have it.
export function defaultRegistry(cwd: string, env: NodeJS.ProcessEnv): string | undefined {
  // Cargo leaves the variable out of the configuration that it prints. It prefers the
  // variable to its files, even where the variable is empty.
  if (env.CARGO_REGISTRY_DEFAULT !== undefined) {
    return env.CARGO_REGISTRY_DEFAULT;
  }
  // The output is the whole configuration, because cargo fails on a key that isn't set.
  // Never print it: it can contain tokens.
  const result = spawnSync("cargo", ["-Zunstable-options", "config", "get", "--format", "json"], {
    cwd,
    encoding: "utf8",
    env: { ...env, RUSTC_BOOTSTRAP: "1" },
  });
  if (result.status !== 0) {
    throw new Error(failureCause(result));
  }
  const config: unknown = JSON.parse(result.stdout);
  const sources = isRecord(config) ? config.source : undefined;
  return nameAt(config, "registry", "default") ?? nameAt(sources, "crates-io", "replace-with");
}

// Returns whether each crate of `crates` that lists no registry can go to crates.io, which
// it can only where the default registry, returned by `defaultOf`, is crates.io. Otherwise,
// it writes the reason to standard error.
function defaultIsCratesIo(crates: Package[], defaultOf: () => string | undefined): boolean {
  const unlisted = crates.filter((crate) => crate.publish === null);
  if (unlisted.length === 0) {
    return true;
  }
  let registry: string | undefined;
  try {
    registry = defaultOf();
  } catch (error) {
    console.error(t("defaultFailed", { reason: reasonOf(error) }));
    return false;
  }
  if (registry === undefined || registry === "crates-io") {
    return true;
  }
  console.error(t("noRegistry", { registry, crates: unlisted.map((c) => c.name).join(", ") }));
  return false;
}

function reportFailedLookup(task: string, error: unknown): void {
  console.error(t("lookupFailed", { task, reason: reasonOf(error) }));
}

// Returns whether any crate of `crates` is left to publish. If the lookup on crates.io
// fails, it writes the error to standard error, and it returns `true` because
// `publish:rust` asks crates.io again when it runs, while a wrong `false` would make
// the publish job skip the step that obtains the token for crates.io.
export async function needed(crates: Package[], fetcher: Fetch): Promise<boolean> {
  try {
    return (await unpublished(crates, fetcher)).length > 0;
  } catch (error) {
    reportFailedLookup("publish:needed:rust", error);
    return true;
  }
}

// Publishes each crate of `crates` returned by `unpublished`, and returns whether that
// succeeded. `crates` is every crate of the workspace, because `cargo publish --workspace`
// otherwise fails on a crate for another registry, or publishes it there. If the lookup on
// crates.io fails for any crate, it writes the error to standard error, and publishes none.
// It also lists there each crate left out for another registry. Otherwise, a run that
// publishes nothing for that reason would pass without a message.
//
// `defaultOf` returns cargo's default registry, as `defaultRegistry` does. Where that isn't
// crates.io, a crate that lists no registry can be a private one, and crates.io never
// removes a published version, so the function publishes nothing if such a crate is left.
export async function publish(
  crates: Package[],
  fetcher: Fetch,
  cargo: Cargo,
  defaultOf: () => string | undefined,
): Promise<boolean> {
  const elsewhere = crates.filter((c) => c.publish?.length !== 0 && !allowsCratesIo(c));
  if (elsewhere.length > 0) {
    console.error(t("leftOut", { crates: elsewhere.map((c) => c.name).join(", ") }));
  }
  let left: Package[];
  try {
    left = await unpublished(crates, fetcher);
  } catch (error) {
    reportFailedLookup("publish:rust", error);
    return false;
  }
  if (left.length === 0) {
    return true;
  }
  if (!defaultIsCratesIo(left, defaultOf)) {
    return false;
  }
  const excluded = crates.filter((crate) => !left.includes(crate));
  const excludes = excluded.flatMap((crate) => ["--exclude", crate.name]);
  // Without `--registry`, cargo refuses crates whose `publish` settings differ. The option
  // overrides the default registry, so `defaultIsCratesIo` has to come first.
  const args = ["publish", "--workspace", "--locked", "--registry", "crates-io", ...excludes];
  return cargo(args) === 0;
}

if (import.meta.main) {
  const crates = workspacePackages("--locked");

  if (process.argv[2] === "needed") {
    console.log((await needed(crates, fetch)) ? "true" : "false");
  } else if ((process.env.PUBLISH_DISABLED ?? "") === "") {
    const dryRun = process.env.PUBLISH_DRY_RUN === "true" ? ["--dry-run"] : [];
    const cargo: Cargo = (args) =>
      spawnSync("cargo", [...args, ...dryRun], { stdio: "inherit" }).status;
    const defaultOf = (): string | undefined => defaultRegistry(process.cwd(), process.env);
    if (!(await publish(crates, fetch, cargo, defaultOf))) {
      process.exit(1);
    }
  } else {
    console.error(t("disabled", { reason: process.env.PUBLISH_DISABLED ?? "" }));
    process.exit(1);
  }
}
