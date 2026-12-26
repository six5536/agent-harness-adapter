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
import { measuredCrates, skippedCrates } from "./rust-tests.mts";

// sokf-implements: six5536/rust:#rust-2_ac-1
// sokf-implements: six5536/rust:#rust-2_ac-2
// Returns the arguments of each run of cargo for the arguments `args` over the crates
// `packages`: one run with every feature for the crates that aren't skipped, and one
// with the default features for the skipped ones. It leaves out a run without a crate.
export function featureRuns(args: string[], packages: Package[]): string[][] {
  const split = args.indexOf("--");
  const [cargoArgs, toolArgs] =
    split === -1 ? [args, []] : [args.slice(0, split), args.slice(split)];
  const skipped = skippedCrates(packages);
  const runs: string[][] = [];
  if (measuredCrates(packages).length > 0) {
    const exclude = skipped.flatMap((name) => ["--exclude", name]);
    runs.push([...cargoArgs, "--workspace", ...exclude, "--all-features", ...toolArgs]);
  }
  if (skipped.length > 0) {
    runs.push([...cargoArgs, ...skipped.flatMap((name) => ["-p", name]), ...toolArgs]);
  }
  return runs;
}

function main(args: string[]): number {
  const subcommand = args.at(0);
  if (subcommand === undefined || subcommand.startsWith("-")) {
    console.error(
      "usage: rust-every-feature.mts <subcommand> [<option>...] [-- <option of the tool>...]",
    );
    return 2;
  }
  for (const run of featureRuns(args, workspacePackages())) {
    const result = spawnSync("cargo", run, { stdio: "inherit" });
    if (result.error !== undefined) {
      console.error(`cargo failed to start: ${result.error.message}`);
    }
    if (result.status !== 0) {
      return result.status ?? 1;
    }
  }
  return 0;
}

if (import.meta.main) {
  process.exitCode = main(process.argv.slice(2));
}
