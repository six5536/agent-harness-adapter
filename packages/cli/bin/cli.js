#!/usr/bin/env node
"use strict";

// Finds the prebuilt binary for this platform and runs it, with the launcher's
// arguments and standard streams. The launcher passes on the signals that ask it
// to end, waits until the binary has ended, and then ends as `endAs` describes.

const { spawn } = require("node:child_process");
const { resolveBinary, exitCode, commandName } = require("../lib/binary");

// On Windows, a process can't send a signal to another process, and the console
// sends Ctrl+C to the binary itself.
const SIGNALS = process.platform === "win32" ? [] : ["SIGTERM", "SIGINT", "SIGHUP"];

let binary;
try {
  binary = resolveBinary(process.platform, process.arch);
} catch (err) {
  process.stderr.write(`${err.message}\n`);
  process.exit(1);
}

let child;
const passedOn = new Set();

function passOn(signal) {
  passedOn.add(signal);
  child.kill(signal);
}

// sokf-implements: six5536/rust-cli-npm:#clinpm-1_ac-7
function failToRun(err) {
  process.stderr.write(`failed to run ${commandName()}: ${err.message}\n`);
  process.exit(1);
}

/**
 * Ends the launcher after the binary. If the binary ended by a signal that the
 * launcher also got, the launcher ends by the same signal, because a shell that
 * gets Ctrl+C continues its loop after a program that exits, even with the code
 * 130. In every other case, the launcher exits with the code from `exitCode`.
 */
function endAs(status, signal) {
  const code = exitCode({ status, signal });
  if (!passedOn.has(signal)) {
    process.exit(code);
  }
  // The first process of a container ignores a signal that it sends itself, so
  // such a launcher exits with the code after a second.
  setTimeout(() => process.exit(code), 1000);
  process.removeListener(signal, passOn);
  process.kill(process.pid, signal);
}

// The launcher sets the handlers before it starts the binary, so that no signal
// ends the launcher alone.
for (const signal of SIGNALS) {
  process.on(signal, passOn);
}

// sokf-implements: six5536/rust-cli-npm:#clinpm-1_ac-1
try {
  child = spawn(binary, process.argv.slice(2), { stdio: "inherit" });
} catch (err) {
  failToRun(err);
}

// Node.js also emits `error` for a signal that it can't send, but the binary then
// still runs.
child.on("error", (err) => {
  if (child.pid === undefined) {
    failToRun(err);
  }
});
child.on("exit", (status, signal) => {
  // A terminal sends the signal of Ctrl+C to the launcher and to the binary, and
  // Node.js can report the end of the binary before it runs the launcher's
  // handler. The wait gives the handler time to run.
  const wait = SIGNALS.includes(signal) && !passedOn.has(signal) ? 500 : 0;
  setTimeout(endAs, wait, status, signal);
});
