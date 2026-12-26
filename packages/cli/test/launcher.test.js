"use strict";

// Runs the launcher with a stand-in for the platform's binary. The stand-in is
// Node.js itself, so most tests give it a script with `-e`.

const assert = require("node:assert");
const { spawn, spawnSync } = require("node:child_process");
const { once } = require("node:events");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { test } = require("node:test");
const { binaryName, selectPackage } = require("../lib/binary");

const PACKAGE = path.join(__dirname, "..");
// Windows has no signals that a launcher could pass on.
const unix = { skip: process.platform === "win32" };
// The time, in milliseconds, after which a test kills a launcher that still runs.
const DEADLINE = 20_000;

const temporary = fs.mkdtempSync(path.join(os.tmpdir(), "launcher-"));
process.on("exit", () => fs.rmSync(temporary, { recursive: true, force: true }));

/**
 * Installs the launcher in the directory `name`, with a platform package whose
 * binary `place` writes to the path that it gets. Returns the launcher's path.
 */
function install(name, place) {
  const root = path.join(temporary, name);
  for (const part of ["bin", "lib", "package.json"]) {
    fs.cpSync(path.join(PACKAGE, part), path.join(root, part), { recursive: true });
  }
  const platformPackage = selectPackage(process.platform, process.arch);
  const bin = path.join(root, "node_modules", platformPackage, "bin");
  fs.mkdirSync(bin, { recursive: true });
  place(path.join(bin, binaryName(process.platform)));
  return path.join(root, "bin", "cli.js");
}

const cli = install("launcher", (binary) => {
  if (process.platform === "win32") {
    fs.copyFileSync(process.execPath, binary);
  } else {
    fs.symlinkSync(process.execPath, binary);
  }
});

/** The environment without the variables that change how Node.js runs a script. */
function environment() {
  const env = { ...process.env };
  for (const name of ["NODE_OPTIONS", "NODE_PATH", "NODE_TEST_CONTEXT"]) {
    delete env[name];
  }
  return env;
}

/** Runs a launcher to its end, with `input` on its standard input. */
function run(launcher, args, input = "") {
  return spawnSync(process.execPath, [launcher, ...args], {
    encoding: "utf8",
    env: environment(),
    input,
    timeout: DEADLINE,
  });
}

