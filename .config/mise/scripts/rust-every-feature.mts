// Runs a subcommand of cargo over the workspace with every feature, as rust-tests.mts
// builds the tests, so that the lint and the docs share one check build, and the tests
// and the doc tests one full build. A crate that sets `[package.metadata.coverage]
// skip = true` in its Cargo.toml runs with its default features instead, in a separate
// run, because its features needn't all be on together.
//
// The arguments before a `--` are cargo's, and those after it go to the tool run by the
// subcommand, such as clippy.
//
// Usage: rust-every-feature.mts <subcommand> [<option>...] [-- <option of the tool>...]

import { spawnSync } from "node:child_process";
import process from "node:process";
import { type Package, workspacePackages } from "./lib/cargo-metadata.mts";
import { catalogue } from "./lib/catalogue.mts";
import { measuredCrates, skippedCrates } from "./rust-tests.mts";

export const t = catalogue({
  usage: "usage: rust-every-feature.mts <subcommand> [<option>...] [-- <option of the tool>...]",
  notStarted: "{{command}} failed to start: {{reason}}",
});

// Returns the arguments of each run of cargo for the arguments `args` over the crates
// `packages`: one run with every feature for the crates that aren't skipped, and one
// with the default features for the skipped ones. It leaves out a run without a crate, and
// a run of the doc tests in which no crate can have any, because `cargo test --doc` fails
// where it finds no library.
export function featureRuns(args: string[], packages: Package[]): string[][] {
  const split = args.indexOf("--");
  const [cargoArgs, toolArgs] =
    split === -1 ? [args, []] : [args.slice(0, split), args.slice(split)];
  const runnable = cargoArgs.includes("--doc")
    ? packages.filter((p) => p.docTestable !== false)
    : packages;
  const skipped = skippedCrates(packages);
  const runs: string[][] = [];
  if (measuredCrates(runnable).length > 0) {
    const exclude = skipped.flatMap((name) => ["--exclude", name]);
    runs.push([...cargoArgs, "--workspace", ...exclude, "--all-features", ...toolArgs]);
  }
  if (skippedCrates(runnable).length > 0) {
    runs.push([...cargoArgs, ...skipped.flatMap((name) => ["-p", name]), ...toolArgs]);
  }
  return runs;
}

// Runs `command` with `args`, and returns its exit code.
export type Run = (command: string, args: string[]) => number;

// Runs `command` with `args`, with its output on the terminal. The exit code of a command
// that fails to start, or that ends on a signal, is 1.
export const run: Run = (command, args) => {
  const result = spawnSync(command, args, { stdio: "inherit" });
  if (result.error !== undefined) {
    console.error(t("notStarted", { command, reason: result.error.message }));
  }
  return result.status ?? 1;
};

// Runs cargo with each list of arguments returned by featureRuns for `args` and
// `packages`, and stops at the first run that fails. Returns the exit code of that run, or
// 0 where each run passes.
export function runEveryFeature(args: string[], packages: Package[], runner: Run = run): number {
  for (const cargoArgs of featureRuns(args, packages)) {
    const status = runner("cargo", cargoArgs);
    if (status !== 0) {
      return status;
    }
  }
  return 0;
}

function main(args: string[]): number {
  const subcommand = args.at(0);
  if (subcommand === undefined || subcommand.startsWith("-")) {
    console.error(t("usage"));
    return 2;
  }
  return runEveryFeature(args, workspacePackages());
}

if (import.meta.main) {
  process.exitCode = main(process.argv.slice(2));
}
