// Tests how rust-tests.mts builds cargo's arguments for a tier, with and without the
// coverage, and which runs of cargo a tier makes, without running cargo.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import process from "node:process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { inTempFolder, testEnv } from "./lib/test-env.mts";
import type { Package } from "./lib/cargo-metadata.mts";
import {
  cleanArgs,
  coverageArgs,
  leftOutFilters,
  leftOutLines,
  measuredCrates,
  parseTier,
  plainArgs,
  runTier,
  selectArgs,
  serviceFilters,
  skippedArgs,
  skippedCrates,
  type ServiceFilter,
  t,
  type Tier,
  toolchainArgs,
} from "./rust-tests.mts";

function crate(name: string, metadata: unknown = null): Package {
  return {
    name,
    version: "0.1.0",
    manifest: `/w/crates/${name}/Cargo.toml`,
    publish: null,
    metadata,
  };
}

const skip = { coverage: { skip: true } };

test("the tier is fast, slow, ci, or local, and any other argument is refused with the usage", () => {
  for (const tier of ["fast", "slow", "ci", "local"]) {
    assert.equal(parseTier([tier]), tier);
  }
  for (const args of [[], ["platform"], ["fast", "slow"]]) {
    assert.throws(() => parseTier(args), new RangeError(t("usage")));
  }
});

test("the script stops at another argument with the code of a usage error", () => {
  const path = fileURLToPath(new URL("rust-tests.mts", import.meta.url));
  inTempFolder((dir) => {
    const result = spawnSync(process.execPath, [path, "platform"], {
      encoding: "utf8",
      env: testEnv(dir),
    });
    assert.equal(result.status, 2);
    assert.equal(result.stderr, `${t("usage")}\n`);
  });
});

test("a crate whose manifest sets coverage.skip to true is skipped", () => {
  const packages = [
    crate("lib"),
    crate("py", skip),
    crate("app", { coverage: { skip: false } }),
    crate("node", { coverage: { skip: "true" } }),
  ];
  assert.deepEqual(measuredCrates(packages), ["lib", "app", "node"]);
  assert.deepEqual(skippedCrates(packages), ["py"]);
});

test("without a nightly toolchain, cargo runs its own", () => {
  assert.deepEqual(toolchainArgs(), []);
  assert.deepEqual(toolchainArgs(""), []);
  assert.deepEqual(toolchainArgs("nightly-2026-11-05"), ["+nightly-2026-11-05"]);
});

// sokf-tests: six5536/rust:#st-1
test("the fast tier selects the tests that aren't ignored, and each other tier the ignored tests of its own", () => {
  assert.deepEqual(selectArgs("fast"), ["--no-tests=pass"]);
  assert.deepEqual(selectArgs("slow"), ["--run-ignored", "only", "--no-tests=pass"]);
  assert.deepEqual(selectArgs("ci").slice(3), [
    "--ignore-default-filter",
    "-E",
    "test(/(^|::)ci_only::/) and not test(/(^|::)local_only::/)",
  ]);
  assert.deepEqual(selectArgs("local").slice(3), [
    "--ignore-default-filter",
    "-E",
    "test(/(^|::)local_only::/)",
  ]);
});

// sokf-tests: six5536/rust:#st-1
test("the default filter of nextest leaves out the tests in the modules ci_only and local_only", () => {
  const settings = readFileSync(new URL("../../nextest.toml", import.meta.url), "utf8");
  const pattern = /^default-filter = "not test\(\/(.+)\/\)"$/mu.exec(settings)?.[1];
  assert.ok(pattern !== undefined, settings);
  const leftOutNames = new RegExp(pattern, "u");
  for (const name of ["ci_only::pushes", "git::ci_only::pushes", "speed::local_only::parses"]) {
    assert.ok(leftOutNames.test(name), name);
  }
  for (const name of ["pushes", "git::ci_only_too::pushes", "git::not_local_only::parses"]) {
    assert.ok(!leftOutNames.test(name), name);
  }
});

test("each tier passes without a test, with and without the coverage, in the measured and the skipped crates", () => {
  for (const tier of ["fast", "slow", "ci", "local"] as const) {
    const runs = {
      plain: plainArgs(tier, []),
      coverage: coverageArgs(tier, undefined, []),
      skipped: skippedArgs(tier, ["py"]),
    };
    for (const [name, args] of Object.entries(runs)) {
      const passes = args.filter((arg) => arg === "--no-tests=pass");
      assert.equal(passes.length, 1, `${tier}, ${name}: ${args.join(" ")}`);
    }
  }
});

