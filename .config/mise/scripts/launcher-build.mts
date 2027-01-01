// Builds the release binary for one Rust target, and copies it to dist/<platform> and
// to the bin/ folder of the platform's package under packages/. On the host's
// platform, it then runs the smoke tests. On an arm64 Mac, it runs the binary for Intel
// Macs once, under Rosetta.
//
// Usage: launcher-build.mts <rust-target> <platform>

import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import process from "node:process";
import { catalogue } from "./lib/catalogue.mts";
import { failureCause } from "./lib/failure-cause.mts";
import { binaryName, packageFor, readManifest } from "./lib/launcher-packages.mts";

export const t = catalogue({
  error: "build: {{message}}",
  usage: "usage: launcher-build.mts <rust-target> <platform>",
  commandFailed: "{{command}} failed: {{reason}}",
  noBin: "packages/cli/package.json has no bin: add an entry for the command",
  headersUnreadable: "can't read the headers of {{path}}: {{reason}}",
  noHeaders: "readelf found no program headers",
  dynamic: "{{path}} is dynamically linked, but a musl build must be statically linked",
  noPackage: "the launcher's optionalDependencies list no package under packages/ for {{platform}}",
});

function fail(message: string): never {
  console.error(t("error", { message }));
  process.exit(1);
}

function run(command: string, args: string[]): void {
  const result = spawnSync(command, args, { encoding: "utf8", stdio: "inherit" });
  if (result.status !== 0) {
    const reason = failureCause(result);
    fail(t("commandFailed", { command: [command, ...args].join(" "), reason }));
  }
}

// The program headers of the binary `path`, as readelf prints them in English. In another
// language, readelf translates the words that the build looks for.
function programHeaders(path: string): string {
  const result = spawnSync("readelf", ["-l", path], {
    encoding: "utf8",
    env: { ...process.env, LC_ALL: "C" },
  });
  if (result.status !== 0) {
    fail(t("headersUnreadable", { path, reason: failureCause(result) }));
  }
  // readelf also exits with 0 where it can't read the headers of a truncated binary.
  if (!result.stdout.includes("Program Headers:")) {
    fail(t("headersUnreadable", { path, reason: result.stderr.trim() || t("noHeaders") }));
  }
  return result.stdout;
}

function main(): void {
  const target = process.argv.at(2);
  const platform = process.argv.at(3);
  if (target === undefined || platform === undefined) {
    fail(t("usage"));
  }

  const command =
    Object.keys(readManifest(join("packages", "cli")).bin ?? {}).at(0) ?? fail(t("noBin"));
  const binary = binaryName(platform, command);
  const musl = target.endsWith("-musl");

  run("rustup", ["target", "add", target]);
  run("cargo", [
    musl ? "zigbuild" : "build",
    "--release",
    "--locked",
    "--target",
    target,
    "--bin",
    command,
  ]);

  const built = join("target", target, "release", binary);
  if (musl && programHeaders(built).includes("program interpreter")) {
    fail(t("dynamic", { path: built }));
  }

  mkdirSync(join("dist", platform), { recursive: true });
  copyFileSync(built, join("dist", platform, binary));

  const packageDirectory = packageFor(platform);
  if (packageDirectory === undefined) {
    fail(t("noPackage", { platform }));
  }
  mkdirSync(join(packageDirectory, "bin"), { recursive: true });
  copyFileSync(built, join(packageDirectory, "bin", binary));
  chmodSync(join(packageDirectory, "bin", binary), 0o755);

  // The smoke tests run the launcher, which picks the package of the host's platform, so they
  // can't test the binary that runs under Rosetta. The command arch fails where Rosetta is
  // missing, so the build never passes without the run.
  const host = `${process.platform}-${process.arch}`;
  if (platform === host) {
    run("mise", ["run", "-q", "test:smoke"]);
  } else if (platform === "darwin-x64" && host === "darwin-arm64") {
    run("arch", ["-x86_64", built, "--version"]);
  }
}

if (import.meta.main) {
  main();
}
