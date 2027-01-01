// Written by __TOOL_COMMENT__ harness install (agent-harness-adapter). Do not edit: install again instead.
// Runs the tool's hook commands on the events of OpenCode 2. A command reads the
// event as JSON from stdin, and writes its answer as JSON to stdout
// ({"answer": "allow" | "deny" | "continue" | "context", "reason"?, "text"?}).
// When a command fails, times out, or answers something else, the plugin treats
// the answer as "allow".
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import type { Plugin } from "@opencode/plugin";

type Answer = { answer?: string; reason?: string; text?: string };
type Spec = { event: string; command: string; timeout?: number };

const TOOL: string = __TOOL__;
const HOOKS: Spec[] = __HOOKS__;
/** The time in milliseconds after which the plugin stops a session-start or prompt hook that has no timeout, because the session's later prompts wait for the hook. */
const PROMPT_TIMEOUT = 60_000;

/** Returns the time in milliseconds after which the plugin stops the hook, or undefined when the hook can run for any time. */
function timeoutOf(spec: Spec): number | undefined {
	const ofPrompt = spec.event === "session-start" || spec.event === "prompt-submit";
	return spec.timeout || (ofPrompt ? PROMPT_TIMEOUT : undefined);
}

function run(spec: Spec, payload: Record<string, unknown>, folders: Folders): Promise<Answer> {
	return new Promise((resolve) => {
		let out = "";
		let settled = false;
		const finish = (answer: Answer) => {
			if (!settled) {
				settled = true;
				resolve(answer);
			}
		};
		const child = spawn(spec.command, { shell: true, cwd: folders.cwd, stdio: ["pipe", "pipe", "ignore"] });
		child.on("error", () => finish({}));
		// Without a free file descriptor, Node.js gives the child no streams.
		if (!child.stdout || !child.stdin) return;
		const timeout = timeoutOf(spec);
		const timer = timeout
			? setTimeout(() => {
					child.kill();
					finish({});
				}, timeout)
			: undefined;
		child.stdout.setEncoding("utf8");
		child.stdout.on("data", (chunk) => {
			out += String(chunk);
		});
		child.on("close", (code) => {
			if (timer) clearTimeout(timer);
			if (code !== 0) return finish({});
			try {
				const parsed: unknown = JSON.parse(out);
				finish(typeof parsed === "object" && parsed !== null ? (parsed as Answer) : {});
			} catch {
				finish({});
			}
		});
		child.stdin.on("error", () => {});
		child.stdin.end(JSON.stringify({ ...payload, ...folders }));
	});
}

/** The folders sent by the plugin to its hooks. */
type Folders = {
	/** The session's folder, in which the hooks run. */
	cwd: string;
	/** The folder of the project in which this file is installed, or undefined when it isn't installed in a project. */
	root?: string;
};

/** Returns `folder` and each folder above it, the nearest first. */
function upwards(folder: string): string[] {
	const folders = [folder];
	for (let parent = dirname(folder); parent !== folders.at(-1); parent = dirname(parent)) folders.push(parent);
	return folders;
}

/** Returns `path` without links, or undefined when it doesn't exist. */
function resolved(path: string): string | undefined {
	try {
		return realpathSync.native(path);
	} catch {
		return undefined;
	}
}

/** Finds the folders for a session in `cwd`. The root is the nearest folder, from `cwd` upwards and then the home directory, in which this file is installed, also through a link. OpenCode also loads the plugins of the projects that contain the session's project, so each plugin sends the folder of its own project to its hooks. */
function foldersOf(cwd: string): Folders {
	const own = resolved(fileURLToPath(import.meta.url));
	const isRoot = (folder: string): boolean =>
		own !== undefined && resolved(join(folder, ".opencode", "plugins", `${TOOL}.ts`)) === own;
	return { cwd, root: [...upwards(cwd), homedir()].find(isRoot) };
}

/** A plugin that OpenCode has loaded for the sessions in one folder. */
type Loaded = {
	tool: string;
	hooks: Spec[];
	folders: Folders;
	/** The folder of the plugin's project, without links. */
	root?: string;
	/** The folder in the sessions' git worktree with the same relative path as `root` has in the main checkout, or undefined unless the sessions are in a linked worktree and `root` is in the main checkout. */
	counterpart?: string;
};

/** Describes this plugin for the sessions at `location`. */
function describe(location: { directory: string; project: { directory: string; canonical: string } }): Loaded {
	const folders = foldersOf(location.directory);
	const root = folders.root && resolved(folders.root);
	const checkout = root && upwards(root).find((folder) => existsSync(join(folder, ".git")));
	const session = resolved(location.project.directory);
	const ofMain = checkout !== session && checkout === resolved(location.project.canonical);
	const counterpart = root && checkout && session && ofMain ? join(session, relative(checkout, root)) : undefined;
	return { tool: TOOL, hooks: HOOKS, folders, root, counterpart };
}

