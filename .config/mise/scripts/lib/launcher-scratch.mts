// Writes a scratch project with the launcher and its platform packages, and runs a script
// of the pack in it, for the tests of the scripts. Every name in the packages is invented.

import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import process from "node:process";
import { testEnv } from "./test-env.mts";

const scripts = join(import.meta.dirname, "..");

// The command run by the scratch project's launcher.
export const command = "example-tool";

export interface Outcome {
  status: number | null;
  output: string;
}

// Writes the package.json of the folder `name` of packages/, and returns the folder.
export function writePackage(
  project: string,
  name: string,
  manifest: Record<string, unknown>,
): string {
  const directory = join(project, "packages", name);
  mkdirSync(directory, { recursive: true });
  writeFileSync(join(directory, "package.json"), JSON.stringify(manifest));
  return directory;
}

// Writes the launcher's package.json, whose optionalDependencies list the packages `listed`.
export function writeLauncher(project: string, listed: string[]): string {
  return writePackage(project, "cli", {
    name: "@example/tool",
    version: "1.2.3",
    bin: { [command]: "bin/cli.js" },
    optionalDependencies: Object.fromEntries(listed.map((name) => [name, "1.2.3"])),
  });
}

// Writes the package.json of a package for one platform, such as linux-x64.
export function writePlatformPackage(project: string, folder: string, platform: string): string {
  const [os = "", cpu = ""] = platform.split("-");
  return writePackage(project, folder, {
    name: `@example/${folder}`,
    version: "1.2.3",
    os: [os],
    cpu: [cpu],
  });
}

// Writes a stand-in for the program `name`, a Node.js program with the code `code`, to
// the folder bin/ of `scratch`, which `runScript` puts first on the PATH.
export function writeStandIn(scratch: string, name: string, code: string): void {
  const bin = join(scratch, "bin");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, `${name}.stand-in.cjs`), code);
  writeFileSync(
    join(bin, name),
    `#!/usr/bin/env node\nrequire(${JSON.stringify(`./${name}.stand-in.cjs`)});\n`,
    { mode: 0o755 },
  );
  // cmd.exe runs the .cmd file.
  writeFileSync(join(bin, `${name}.cmd`), `@node "%~dp0${name}.stand-in.cjs" %*\r\n`);
}

// Runs the script `script` of the pack in the folder `project`, with the variables
// `extra` added to the test environment of the scratch folder `scratch`. The run is
// asynchronous, so that a server in the test's process can answer the script.
export function runScript(
  scratch: string,
  project: string,
  script: string,
  args: string[] = [],
  extra: Record<string, string> = {},
): Promise<Outcome> {
  const env = testEnv(scratch);
  const path = [join(scratch, "bin"), env.PATH].join(delimiter);
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, [join(scripts, script), ...args], {
      cwd: project,
      env: { ...env, PATH: path, ...extra },
      stdio: ["ignore", "pipe", "pipe"],
    });
    let output = "";
    const read = (chunk: string): void => {
      output += chunk;
    };
    child.stdout.setEncoding("utf8").on("data", read);
    child.stderr.setEncoding("utf8").on("data", read);
    child.on("error", reject);
    child.on("close", (status) => {
      resolve({ status, output });
    });
  });
}