// sokf-tests: six5536/rust:#st-2
test("a tier builds the measured crates with every feature", () => {
  assert.deepEqual(plainArgs("fast", []), [
    "nextest",
    "run",
    "--workspace",
    "--all-features",
    "--no-tests=pass",
  ]);
  assert.deepEqual(plainArgs("slow", ["py"]), [
    "nextest",
    "run",
    "--workspace",
    "--exclude",
    "py",
    "--all-features",
    "--run-ignored",
    "only",
    "--no-tests=pass",
  ]);
});

test("a tier builds the skipped crates with their default features", () => {
  assert.deepEqual(skippedArgs("fast", ["py", "node"]), [
    "nextest",
    "run",
    "-p",
    "py",
    "-p",
    "node",
    "--no-tests=pass",
  ]);
  assert.deepEqual(skippedArgs("slow", ["py"]), [
    "nextest",
    "run",
    "-p",
    "py",
    "--run-ignored",
    "only",
    "--no-tests=pass",
  ]);
});

test("with the coverage, a tier selects the same tests, with every feature and the locked dependencies, and keeps its counts without a report", () => {
  for (const tier of ["fast", "slow", "ci", "local"] as const) {
    assert.deepEqual(coverageArgs(tier, "nightly-2026-11-05", ["py"]), [
      "+nightly-2026-11-05",
      "llvm-cov",
      "nextest",
      "--workspace",
      "--exclude",
      "py",
      "--all-features",
      "--locked",
      ...selectArgs(tier),
      "--no-report",
    ]);
    // The same crates, features, and selection as without the coverage.
    assert.deepEqual(
      coverageArgs(tier, undefined, ["py"])
        .slice(2)
        .filter((arg) => arg !== "--locked" && arg !== "--no-report"),
      plainArgs(tier, ["py"]).slice(2),
    );
  }
});

test("the clean keeps the locked dependencies", () => {
  assert.deepEqual(cleanArgs("nightly"), [
    "+nightly",
    "llvm-cov",
    "clean",
    "--workspace",
    "--locked",
  ]);
});

// Runs the tier `tier` with a fake cargo, which exits with `status` from each call whose
// arguments include `failing`.
function run(
  tier: Tier,
  packages: Package[],
  coverage = "",
  failing = "",
  status = 100,
  leftOut: ServiceFilter[] = [],
) {
  const calls: string[][] = [];
  const err: string[] = [];
  const code = runTier({
    tier,
    packages,
    coverage,
    toolchain: "nightly",
    leftOut,
    cargo: (args) => {
      calls.push(args);
      return args.includes(failing) ? status : 0;
    },
    error: (line) => {
      err.push(line);
    },
  });
  return { code, calls, err };
}

test("without the coverage, a tier runs the measured crates, then the skipped ones", () => {
  const result = run("fast", [crate("lib"), crate("py", skip)]);
  assert.equal(result.code, 0);
  assert.deepEqual(result.calls, [plainArgs("fast", ["py"]), skippedArgs("fast", ["py"])]);
});

test("a workspace without a skipped crate makes one run", () => {
  assert.deepEqual(run("slow", [crate("lib")]).calls, [plainArgs("slow", [])]);
});

test("the first tier of a run with the coverage removes the earlier counts, and a later tier keeps them", () => {
  const packages = [crate("lib"), crate("py", skip)];
  assert.deepEqual(run("fast", packages, "start").calls, [
    cleanArgs("nightly"),
    coverageArgs("fast", "nightly", ["py"]),
    skippedArgs("fast", ["py"]),
  ]);
  assert.deepEqual(run("slow", packages, "continue").calls, [
    coverageArgs("slow", "nightly", ["py"]),
    skippedArgs("slow", ["py"]),
  ]);
});

test("where every crate is skipped, a tier runs them alone, with the coverage too", () => {
  for (const coverage of ["", "start"]) {
    assert.deepEqual(run("fast", [crate("py", skip)], coverage).calls, [
      skippedArgs("fast", ["py"]),
    ]);
  }
});

test("a failed run of cargo fails the tier with its code, before the next run", () => {
  const result = run("fast", [crate("lib"), crate("py", skip)], "", "--all-features");
  assert.equal(result.code, 100);
  assert.equal(result.calls.length, 1);
});

test("a failed clean fails the tier before the tests, with a message", () => {
  const result = run("fast", [crate("lib")], "start", "clean", 1);
  assert.equal(result.code, 1);
  assert.deepEqual(result.calls, [cleanArgs("nightly")]);
  assert.deepEqual(result.err, [t("cleanFailed")]);
});

