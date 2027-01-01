// The environment of each child process started by a test of a script, which isolates
// the process from the machine and from the process that runs the test. The environment
// contains only the variables on the lists below, because a list of variables to leave
// out would grow with each tool, and would miss each variable that nobody knows of. HOME is
// a folder in the test's scratch folder, and only mise keeps its folders on the machine,
// so that a child process finds the tools installed by mise.
//
// Give a test's variables to its child processes, and never set them in the test's own
// process, because the change would leak into every other test of that process.

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import process from "node:process";

// The variables passed on with the calling process's values on every platform. rustup's
// proxies of cargo and rustc, which mise puts on the PATH, read RUSTUP_TOOLCHAIN.
const passed = ["PATH", "TMPDIR", "TEMP", "TMP", "RUSTUP_TOOLCHAIN"];

// The variables with which a process connects to the network through a proxy, and trusts
// the proxy's certificates. A test that downloads, such as one that installs a tool with mise,
// gives them to the option `pass`.
export const networkVariables: readonly string[] = [
  "HTTPS_PROXY",
  "https_proxy",
  "HTTP_PROXY",
  "http_proxy",
  "NO_PROXY",
  "no_proxy",
  "NODE_EXTRA_CA_CERTS",
  "SSL_CERT_FILE",
  "SSL_CERT_DIR",
];

// The variables required by native Windows to start a process and to run a program
// that a process starts, such as cmd.exe, git, or npm's shims.
const windowsPassed = [
  "SystemRoot",
  "SystemDrive",
  "windir",
  "ComSpec",
  "PATHEXT",
  "ProgramData",
  "ProgramFiles",
  "ProgramFiles(x86)",
  "CommonProgramFiles",
  "PROCESSOR_ARCHITECTURE",
];

export interface TestEnvOptions {
  // The names of other variables of the calling process to pass on, such as
  // SSH_AUTH_SOCK. A name that the calling process doesn't set is left out.
  pass?: readonly string[];
  // The environment of the calling process. The tests of this module set it.
  from?: NodeJS.ProcessEnv;
  // The platform. The tests of this module set it.
  platform?: NodeJS.Platform;
}

// The value of the variable `name` in `env`, or undefined where it's unset or empty, as
// mise reads it. Native Windows ignores the case of a variable's name.
function read(env: NodeJS.ProcessEnv, name: string, platform: NodeJS.Platform): string | undefined {
  const value =
    platform === "win32"
      ? Object.entries(env).find(([key]) => key.toUpperCase() === name.toUpperCase())?.[1]
      : env[name];
  return value === undefined || value === "" ? undefined : value;
}

// The folders used by mise outside the test, derived from the calling process's
// environment by mise's own rules: each MISE_*_DIR variable, else the XDG folder of its
// kind, else the platform's default folder below the home folder.
function miseFolders(
  env: NodeJS.ProcessEnv,
  platform: NodeJS.Platform,
): {
  MISE_DATA_DIR: string;
  MISE_CONFIG_DIR: string;
  MISE_CACHE_DIR: string;
  MISE_STATE_DIR: string;
  MISE_RUSTUP_HOME: string;
  MISE_CARGO_HOME: string;
} {
  const get = (name: string): string | undefined => read(env, name, platform);
  const home =
    (platform === "win32" ? get("USERPROFILE") : get("HOME")) ??
    (platform === process.platform ? homedir() : "/");
  const cacheHome =
    get("XDG_CACHE_HOME") ??
    (platform === "darwin"
      ? join(home, "Library", "Caches")
      : platform === "win32"
        ? (get("TEMP") ?? tmpdir())
        : join(home, ".cache"));
  const dataHome =
    get("XDG_DATA_HOME") ??
    (platform === "win32"
      ? (get("LOCALAPPDATA") ?? join(home, "AppData", "Local"))
      : join(home, ".local", "share"));
  return {
    MISE_DATA_DIR: get("MISE_DATA_DIR") ?? join(dataHome, "mise"),
    MISE_CONFIG_DIR:
      get("MISE_CONFIG_DIR") ?? join(get("XDG_CONFIG_HOME") ?? join(home, ".config"), "mise"),
    MISE_CACHE_DIR: get("MISE_CACHE_DIR") ?? join(cacheHome, "mise"),
    MISE_STATE_DIR:
      get("MISE_STATE_DIR") ?? join(get("XDG_STATE_HOME") ?? join(home, ".local", "state"), "mise"),
    MISE_RUSTUP_HOME: get("MISE_RUSTUP_HOME") ?? get("RUSTUP_HOME") ?? join(home, ".rustup"),
    MISE_CARGO_HOME: get("MISE_CARGO_HOME") ?? get("CARGO_HOME") ?? join(home, ".cargo"),
  };
}

