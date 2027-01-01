// Tests launcher-build.mts in a scratch project, with stand-ins for the programs that it
// runs. The stand-in for cargo writes the binary only for the arguments of the release
// build.

import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import { failureCause } from "./lib/failure-cause.mts";
import {
  command,
  runScript,
  writeLauncher,
  writePlatformPackage,
  writeStandIn,
} from "./lib/launcher-scratch.mts";
import { t } from "./launcher-build.mts";

// The function `build` runs the build for Windows on another system, where the script runs
// no smoke test. On Windows, every test is skipped, because the script starts its programs
// without a shell, and Windows can't run the stand-ins without one.
const skip = process.platform === "win32" ? "Windows can't run the stand-ins" : false;
const target = "x86_64-pc-windows-msvc";
const binary = `${command}.exe`;
const cargo = cargoStandIn("build", target, binary);

// The code of a stand-in for cargo that writes the file `file` for the release build of
// `rustTarget`. `subcommand` is the cargo subcommand of that build, such as `zigbuild`.
function cargoStandIn(subcommand: string, rustTarget: string, file: string): string {
  return `const { mkdirSync, writeFileSync } = require("node:fs");
const release = ${JSON.stringify(`target/${rustTarget}/release`)};
const expected = "${subcommand} --release --locked --target ${rustTarget} --bin ${command}";
if (process.argv.slice(2).join(" ") === expected) {
  mkdirSync(release, { recursive: true });
  writeFileSync(release + ${JSON.stringify(`/${file}`)}, "the binary");
}
`;
}