const postgresql = "test(/(^|::)needs_postgresql::/)";
const services = {
  RUST_TESTS_SERVICE_POSTGRESQL: postgresql,
  RUST_TESTS_SERVICE_OBJECT_STORE: "test(/(^|::)needs_object_store::/)",
  RUST_TESTS_SERVICE_EMPTY: " ",
  RUST_TESTS_SERVICES: "test(/other/)",
  PATH: "/usr/bin",
};

test("the filters of the services are the variables RUST_TESTS_SERVICE_<NAME> that aren't empty, in the order of their names", () => {
  assert.deepEqual(serviceFilters(services), [
    {
      variable: "RUST_TESTS_SERVICE_OBJECT_STORE",
      filter: "test(/(^|::)needs_object_store::/)",
    },
    { variable: "RUST_TESTS_SERVICE_POSTGRESQL", filter: postgresql },
  ]);
  assert.deepEqual(serviceFilters({ PATH: "/usr/bin" }), []);
});

test("the tiers leave out the tests of the services only in CI on macOS and Windows", () => {
  const filters = serviceFilters(services);
  for (const platform of ["darwin", "win32"] as const) {
    assert.deepEqual(leftOutFilters({ ...services, CI: "true" }, platform), filters);
    for (const ci of [undefined, "", "false", "0"]) {
      assert.deepEqual(leftOutFilters({ ...services, CI: ci }, platform), []);
    }
  }
  for (const platform of ["linux", "freebsd"] as const) {
    assert.deepEqual(leftOutFilters({ ...services, CI: "true" }, platform), []);
  }
});

test("each tier adds the filters of the services that it leaves out to its own selection", () => {
  const leftOut = serviceFilters(services);
  const without =
    "not ((test(/(^|::)needs_object_store::/)) or (test(/(^|::)needs_postgresql::/)))";
  assert.deepEqual(selectArgs("fast", leftOut), ["--no-tests=pass", "-E", without]);
  assert.deepEqual(selectArgs("slow", leftOut), [
    "--run-ignored",
    "only",
    "--no-tests=pass",
    "-E",
    without,
  ]);
  assert.deepEqual(selectArgs("ci", leftOut).slice(3), [
    "--ignore-default-filter",
    "-E",
    `(test(/(^|::)ci_only::/) and not test(/(^|::)local_only::/)) and ${without}`,
  ]);
  assert.deepEqual(selectArgs("local", leftOut).slice(3), [
    "--ignore-default-filter",
    "-E",
    `(test(/(^|::)local_only::/)) and ${without}`,
  ]);
  for (const tier of ["fast", "slow", "ci", "local"] as const) {
    assert.deepEqual(selectArgs(tier, []), selectArgs(tier));
  }
});

test("every run of a tier, with and without the coverage, leaves out the tests of the services", () => {
  const leftOut = serviceFilters({ RUST_TESTS_SERVICE_POSTGRESQL: postgresql });
  const packages = [crate("lib"), crate("py", skip)];
  assert.deepEqual(run("fast", packages, "", "", 100, leftOut).calls, [
    plainArgs("fast", ["py"], leftOut),
    skippedArgs("fast", ["py"], leftOut),
  ]);
  assert.deepEqual(run("slow", packages, "start", "", 100, leftOut).calls, [
    cleanArgs("nightly"),
    coverageArgs("slow", "nightly", ["py"], leftOut),
    skippedArgs("slow", ["py"], leftOut),
  ]);
  for (const args of run("ci", packages, "", "", 100, leftOut).calls) {
    assert.ok((args.at(-1) ?? "").endsWith(`and not ((${postgresql}))`), args.join(" "));
  }
});

test("a tier prints the variable of each service whose tests it leaves out, and why", () => {
  const leftOut = serviceFilters({ RUST_TESTS_SERVICE_POSTGRESQL: postgresql });
  const values = { variable: "RUST_TESTS_SERVICE_POSTGRESQL", filter: postgresql };
  assert.deepEqual(leftOutLines("fast", leftOut, "darwin"), [
    t("leftOut", { tier: "fast", ...values, platform: "macOS" }),
  ]);
  assert.deepEqual(leftOutLines("slow", leftOut, "win32"), [
    t("leftOut", { tier: "slow", ...values, platform: "Windows" }),
  ]);
  assert.deepEqual(leftOutLines("fast", [], "darwin"), []);
});