// The environment of a child process of a test whose scratch folder is `scratch`. The
// function makes the folder `home` in `scratch`, and on native Windows the folders of
// APPDATA and LOCALAPPDATA in it. A test adds each other variable that it needs to the
// result.
export function testEnv(scratch: string, options: TestEnvOptions = {}): Record<string, string> {
  const from = options.from ?? process.env;
  const platform = options.platform ?? process.platform;
  const env: Record<string, string> = {};
  for (const name of [
    ...passed,
    ...(platform === "win32" ? windowsPassed : []),
    ...(options.pass ?? []),
  ]) {
    const value = read(from, name, platform);
    if (value !== undefined) {
      env[name] = value;
    }
  }
  const home = join(scratch, "home");
  mkdirSync(home, { recursive: true });
  env.HOME = home;
  if (platform === "win32") {
    env.USERPROFILE = home;
    env.APPDATA = join(home, "AppData", "Roaming");
    env.LOCALAPPDATA = join(home, "AppData", "Local");
    mkdirSync(env.APPDATA, { recursive: true });
    mkdirSync(env.LOCALAPPDATA, { recursive: true });
  }
  const mise = miseFolders(from, platform);
  return {
    ...env,
    ...mise,
    // rustup and cargo find the toolchains and the tools installed by mise in mise's
    // folders, which are the folders that they use outside the test.
    RUSTUP_HOME: mise.MISE_RUSTUP_HOME,
    CARGO_HOME: mise.MISE_CARGO_HOME,
    GIT_CONFIG_NOSYSTEM: "1",
    // Git looks for a repository no higher than the scratch folder, so a folder in the
    // scratch folder is outside every repository unless a repository in the scratch
    // folder contains it.
    GIT_CEILING_DIRECTORIES: dirname(scratch),
    GIT_AUTHOR_NAME: "Ada Example",
    GIT_AUTHOR_EMAIL: "ada@example.com",
    GIT_COMMITTER_NAME: "Ada Example",
    GIT_COMMITTER_EMAIL: "ada@example.com",
  };
}

// Runs `body` with a new temporary folder, for a test that has no scratch folder, and
// removes the folder after `body` returns or throws.
export function inTempFolder<T>(body: (folder: string) => T): T {
  const folder = mkdtempSync(join(tmpdir(), "test-env-"));
  try {
    return body(folder);
  } finally {
    rmSync(folder, { recursive: true, force: true });
  }
}

// Makes a git repository in the folder `folder` of the scratch folder `scratch`, with one
// commit and the tags `tags` on it, for a test of a script that reads the release tags.
export function makeTaggedRepository(
  scratch: string,
  folder: string,
  tags: readonly string[] = [],
): void {
  const env = testEnv(scratch);
  for (const args of [
    ["init", "--quiet"],
    ["commit", "--quiet", "--allow-empty", "--message", "chore: start the project"],
    ...tags.map((tag) => ["tag", tag]),
  ]) {
    execFileSync("git", args, { cwd: folder, env });
  }
}