/** Returns the plugin's hooks for `event`. In a session in a git worktree, OpenCode can load the tool's plugins of both the worktree and the main checkout around it. Both would run the worktree's hooks, so the main checkout's plugin leaves out each command run by its counterpart in the worktree. A plugin elsewhere in the worktree doesn't count, because it runs the hooks of its own project only. A counterpart that stops the command earlier doesn't count either, because a slow hook might then end before it blocks a tool call. */
function hooksOf(event: string, self: Loaded): Spec[] {
	const others = [...shared.plugins].filter(
		(p) =>
			self.counterpart !== undefined &&
			p.root === self.counterpart &&
			p.tool === self.tool &&
			p.folders.cwd === self.folders.cwd,
	);
	const covers = (other: Spec, own: Spec) =>
		other.event === own.event &&
		other.command === own.command &&
		(timeoutOf(other) ?? Infinity) >= (timeoutOf(own) ?? Infinity);
	return self.hooks.filter((own) => own.event === event && !others.some((p) => p.hooks.some((other) => covers(other, own))));
}

/** Runs the hooks of `event`, and returns the first answer of `kind`. */
async function first(event: string, kind: string, payload: Record<string, unknown>, self: Loaded): Promise<Answer | undefined> {
	let found: Answer | undefined;
	for (const spec of hooksOf(event, self)) {
		const answer = await run(spec, { event, ...payload }, self.folders).catch((): Answer => ({}));
		if (!found && answer.answer === kind) found = answer;
	}
	return found;
}

/** What the plugin records about a session. */
type Session = {
	/** Whether the session is a sub-agent's, or undefined until OpenCode answers. */
	child?: boolean;
	/** Whether the plugin has started the session-start hooks. */
	started: boolean;
	/** Settles when the hooks of the last prompt end. */
	last: Promise<void>;
};

/** What the plugins of all tools record together about a session. */
type State = {
	/** How many times a prompt arrived at a plugin. */
	arrived: number;
	/** For how many of these arrivals the hooks haven't ended. */
	running: number;
	/** Whether a stop hook of any tool continued the session at the last stop, and no prompt has arrived since. */
	continuing: boolean;
};

/** The state shared by the plugins of all tools, because OpenCode runs their hooks for an event one after another. */
type Shared = {
	/** For the event object of each prompt, the text as the user wrote it, because each plugin adds its context to the prompt. */
	texts: WeakMap<object, string>;
	/** For the event object of each stop, a copy of the session's state from when the stop began. */
	stops: WeakMap<object, State>;
	/** The state of each session. */
	states: Map<string, State>;
	/** The loaded plugins, among which each plugin looks for its counterpart. */
	plugins: Set<Loaded>;
};
const SHARED = Symbol.for("agent-harness-adapter.opencode");
const shared = ((globalThis as unknown as Record<symbol, Shared | undefined>)[SHARED] ??= {
	texts: new WeakMap(),
	stops: new WeakMap(),
	states: new Map(),
	plugins: new Set(),
});

function stateOf(sessionID: string): State {
	let state = shared.states.get(sessionID);
	if (!state) {
		state = { arrived: 0, running: 0, continuing: false };
		shared.states.set(sessionID, state);
	}
	return state;
}

/** The content that OpenCode gives the model for a tool's result. When the result has no content, this is its output, and for an empty text, it is nothing. */
function contentOf<T>(content: string | readonly T[] | undefined, output: unknown): (T | { type: "text"; text: string })[] {
	if (typeof content !== "string" && content && content.length > 0) return [...content];
	const text = typeof content === "string" ? content : typeof output === "string" ? output : JSON.stringify(output);
	return text ? [{ type: "text", text }] : [];
}

