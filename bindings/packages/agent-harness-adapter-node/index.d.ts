/**
 * agent-harness-adapter for Node: one agent setup, every coding agent.
 * The objects that the functions take and return follow the JSON Schemas
 * printed by `agent-harness-adapter schema`.
 * @packageDocumentation
 */

/** Where to install: the project, the user's home directory, or the project's git-ignored files. */
export type Scope = "project" | "user" | "local";

/** The options of {@link install}, {@link uninstall}, {@link status}, {@link edits}, and {@link keepInstructions}. */
export interface Options {
  /** The scope (default: "project"). */
  scope?: Scope;
  /** The project directory (default: the config's project when the manifest is `null`, outside user scope, else the working directory). */
  root?: string;
  /** The home directory (default: `HOME`, else `USERPROFILE`). */
  home?: string;
}

/** The options of {@link install}. */
export interface InstallOptions extends Options {
  /**
   * Overwrite parts edited by hand: `true` for every part not declined, or a
   * list of part names. The config declines a part with `[harness.<id>] without = [...]`.
   */
  force?: boolean | string[];
}

/** One file of a part edited by hand: the text that `install` would write, and the text found. */
export interface Edit {
  harness: string;
  part: string;
  /** The file, relative to the root. */
  path: string;
  expected: string;
  found: string;
}

/** What {@link keepInstructions} did. */
export interface Kept {
  /** A report to print unchanged. */
  report: string;
}

/** The options of {@link follow}, which takes the tool's name as a separate argument. */
export interface FollowOptions {
  /** The scope (default: "project"). */
  scope?: Scope;
  /** The project directory (default: the nearest config's project above the working directory, else the git repository's root, else the working directory). */
  root?: string;
  /** The home directory (default: `HOME`, else `USERPROFILE`). */
  home?: string;
  /** The tool's instructions. Without them, `follow` takes the tool's block out of every harness. */
  instructions?: string | null;
  /** A text to keep as the project's own, beside the tool's block. */
  keep?: string | null;
  /** "installed" (default) keeps the tool's block where it was first written. "last" puts it after the block of every other tool that doesn't also ask to come last. */
  blockOrder?: "installed" | "last";
}

/** What {@link follow} returns. */
export interface Outcome {
  /** A report to print unchanged, which starts with `error: ` for a refusal. */
  report: string;
  /** The command's exit code: 0 when done, 1 when a block edited by hand was left as found, and 2 for a refusal. */
  exit: number;
}

/** The options of {@link uninstall}. */
export interface UninstallOptions extends Options {
  /** Also remove parts edited by hand. */
  force?: boolean;
}

/** One part of a harness's integration, with its name, its state, and its path. */
export interface PartResult {
  /** The part's name, such as "instructions", "skills", "hooks", or "mcp". */
  part: string;
  /** The part's state. "edited" means changed by hand. "shared" means that the harness loads another harness's copy of the part, or the item's source where it is. */
  state: "skipped" | "shared" | "absent" | "current" | "stale" | "edited";
  /** What `install` or `uninstall` did to the part. Left out when the call left the part as found, and in every result of `status`. */
  action?: "created" | "rewrote" | "updated" | "removed" | "kept";
  /** The file or folder, relative to the root. */
  path: string;
  /** For a "shared" part, the harness that writes it. For a part that `uninstall` "kept", the harnesses that still read it. */
  by?: string;
}

/** The result of {@link install}, {@link uninstall}, and {@link status}, as `agent-harness-adapter install --json`, `uninstall --json`, and `status --json` print it. */
export interface Result {
  scope: Scope;
  root: string;
  harnesses: {
    harness: string;
    parts: PartResult[];
    unsupported: string[];
    notes: string[];
    /** The companion files that an install would still create, such as Claude Code's `CLAUDE.md` that imports `AGENTS.md`. The harnesses are in sync only when no harness has any. */
    pending?: string[];
  }[];
  warnings: string[];
}

/** A hook event. */
export type Event =
  | "session-start"
  | "session-end"
  | "prompt-submit"
  | "pre-tool"
  | "post-tool"
  | "stop"
  | "pre-compact"
  | "subagent-start"
  | "subagent-stop";

