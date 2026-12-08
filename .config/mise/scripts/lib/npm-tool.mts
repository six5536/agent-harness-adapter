// Runs a tool that npm installed, such as pakf, sokf, or smllm. On Windows, npm's shim of
// a tool is a .cmd file, which Node.js runs only through a shell. There the tool runs
// through a shell, as one command string built by cmdLine, because Node.js deprecates
// arguments passed with the shell option. Elsewhere it runs without a shell.

import { spawnSync } from "node:child_process";
import type { SpawnSyncOptionsWithStringEncoding, SpawnSyncReturns } from "node:child_process";
import process from "node:process";

// Quotes an argument for cmd.exe, which reads a doubled quote inside quotes as a quote.
// cmd.exe still expands %VAR% inside quotes, and a program reads the closing quote of an
// argument that ends in a backslash as escaped, so an argument must contain neither.
// The paths and ids that the callers pass contain neither.
export function quoteForCmd(arg: string): string {
  return `"${arg.replaceAll('"', '""')}"`;
}

// Builds the command line that cmd.exe runs. It quotes each argument. It also quotes a
// tool given by its path, because a path can contain a space. It leaves a tool's bare
// name unquoted, because a batch file found by cmd.exe on the PATH under a quoted name
// might take the current folder for its own folder. mise's launcher of an npm tool is
// such a batch file, and it then doesn't find the tool's code. A bare name of an npm tool
// needs no quotes.
export function cmdLine(tool: string, args: string[]): string {
  const command = /[/\\]/.test(tool) ? quoteForCmd(tool) : tool;
  return [command, ...args.map((arg) => quoteForCmd(arg))].join(" ");
}

export function runNpmTool(
  tool: string,
  args: string[],
  options: Omit<SpawnSyncOptionsWithStringEncoding, "encoding"> = {},
  platform: NodeJS.Platform = process.platform,
): SpawnSyncReturns<string> {
  const withEncoding: SpawnSyncOptionsWithStringEncoding = { ...options, encoding: "utf8" };
  return platform === "win32"
    ? spawnSync(cmdLine(tool, args), {
        ...withEncoding,
        shell: true,
      })
    : spawnSync(tool, args, withEncoding);
}