// Runs the build of win32-x64 in a scratch project whose launcher lists `listed`, and
// whose packages/ contains two packages for win32-x64. Then calls `body` with the
// project's folder, and the script's exit code and output.
async function build(
  listed: string[],
  body: (project: string, status: number | null, output: string) => void,
): Promise<void> {
  const scratch = mkdtempSync(join(tmpdir(), "launcher-build-"));
  try {
    const project = join(scratch, "project");
    writeLauncher(project, listed);
    writePlatformPackage(project, "example-node-win32-x64", "win32-x64");
    writePlatformPackage(project, "tool-win32-x64", "win32-x64");
    writeStandIn(scratch, "rustup", "");
    writeStandIn(scratch, "cargo", cargo);
    const outcome = await runScript(scratch, project, "launcher-build.mts", [target, "win32-x64"]);
    body(project, outcome.status, outcome.output);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

test("the build copies the binary into the listed package of the platform", { skip }, async () => {
  await build(["@example/tool-win32-x64"], (project, status, output) => {
    assert.equal(status, 0, output);
    const packages = join(project, "packages");
    assert.equal(
      readFileSync(join(packages, "tool-win32-x64", "bin", binary), "utf8"),
      "the binary",
    );
    assert.equal(readFileSync(join(project, "dist", "win32-x64", binary), "utf8"), "the binary");
    assert.ok(!existsSync(join(packages, "example-node-win32-x64", "bin")));
  });
});

test("the build fails where the launcher lists no package for the platform", { skip }, async () => {
  await build(["@example/tool-linux-x64"], (project, status, output) => {
    assert.equal(status, 1, output);
    const message = t("noPackage", { platform: "win32-x64" });
    assert.ok(output.includes(t("error", { message })), output);
    assert.ok(!existsSync(join(project, "packages", "tool-win32-x64", "bin")));
  });
});

const muslTarget = "aarch64-unknown-linux-musl";
const muslBinary = join("target", muslTarget, "release", command);
// The code of a stand-in for readelf that prints the headers of a dynamically linked
// binary, with the line of the interpreter in French unless LC_ALL is C.
const dynamicHeaders = `const english = process.env.LC_ALL === "C";
console.log("Program Headers:");
console.log(english ? "[Requesting program interpreter: /lib/ld.so]" : "[Interpréteur demandé]");
`;
const killed = 'process.kill(process.pid, "SIGKILL");';

// Runs the build of linux-arm64 on a machine whose language is French, and then calls
// `body` with whether the build copied the binary to dist/, and with the script's exit
// code and output. `programs` maps the name of a program to the code of its stand-in. The
// PATH contains only the stand-ins and Node.js, so a program without a stand-in is missing.
async function buildMusl(
  programs: Record<string, string>,
  body: (copied: boolean, status: number | null, output: string) => void,
): Promise<void> {
  const scratch = mkdtempSync(join(tmpdir(), "launcher-build-"));
  try {
    const project = join(scratch, "project");
    writeLauncher(project, ["@example/tool-linux-arm64"]);
    writePlatformPackage(project, "tool-linux-arm64", "linux-arm64");
    const bin = join(scratch, "bin");
    mkdirSync(bin);
    symlinkSync(process.execPath, join(bin, "node"));
    const standIns = {
      rustup: "",
      cargo: cargoStandIn("zigbuild", muslTarget, command),
      // On a linux-arm64 machine, the build also runs the smoke test, through mise.
      mise: "",
      ...programs,
    };
    for (const [name, code] of Object.entries(standIns)) {
      writeStandIn(scratch, name, code);
    }
    const args = [muslTarget, "linux-arm64"];
    const extra = { PATH: bin, LC_ALL: "fr_FR.UTF-8", LANGUAGE: "fr" };
    const outcome = await runScript(scratch, project, "launcher-build.mts", args, extra);
    const copied = existsSync(join(project, "dist", "linux-arm64", command));
    body(copied, outcome.status, outcome.output);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

test("the build of a musl target passes with a statically linked binary", { skip }, async () => {
  const readelf = 'console.log("Program Headers:");';
  await buildMusl({ readelf }, (copied, status, output) => {
    assert.equal(status, 0, output);
    assert.ok(copied);
  });
});

test(
  "the build of a musl target refuses a dynamically linked binary, whatever the machine's language",
  { skip },
  async () => {
    await buildMusl({ readelf: dynamicHeaders }, (copied, status, output) => {
      assert.equal(status, 1, output);
      const message = t("dynamic", { path: muslBinary });
      assert.ok(output.includes(t("error", { message })), output);
      assert.ok(!copied);
    });
  },
);

test(
  "the build of a musl target fails where readelf fails, and gives the cause",
  { skip },
  async () => {
    const failures: [Record<string, string>, string][] = [
      [{}, "spawnSync readelf ENOENT"],
      [{ readelf: "process.exitCode = 1;" }, failureCause({ signal: null, status: 1 })],
      [{ readelf: killed }, failureCause({ signal: "SIGKILL", status: null })],
      [{ readelf: 'console.error("not an ELF file"); process.exitCode = 1;' }, "not an ELF file"],
      // readelf exits with 0 where the binary is truncated, or has no program headers.
      [{ readelf: 'console.error("Too many program headers");' }, "Too many program headers"],
      [{ readelf: 'console.log("There are no program headers");' }, t("noHeaders")],
    ];
    for (const [programs, reason] of failures) {
      await buildMusl(programs, (copied, status, output) => {
        assert.equal(status, 1, output);
        const message = t("headersUnreadable", { path: muslBinary, reason });
        assert.ok(output.includes(t("error", { message })), output);
        assert.ok(!copied);
      });
    }
  },
);

test("the build gives the cause where cargo ends on a signal", { skip }, async () => {
  await buildMusl({ cargo: killed }, (copied, status, output) => {
    assert.equal(status, 1, output);
    const message = t("commandFailed", {
      command: `cargo zigbuild --release --locked --target ${muslTarget} --bin ${command}`,
      reason: failureCause({ signal: "SIGKILL", status: null }),
    });
    assert.ok(output.includes(t("error", { message })), output);
    assert.ok(!copied);
  });
});

const intelTarget = "x86_64-apple-darwin";
const intelBinary = join("target", intelTarget, "release", command);

// Runs the build of darwin-x64 as on the machine `host`, such as darwin-arm64, and then
// calls `body` with the runs of mise and arch, one a line, and with the script's exit code
// and output. `arch` is the code of the stand-in for arch, which runs after the stand-in
// records its run. Without it, arch is missing.
async function buildIntel(
  host: string,
  arch: string | undefined,
  body: (runs: string[], status: number | null, output: string) => void,
): Promise<void> {
  const scratch = mkdtempSync(join(tmpdir(), "launcher-build-"));
  try {
    const project = join(scratch, "project");
    writeLauncher(project, ["@example/tool-darwin-x64"]);
    writePlatformPackage(project, "tool-darwin-x64", "darwin-x64");
    const bin = join(scratch, "bin");
    mkdirSync(bin);
    symlinkSync(process.execPath, join(bin, "node"));
    const log = join(scratch, "runs.txt");
    const record = (name: string): string =>
      `const run = ["${name}", ...process.argv.slice(2)].join(" ");
require("node:fs").appendFileSync(${JSON.stringify(log)}, run + "\\n");
`;
    writeStandIn(scratch, "rustup", "");
    writeStandIn(scratch, "cargo", cargoStandIn("build", intelTarget, command));
    writeStandIn(scratch, "mise", record("mise"));
    if (arch !== undefined) {
      writeStandIn(scratch, "arch", record("arch") + arch);
    }
    const [platform, processor] = host.split("-");
    const hostCode = `Object.defineProperty(process, "platform", { value: "${platform}" });
Object.defineProperty(process, "arch", { value: "${processor}" });`;
    const extra = {
      PATH: bin,
      NODE_OPTIONS: `--import=data:text/javascript,${encodeURIComponent(hostCode)}`,
    };
    const args = [intelTarget, "darwin-x64"];
    const outcome = await runScript(scratch, project, "launcher-build.mts", args, extra);
    const runs = existsSync(log) ? readFileSync(log, "utf8").trimEnd().split("\n") : [];
    body(runs, outcome.status, outcome.output);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

test("the build runs the darwin-x64 binary under Rosetta on an arm64 Mac", { skip }, async () => {
  await buildIntel("darwin-arm64", "", (runs, status, output) => {
    assert.equal(status, 0, output);
    assert.deepEqual(runs, [`arch -x86_64 ${intelBinary} --version`]);
  });
});

test("the build runs the smoke test on a host of the binary's platform", { skip }, async () => {
  await buildIntel("darwin-x64", "", (runs, status, output) => {
    assert.equal(status, 0, output);
    assert.deepEqual(runs, ["mise run -q test:smoke"]);
  });
});

test("the build runs no binary that the host can't run", { skip }, async () => {
  await buildIntel("linux-x64", "", (runs, status, output) => {
    assert.equal(status, 0, output);
    assert.deepEqual(runs, []);
  });
});

test(
  "the build fails where the binary fails under Rosetta, and gives the binary and the cause",
  { skip },
  async () => {
    const failures: [string | undefined, string][] = [
      // arch exits with 1 where Rosetta is missing.
      ["process.exitCode = 1;", failureCause({ signal: null, status: 1 })],
      [killed, failureCause({ signal: "SIGKILL", status: null })],
      [undefined, "spawnSync arch ENOENT"],
    ];
    for (const [arch, reason] of failures) {
      await buildIntel("darwin-arm64", arch, (_runs, status, output) => {
        assert.equal(status, 1, output);
        const message = t("commandFailed", {
          command: `arch -x86_64 ${intelBinary} --version`,
          reason,
        });
        assert.ok(output.includes(t("error", { message })), output);
      });
    }
  },
);