/** The hook contract's input: Claude Code's hook input, in every harness. */
export interface HookInput {
  /** Claude Code's event name, such as "PreToolUse". */
  hook_event_name:
    | "SessionStart"
    | "SessionEnd"
    | "UserPromptSubmit"
    | "PreToolUse"
    | "PostToolUse"
    | "Stop"
    | "PreCompact"
    | "SubagentStart"
    | "SubagentStop";
  /** The harness that ran the hook, such as "codex". */
  harness: string;
  session_id?: string;
  transcript_path?: string;
  cwd?: string;
  /** At `prompt-submit`, the user's prompt. */
  prompt?: string;
  /** The tool's name in Claude Code, such as "Bash". */
  tool_name?: string;
  /** The tool's input as Claude Code gives it: `command` for Bash, `file_path` for a file tool. */
  tool_input?: Record<string, unknown>;
  /** What the tool call does. */
  tool_kind?: "shell" | "read" | "write" | "mcp" | "other";
  /** At `post-tool`, the tool's output. */
  tool_response?: unknown;
  /** At `session-start`, what started the session, such as "startup". */
  source?: string;
  /**
   * At `stop` and `subagent-stop`, whether the agent, or the sub-agent, is
   * already continuing because a stop hook asked it to.
   */
  stop_hook_active?: boolean;
  last_assistant_message?: string;
  /** At `subagent-start` and `subagent-stop`, the sub-agent's id. */
  agent_id?: string;
  /** At `subagent-start` and `subagent-stop`, the sub-agent's type, such as "Explore". */
  agent_type?: string;
  [key: string]: unknown;
}

/** The hook contract's answer: Claude Code's answer JSON. */
export interface Answer {
  /**
   * "block" blocks a prompt or a tool call, or, at `stop` and `subagent-stop`,
   * keeps the agent, or the sub-agent, going.
   */
  decision?: "block";
  reason?: string;
  hookSpecificOutput?: {
    hookEventName?: string;
    permissionDecision?: "allow" | "deny" | "ask";
    permissionDecisionReason?: string;
    additionalContext?: string;
    [key: string]: unknown;
  };
  [key: string]: unknown;
}

/**
 * A manifest file's path, a manifest object (the paths of its text files and
 * sources are relative to the working directory), or `null` for the config,
 * `.agents/agent-harness-adapter.toml` or `.agents/agent-harness-adapter.json`,
 * found as the command finds it.
 */
export type Manifest = string | Record<string, unknown> | null;

/** Install the manifest's integration into `harnesses` (ids, or "all"). */
export function install(manifest: Manifest, harnesses: string[], options?: InstallOptions): Result;
/**
 * Take the manifest's integration back out of `harnesses` (ids, or "all" for
 * the installed ones). A part edited by hand stays unless `force` is `true`.
 * A part read by another installed harness stays.
 */
export function uninstall(
  manifest: Manifest,
  harnesses: string[],
  options?: UninstallOptions,
): Result;
/** The state of each part, for `harnesses` or the installed ones. The call writes nothing. */
export function status(manifest: Manifest, harnesses?: string[], options?: Options): Result;
/** Each file of a part edited by hand, for `harnesses` or the installed ones. The call writes nothing. */
export function edits(manifest: Manifest, harnesses?: string[], options?: Options): Edit[];
/**
 * Write `text` as the project's own: plain text right after the tool's block,
 * one time in each file of an installed harness's instructions. When no file
 * contains the block, write the text in `AGENTS.md` at project scope, and throw
 * at any other scope. A file that already has the text there isn't written.
 */
export function keepInstructions(manifest: Manifest, text: string, options?: Options): Kept;
/**
 * Hand over the tool's instructions, and the library installs, updates, or
 * takes out the tool's block in every harness used by the project. The
 * library chooses every harness and file. The function never throws for a
 * refusal.
 */
export function follow(tool: string, options?: FollowOptions | null): Outcome;
/**
 * The hook contract's input (Claude Code's) for the text `harness` sent at
 * `event`. A `text` that doesn't parse gives an input with only
 * `hook_event_name` and `harness`.
 */
export function parseHook(
  harness: string,
  event: Event | (string & Record<never, never>),
  text: string,
): HookInput;
/** What a hook command writes for `answer` (Claude Code's answer JSON), in `harness`'s form. */
export function answerHook(
  harness: string,
  event: Event | (string & Record<never, never>),
  answer: Answer,
): { stdout: string; stderr: string | null; exit: number };
/**
 * Be a hook command: read the harness's input on stdin, call `decide` with
 * Claude Code's input, write its answer (`null` allows) in the harness's form,
 * and resolve to the exit code.
 */
export function runHook(
  harness: string,
  event: Event | (string & Record<never, never>),
  decide: (input: HookInput) => Answer | null | Promise<Answer | null>,
): Promise<number>;
/** The JSON Schema of a published format. */
export function schema(
  contract: "manifest" | "hooks" | "hook-input" | "hook-answer" | "result",
): object;
/** This package's version. */
export const version: string;
/** The manifest `version` this package reads. */
export const MANIFEST_VERSION: number;