export default {
	// OpenCode runs only one of the plugins with the same id, and a tool can have
	// a plugin in the project, in a folder above the project, and in the user's
	// folder, so the id depends on the file's path.
	id: `agent-harness-adapter.${TOOL}.${createHash("sha256").update(fileURLToPath(import.meta.url)).digest("hex").slice(0, 16)}`,
	setup: async (ctx) => {
		type SessionID = Parameters<typeof ctx.session.get>[0]["sessionID"];
		const self = describe(ctx.location);
		const loaded = Date.now();
		const sessions = new Map<string, Session>();

		const session = (id: string): Session => {
			let s = sessions.get(id);
			if (!s) {
				s = { started: false, last: Promise.resolve() };
				sessions.set(id, s);
			}
			return s;
		};

		// Asks OpenCode for the session, and records whether it is a sub-agent's.
		// Returns undefined when OpenCode doesn't answer.
		const ask = async (sessionID: SessionID) => {
			try {
				const info = await ctx.session.get({ sessionID });
				session(sessionID).child = Boolean(info.parentID);
				return info;
			} catch {
				return undefined;
			}
		};

		// Whether the session is a sub-agent's. In such a session, the plugin runs
		// the hooks of the tools and the compactions, but no session-start, prompt,
		// or stop hooks. When OpenCode doesn't answer, the plugin treats the
		// session as a main one, for this event only.
		const isChild = async (sessionID: SessionID): Promise<boolean> => {
			const s = session(sessionID);
			if (s.child === undefined) await ask(sessionID);
			return s.child ?? false;
		};

		// Returns how the session started, as Claude Code's `source`. A session,
		// including a fork, is resumed if it is older than the plugin and has
		// completed an execution. In a younger session, a completed execution
		// doesn't count, because an input before the first prompt, such as a skill,
		// can have started it, and OpenCode calls no prompt hook for such an input.
		// The function returns undefined when OpenCode doesn't answer.
		const sourceOf = (info: Awaited<ReturnType<typeof ask>>): string | undefined => {
			if (!info) return undefined;
			if (info.time.idle !== undefined && info.time.created < loaded) return "resume";
			return info.fork ? "fork" : "startup";
		};

		// The session starts with its first prompt. Each prompt of a session waits
		// for the one before it, so that the prompts keep their order.
		await ctx.session.hook("prompt", async (event) => {
			const id = event.sessionID;
			const prompt = shared.texts.get(event) ?? event.prompt.text;
			shared.texts.set(event, prompt);
			const s = session(id);
			const state = stateOf(id);
			state.arrived++;
			state.running++;
			state.continuing = false;
			const hooks = async () => {
				const texts: string[] = [];
				if (s.started) {
					if (await isChild(id)) return;
				} else {
					// Unless the session is a sub-agent's, the plugin asks OpenCode even if
					// it already asked at an earlier event, because the session can have
					// completed an execution after that event.
					const info = s.child ? undefined : await ask(id);
					if (s.child) return;
					s.started = true;
					const a = await first("session-start", "context", { session_id: id, source: sourceOf(info) }, self);
					if (a?.text) texts.push(a.text);
				}
				const a = await first("prompt-submit", "context", { session_id: id, prompt }, self);
				if (a?.text) texts.push(a.text);
				if (texts.length > 0) event.prompt.text = [event.prompt.text, ...texts].join("\n\n");
			};
			s.last = s.last
				.then(hooks)
				.catch(() => {})
				.finally(() => {
					state.running--;
				});
			await s.last;
		});

		// The plugin throws an error to OpenCode only for a deny. The error stops
		// the call, and the model sees its message.
		await ctx.tool.hook("execute.before", async (event) => {
			const a = await first(
				"pre-tool",
				"deny",
				{ session_id: event.sessionID, tool_name: event.tool, tool_input: event.input },
				self,
			);
			if (a) throw new Error(a.reason ?? `${TOOL} denied this tool call`);
		});

		await ctx.tool.hook("execute.after", async (event) => {
			if (event.status !== "completed") return;
			try {
				const content = contentOf(event.result.content, event.result.output);
				const a = await first(
					"post-tool",
					"context",
					{
						session_id: event.sessionID,
						tool_name: event.tool,
						tool_input: event.input,
						tool_output: content.flatMap((c) => (c.type === "text" ? [c.text] : [])).join("\n"),
					},
					self,
				);
				if (a?.text) event.result = { ...event.result, content: [...content, { type: "text", text: a.text }] };
			} catch {
				// The result stays as it is.
			}
		});

		await ctx.session.hook("compaction", async (event) => {
			await first("pre-compact", "", { session_id: event.sessionID }, self);
		});

		// OpenCode calls this hook when the session is about to become idle. An
		// input added in the hook continues the same run, and no prompt hook runs
		// for it. The hook is experimental, so a version of OpenCode might not have
		// it. The plugin's other hooks still run in such a version.
		try {
			await ctx.session.hook("experimental.idle", async (event) => {
				const id = event.sessionID;
				const state = stateOf(id);
				let stop = shared.stops.get(event);
				if (!stop) {
					stop = { ...state };
					shared.stops.set(event, stop);
					state.continuing = false;
				}
				if (await isChild(id)) return;
				const a = await first("stop", "continue", { session_id: id, continuing: stop.continuing }, self);
				// The answer is outdated if the hooks of a prompt still ran when the
				// stop began, or if a prompt has arrived since then, because the
				// answer is about the work before that prompt.
				if (!a || stop.running > 0 || state.arrived !== stop.arrived) return;
				try {
					// The input doesn't wake the session, so an interrupted session
					// stays stopped.
					await ctx.session.synthetic({ sessionID: id, text: a.reason ?? "", resume: false });
					if (state.arrived === stop.arrived) state.continuing = true;
				} catch {
					// The session becomes idle, unless another tool's plugin continues
					// it.
				}
			});
		} catch {
			// This version of OpenCode doesn't have the hook, so the tool's stop
			// hooks don't run.
		}

		// The plugin records itself last, so that a plugin whose `setup` fails
		// doesn't count as loaded. OpenCode calls the returned function when it
		// unloads the plugin.
		shared.plugins.add(self);
		return () => void shared.plugins.delete(self);
	},
} satisfies Plugin.Plugin;