function isRunning(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

/** Kills each process that still runs in the process group of `leader`. */
function killGroup(leader) {
  try {
    process.kill(-leader, "SIGKILL");
  } catch {
    // Every process of the group has already ended.
  }
}

/**
 * Starts the launcher with a stand-in that runs `script` and then keeps running.
 * After the stand-in has run `script`, calls `check` with the processes, and at
 * the end kills each one that still runs. `command` gets the arguments of
 * Node.js that start the launcher, and returns the program to start and its
 * arguments.
 */
async function withBinary(script, check, command = (args) => [process.execPath, args]) {
  const endless = `${script}; setInterval(() => {}, 1000); console.log(process.pid);`;
  const [program, args] = command([cli, "-e", endless]);
  const launcher = spawn(program, args, {
    detached: true,
    env: environment(),
    stdio: ["ignore", "pipe", "inherit"],
  });
  const exited = once(launcher, "exit");
  const closed = once(launcher, "close");
  const deadline = setTimeout(() => {
    killGroup(launcher.pid);
  }, DEADLINE);
  let output = "";
  launcher.stdout.setEncoding("utf8").on("data", (text) => {
    output += text;
  });
  let binary;
  try {
    while (!output.includes("\n")) {
      const [text] = await Promise.race([once(launcher.stdout, "data"), exited]);
      assert.strictEqual(typeof text, "string", "the launcher ended before the binary was ready");
    }
    binary = Number(output.split("\n", 1)[0]);
    await check({
      launcher,
      binary,
      /**
       * Waits until the launcher ends, checks that the binary has ended too, and
       * returns the launcher's exit code, signal, and output.
       */
      async end() {
        const [code, signal] = await exited;
        assert.strictEqual(isRunning(binary), false, "the binary outlives the launcher");
        await closed;
        return { code, signal, output };
      },
    });
  } finally {
    clearTimeout(deadline);
    killGroup(launcher.pid);
  }
}

for (const signal of ["SIGTERM", "SIGINT", "SIGHUP"]) {
  test(`${signal} ends the binary, and the launcher ends by the same signal`, unix, () =>
    withBinary("", async ({ launcher, end }) => {
      launcher.kill(signal);
      assert.strictEqual((await end()).signal, signal);
    }),
  );

  // sokf-tests: six5536/rust-cli-npm:#clinpm-1_ac-2
  test(`the launcher waits for a binary that handles ${signal}`, unix, () => {
    const slowly = `setTimeout(() => { console.log("done"); process.exit(3); }, 300)`;
    return withBinary(`process.on("${signal}", () => ${slowly})`, async ({ launcher, end }) => {
      launcher.kill(signal);
      const { code, output } = await end();
      assert.strictEqual(code, 3);
      assert.match(output, /done/u);
    });
  });
}

// sokf-tests: six5536/rust-cli-npm:#clinpm-1_ac-3
test("a signal that only the binary got gives the exit code 128 plus its number", unix, () => {
  const script = `process.kill(process.pid, "SIGTERM"); setInterval(() => {}, 1000)`;
  const result = run(cli, ["-e", script]);
  assert.strictEqual(result.signal, null);
  assert.strictEqual(result.status, 143);
});

// sokf-tests: six5536/rust-cli-npm:#clinpm-1_ac-3
test("a signal other than the one passed on gives the exit code 128 plus its number", unix, () => {
  const script = `process.on("SIGTERM", () => process.kill(process.pid, "SIGKILL"))`;
  return withBinary(script, async ({ launcher, end }) => {
    launcher.kill("SIGTERM");
    assert.strictEqual((await end()).code, 137);
  });
});

const noBash = !unix.skip && spawnSync("bash", ["-c", ":"]).status !== 0;
test("a shell stops a loop around the launcher at Ctrl+C", { skip: unix.skip || noBash }, () => {
  const loop = 'for i in 1 2; do "$@"; echo "after $i"; done';
  return withBinary(
    "",
    async ({ launcher: shell, end }) => {
      // A terminal sends the signal to each process of the group.
      process.kill(-shell.pid, "SIGINT");
      const { signal, output } = await end();
      assert.strictEqual(signal, "SIGINT");
      assert.doesNotMatch(output, /after/u);
    },
    (args) => ["bash", ["-c", loop, "bash", process.execPath, ...args]],
  );
});

/**
 * Writes `script` to the file `name`, and returns a `command` for `withBinary`
 * that runs the script in the launcher's process before the launcher.
 */
function preloaded(name, script) {
  const file = path.join(temporary, name);
  fs.writeFileSync(file, script);
  return (args) => [process.execPath, ["--require", file, ...args]];
}

test("the launcher waits for a binary to which it can't send a signal", unix, () => {
  // The launcher can't send a signal to another user's process, such as one
  // started by `sudo`.
  const refuse = `require("node:child_process").ChildProcess.prototype.kill = function () {
    this.emit("error", new Error("kill EPERM"));
    return false;
  };`;
  return withBinary(
    "setTimeout(() => process.exit(4), 1000)",
    async ({ launcher, end }) => {
      launcher.kill("SIGTERM");
      assert.strictEqual((await end()).code, 4);
    },
    preloaded("refuse.js", refuse),
  );
});

test("a launcher not ended by its own signal exits with 128 plus the number", unix, () =>
  // The first process of a container ignores a signal that it sends itself.
  withBinary(
    "",
    async ({ launcher, end }) => {
      launcher.kill("SIGTERM");
      assert.strictEqual((await end()).code, 143);
    },
    preloaded("ignore.js", "process.kill = () => true;"),
  ),
);

test("a signal that arrives after the end of the binary still ends the launcher", unix, () => {
  const late = `
    const { ChildProcess } = require("node:child_process");
    const { emit } = ChildProcess.prototype;
    ChildProcess.prototype.emit = function (name, ...args) {
      const heard = emit.call(this, name, ...args);
      if (name === "exit") {
        process.kill(process.pid, "SIGINT");
      }
      return heard;
    };`;
  return withBinary(
    "",
    async ({ binary, end }) => {
      process.kill(binary, "SIGINT");
      assert.strictEqual((await end()).signal, "SIGINT");
    },
    preloaded("late.js", late),
  );
});

// sokf-tests: six5536/rust-cli-npm:#clinpm-1_ac-1
// sokf-tests: six5536/rust-cli-npm:#clinpm-1_ac-2
test("the binary gets the arguments and the streams, and the launcher its exit code", () => {
  const script = `
    process.stdin.on("data", (text) => process.stdout.write(text));
    process.stdin.on("end", () => {
      process.stderr.write(JSON.stringify(process.argv.slice(1)));
      process.exitCode = 7;
    });`;
  const result = run(cli, ["-e", script, "a b", "--", "--c"], "input");
  assert.strictEqual(result.stdout, "input");
  assert.strictEqual(result.stderr, '["a b","--","--c"]');
  assert.strictEqual(result.status, 7);
});

// sokf-tests: six5536/rust-cli-npm:#clinpm-1_ac-7
test("a binary that isn't executable gives a message and the exit code 1", unix, () => {
  const launcher = install("not-executable", (binary) => {
    fs.writeFileSync(binary, "", { mode: 0o644 });
  });
  const result = run(launcher, []);
  assert.match(result.stderr, /^failed to run \S+: .*EACCES\n$/u);
  assert.strictEqual(result.status, 1);
});

// Node.js throws `ETXTBSY` instead of emitting it as an event. Systems other than
// Linux don't give the error reliably.
const notLinux = { skip: process.platform !== "linux" };
// sokf-tests: six5536/rust-cli-npm:#clinpm-1_ac-7
test("a binary that is open for writing gives a message and the exit code 1", notLinux, () => {
  let file;
  const launcher = install("busy", (binary) => {
    fs.copyFileSync("/bin/sh", binary);
    fs.chmodSync(binary, 0o755);
    file = fs.openSync(binary, "r+");
  });
  try {
    const result = run(launcher, []);
    assert.match(result.stderr, /^failed to run \S+: .*ETXTBSY\n$/u);
    assert.strictEqual(result.status, 1);
  } finally {
    fs.closeSync(file);
  }
});
