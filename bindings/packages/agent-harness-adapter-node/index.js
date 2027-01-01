"use strict";

// agent-harness-adapter for Node: one agent setup, every coding agent.
//
// The package installs instructions, skills, and hooks into Claude Code,
// Codex, Gemini CLI, GitHub Copilot, Cursor, Factory Droid, Pi, OpenCode, Kilo
// Code, Qwen Code, Devin, and any agent that reads `AGENTS.md`. The project
// keeps them once, in `AGENTS.md` and `.agents/` (the config), or a tool
// declares them in its manifest. A hook reads and writes Claude Code's format
// in every harness, through `parseHook`, `answerHook`, and `runHook`. A call
// refused by the library throws an `Error` with the library's message, except
// a call of `follow`, which returns the refusal.

const { StringDecoder } = require("node:string_decoder");

const { loadAddon } = require("./addon");

const native = loadAddon();
const versions = JSON.parse(native.versions());

/** The addon's `[path, json]` for a manifest file's path, a manifest object, or `null` for the config. */
function source(manifest) {
  if (manifest === null || manifest === undefined) {
    return [null, null];
  }
  if (typeof manifest === "string") {
    return [manifest, null];
  }
  if (manifest && typeof manifest === "object") {
    return [null, JSON.stringify(manifest)];
  }
  throw new TypeError(
    "manifest: give a manifest file's path, a manifest object, or null for the config",
  );
}

function options(harnesses, opts = {}) {
  return JSON.stringify({
    harnesses: harnesses ?? [],
    scope: opts.scope ?? null,
    root: opts.root ?? null,
    home: opts.home ?? null,
    force: opts.force ?? false,
  });
}

/**
 * Install the manifest's integration (the config's when `manifest` is `null`)
 * for `harnesses` (ids, or "all"). From the config, the call adds them to the
 * project's list of harnesses, and makes the setup match the whole list. Without
 * `harnesses`, it follows the list as it is.
 */
function install(manifest, harnesses, opts) {
  return JSON.parse(native.install(...source(manifest), options(harnesses, opts)));
}

/**
 * Take the manifest's integration back out of `harnesses` (ids, or "all" for
 * the installed ones). A part edited by hand stays unless `force` is `true`.
 * A part read by another installed harness stays. From the config, the call
 * also takes the named ids off the project's list of harnesses, and "all" leaves
 * the list as it is. A call that names no harness does nothing.
 */
function uninstall(manifest, harnesses, opts) {
  return JSON.parse(native.uninstall(...source(manifest), options(harnesses, opts)));
}

/**
 * The state of each part, for `harnesses` or the installed ones. From a config
 * that lists harnesses, a call without `harnesses` also gives the state for the
 * listed ones.
 */
function status(manifest, harnesses, opts) {
  return JSON.parse(native.status(...source(manifest), options(harnesses, opts)));
}

/**
 * Each file of a part edited by hand, for `harnesses` or the installed ones,
 * as `{harness, part, path, expected, found}`: `expected` is the text that
 * `install` would write, and `found` the text found.
 */
function edits(manifest, harnesses, opts) {
  return JSON.parse(native.edits(...source(manifest), options(harnesses, opts)));
}

/**
 * Write `text` as the project's own: plain text right after the tool's block,
 * one time in each file of an installed harness's instructions. When no file
 * contains the block, write the text in `AGENTS.md` at project scope, and throw
 * at any other scope. A file that already has the text there isn't written.
 * Returns `{report}`, a report to print unchanged. A `text` that isn't valid
 * Unicode throws an error, and no file changes.
 */
function keepInstructions(manifest, text, opts) {
  // Node.js gives the addon U+FFFD for each half of a surrogate pair, so the
  // addon would write a changed text. With the flag `u`, the pattern matches
  // only a half without its other half. `isWellFormed` needs Node.js 20.
  if (/\p{Surrogate}/u.test(text)) {
    throw new Error("text: not valid Unicode: it contains half of a surrogate pair");
  }
  return JSON.parse(native.keepInstructions(...source(manifest), text, options([], opts)));
}

/**
 * Hand over the tool's instructions (without them, `follow` takes the tool's
 * block out of every harness), the start of each command that an agent can run
 * without asking, a text to keep as the project's own, and whether its block
 * comes last. The library removes each command that an earlier call had and
 * this one leaves out. The library chooses every file, and takes the harnesses
 * from the project's list. For a project without a list, a call with
 * instructions or allowed commands at the project scope writes the first one
 * into the config.
 * Returns `{report, exit, kept}`, not a promise: a report to print unchanged,
 * the command's exit code, and whether a file has the text to keep. `kept` is
 * `null` without a text to keep. The function never throws.
 */
function follow(tool, opts) {
  opts = opts ?? {};
  if (typeof tool !== "string") {
    const keep = opts.keep ?? null;
    const noText = keep === null || (typeof keep === "string" && keep.trim() === "");
    return {
      report: "error: give the tool's name as a string\n",
      exit: 2,
      kept: noText ? null : false,
    };
  }
  return JSON.parse(
    native.follow(
      tool,
      JSON.stringify({
        instructions: opts.instructions ?? null,
        allow_commands: opts.allowCommands ?? null,
        keep: opts.keep ?? null,
        block_order: opts.blockOrder ?? null,
        scope: opts.scope ?? null,
        root: opts.root ?? null,
        home: opts.home ?? null,
      }),
    ),
  );
}

/**
 * The hook contract's input for what `harness` sent at `event`: Claude Code's
 * input, with `harness` and `tool_kind`. A `text` that doesn't parse gives an
 * input with only `hook_event_name`, `harness`, and the cause as `parse_error`.
 */
function parseHook(harness, event, text) {
  return JSON.parse(native.parseHook(harness, event, text));
}

/** What the hook command writes for `answer`, Claude Code's answer JSON, as `harness` expects it: `{stdout, stderr, exit}`. */
function answerHook(harness, event, answer) {
  return JSON.parse(native.answerHook(harness, event, JSON.stringify(answer)));
}

/**
 * Be a hook command: read the harness's input on stdin, call
 * `decide(input)`, write what the harness expects, and resolve to the exit
 * code. `decide` returns Claude Code's answer JSON, `null` to allow, or a
 * promise of either. At an event that a hook can deny, an input that doesn't
 * parse is denied without a call of `decide`. `io` gives the stdin, stdout, and stderr (default:
 * `process`).
 */
async function runHook(harness, event, decide, io = process) {
  // A chunk of bytes can end inside a character, so the decoder keeps the
  // character's first bytes until the next chunk.
  const decoder = new StringDecoder("utf8");
  let text = "";
  for await (const chunk of io.stdin) {
    text += ArrayBuffer.isView(chunk) ? decoder.write(chunk) : chunk;
  }
  text += decoder.end();
  const { input, denial } = JSON.parse(native.readHook(harness, event, text));
  const out = denial ?? answerHook(harness, event, (await decide(input)) ?? {});
  if (out.stderr) {
    io.stderr.write(out.stderr);
  }
  io.stdout.write(out.stdout);
  return out.exit;
}

/** The JSON Schema of "manifest", "hooks", "hook-input", "hook-answer", or "result". */
function schema(contract) {
  return JSON.parse(native.schema(contract));
}

module.exports = {
  install,
  uninstall,
  status,
  edits,
  keepInstructions,
  follow,
  parseHook,
  answerHook,
  runHook,
  schema,
  version: versions.version,
  MANIFEST_VERSION: versions.manifest,
};
