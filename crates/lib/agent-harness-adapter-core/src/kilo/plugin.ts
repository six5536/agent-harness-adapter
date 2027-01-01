// Written by __TOOL_COMMENT__ harness install (agent-harness-adapter). Do not edit: install again instead.
// Runs the tool's hook commands on the events of Kilo Code. A command reads the
// event as JSON from stdin, and writes its answer as JSON to stdout
// ({"answer": "allow" | "deny" | "continue" | "context", "reason"?, "text"?}).
// When a command fails, times out, or answers something else, the plugin treats
// the answer as "allow".
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { realpathSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { Plugin } from "@kilocode/plugin";

type Answer = { answer?: string; reason?: string; text?: string };
type Spec = { event: string; command: string; timeout?: number };

const TOOL: string = __TOOL__;
const HOOKS: Spec[] = __HOOKS__;
/** The time in milliseconds after which the plugin stops a session-start or prompt hook that has no timeout or a timeout of 0, because the plugins of all tools drop the answers of the stop hooks while such a hook runs. */
const PROMPT_TIMEOUT = 60_000;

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
		const ofPrompt = spec.event === "session-start" || spec.event === "prompt-submit";
		const timeout = spec.timeout || (ofPrompt ? PROMPT_TIMEOUT : undefined);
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

/** Finds the folders for a session in `cwd`. The root is the nearest folder, from `cwd` upwards and then the home directory, in which this file is installed, also through a link. Kilo Code also loads the plugins of the projects that contain the session's project, so each plugin sends the folder of its own project to its hooks. */
function foldersOf(cwd: string): Folders {
	const isRoot = (folder: string): boolean => {
		try {
			const installed = join(folder, ".kilo", "plugins", `${TOOL}.ts`);
			return realpathSync.native(installed) === realpathSync.native(fileURLToPath(import.meta.url));
		} catch {
			return false;
		}
	};
	const candidates = [cwd];
	for (let parent = dirname(cwd); parent !== candidates.at(-1); parent = dirname(parent)) candidates.push(parent);
	return { cwd, root: [...candidates, homedir()].find(isRoot) };
}

/** Runs every hook of `event`, and returns the first answer of `kind`. */
async function first(event: string, kind: string, payload: Record<string, unknown>, folders: Folders): Promise<Answer | undefined> {
	let found: Answer | undefined;
	for (const spec of HOOKS.filter((h) => h.event === event)) {
		const answer = await run(spec, { event, ...payload }, folders);
		if (!found && answer.answer === kind) found = answer;
	}
	return found;
}

/** What the plugins of all tools record together about a session. */
type State = {
	/** How many times a prompt of the user arrived at a plugin. */
	arrived: number;
	/** For how many of these arrivals the hooks haven't ended. */
	running: number;
	/** Whether a message sent by a plugin has continued the session since the last stop, and no prompt of the user has arrived since. */
	continuing: boolean;
	/** The messages sent by the plugins that haven't arrived. */
	sent: Set<{ text: string }>;
};

/** The state shared by the plugins of all tools, because each plugin gets every message and every stop. */
type Shared = {
	/** For the output object of each message, whether a plugin sent the message. */
	own: WeakMap<object, boolean>;
	/** For the properties of each stop's event, a copy of the session's state from when the stop began. Kilo Code gives every plugin a new event object with the same properties. */
	stops: WeakMap<object, State>;
	/** The state of each session. */
	states: Map<string, State>;
};
const SHARED = Symbol.for("agent-harness-adapter.kilo");
const shared = ((globalThis as unknown as Record<symbol, Shared | undefined>)[SHARED] ??= {
	own: new WeakMap(),
	stops: new WeakMap(),
	states: new Map(),
});

function stateOf(sessionID: string): State {
	let state = shared.states.get(sessionID);
	if (!state) {
		state = { arrived: 0, running: 0, continuing: false, sent: new Set() };
		shared.states.set(sessionID, state);
	}
	return state;
}

/** Whether a plugin sent the message with the output object `output` and the text `text`. The first plugin that gets the message decides this for all plugins, and records that the message has arrived. */
function isOwn(state: State, output: object, text: string): boolean {
	let own = shared.own.get(output);
	if (own === undefined) {
		const message = [...state.sent].find((m) => m.text === text);
		own = message !== undefined;
		shared.own.set(output, own);
		state.continuing = own;
		// When a prompt of the user arrives, the plugins forget their messages that
		// haven't arrived, because such a message might never arrive.
		if (message) state.sent.delete(message);
		else state.sent.clear();
	}
	return own;
}

let lastTime = 0;
let counter = 0;

/** Returns a part's id in the form used by Kilo Code: "prt_", the time, and random characters. The time makes the part sort after the message's own parts. */
function partId(): string {
	const now = Date.now();
	counter = now === lastTime ? counter + 1 : 0;
	lastTime = now;
	const time = (BigInt(now) * 4096n + BigInt(counter)).toString(16).padStart(12, "0").slice(-12);
	const chars = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
	return `prt_${time}${[...randomBytes(14)].map((b) => chars[b % 62]).join("")}`;
}

export default (async ({ client, directory }) => {
	const folders = foldersOf(directory);
	// The sessions of the sub-agents started by the task tool. In such a session,
	// the plugin runs the hooks of the tools and the compactions, but no
	// session-start, prompt, or stop hooks.
	const children = new Set<string>();
	// The creation time of each main session created while the plugin runs.
	const created = new Map<string, number>();
	// The sessions whose session-start hooks the plugin has started.
	const started = new Set<string>();
	// The sessions with an unfinished stop, each with an object that identifies
	// the stop. A stop is unfinished while the stop hooks run, and, if a hook
	// continues the session, until the session's next message arrives. Kilo Code
	// can report one stop as idle more than once, and the plugin runs the stop
	// hooks only once for it.
	const pending = new Map<string, object>();
	// The agent and the model of each session's last message. The plugin sends the
	// continuation with the same agent and model.
	const last = new Map<string, { agent?: string; model?: { providerID: string; modelID: string } }>();

	// Returns how the session started, as Claude Code's `source`. The session is
	// resumed if it has a message earlier than `messageID`, the message that
	// arrives. In a session created while the plugin runs, only a message older
	// than the session counts, because a fork copied it from another session. A
	// younger message comes from an input for which Kilo Code calls no hook, such
	// as a shell command. The function returns undefined when the request fails, or
	// when Kilo Code answers with `error` instead of `data`.
	const sourceOf = async (id: string, messageID: string): Promise<string | undefined> => {
		try {
			const since = created.get(id);
			// In a session older than the plugin, any message other than `messageID`
			// is an earlier one, so the last two messages are enough to find one.
			const query = since === undefined ? { limit: 2 } : {};
			const { data } = await client.session.messages({ path: { id }, query });
			const earlier = data?.some(({ info }) => info.id !== messageID && (since === undefined || info.time.created < since));
			return data && (earlier ? "resume" : "startup");
		} catch {
			return undefined;
		}
	};

	return {
		event: async ({ event }) => {
			if (event.type === "session.created") {
				const { id, parentID, time } = event.properties.info;
				if (parentID) children.add(id);
				else created.set(id, time.created);
			}
			if (event.type !== "session.idle") return;
			const id = event.properties.sessionID;
			if (children.has(id) || pending.has(id)) return;
			const unfinished = {};
			pending.set(id, unfinished);
			// A message can arrive while the stop hooks run, and a second stop can
			// follow it, so `finish` ends this stop only, not the second one.
			const finish = () => {
				if (pending.get(id) === unfinished) pending.delete(id);
			};
			const state = stateOf(id);
			let stop = shared.stops.get(event.properties);
			if (!stop) {
				stop = { ...state };
				shared.stops.set(event.properties, stop);
				state.continuing = false;
			}
			const a = await first("stop", "continue", { session_id: id, continuing: stop.continuing }, folders);
			// The answer is outdated if the hooks of a prompt still ran when the stop
			// began, or if a prompt has arrived since then, because the answer is
			// about the work before that prompt.
			if (!a || stop.running > 0 || state.arrived !== stop.arrived) return finish();
			// The plugin records the message before it sends it, because the message
			// can arrive before the client returns.
			const message = { text: a.reason ?? "" };
			state.sent.add(message);
			let sent = false;
			try {
				const { error } = await client.session.promptAsync({
					path: { id },
					body: { ...last.get(id), parts: [{ type: "text", text: message.text }] },
				});
				sent = !error;
			} catch {
				// The client returns the errors of the server, but throws an error when
				// it can't reach the server.
			}
			if (!sent) {
				state.sent.delete(message);
				finish();
			}
		},

		// The plugin runs the session-start hooks at the session's first prompt,
		// because it adds their context to that prompt.
		"chat.message": async (input, output) => {
			const id = input.sessionID;
			if (children.has(id)) return;
			last.set(id, { agent: input.agent, model: input.model });
			const prompt = output.parts
				.flatMap((p) => (p.type === "text" && !p.synthetic ? [p.text] : []))
				.join("\n");
			pending.delete(id);
			const state = stateOf(id);
			if (isOwn(state, output, prompt)) return;
			const texts: string[] = [];
			state.arrived++;
			state.running++;
			try {
				if (!started.has(id)) {
					started.add(id);
					const source = await sourceOf(id, output.message.id);
					const s = await first("session-start", "context", { session_id: id, source }, folders);
					if (s?.text) texts.push(s.text);
				}
				const a = await first("prompt-submit", "context", { session_id: id, prompt }, folders);
				if (a?.text) texts.push(a.text);
			} finally {
				state.running--;
			}
			if (texts.length > 0) {
				output.parts.push({
					id: partId(),
					sessionID: id,
					messageID: output.message.id,
					type: "text",
					text: texts.join("\n\n"),
					synthetic: true,
				});
			}
		},

		"tool.execute.before": async (input, output) => {
			const a = await first(
				"pre-tool",
				"deny",
				{ session_id: input.sessionID, tool_name: input.tool, tool_input: output.args },
				folders,
			);
			if (a) throw new Error(a.reason ?? `${TOOL} denied this tool call`);
		},

		"tool.execute.after": async (input, output) => {
			const a = await first(
				"post-tool",
				"context",
				{ session_id: input.sessionID, tool_name: input.tool, tool_input: input.args, tool_output: output.output },
				folders,
			);
			if (a?.text) output.output = `${output.output}\n\n${a.text}`;
		},

		"experimental.session.compacting": async (input) => {
			await first("pre-compact", "", { session_id: input.sessionID }, folders);
		},
	};
}) satisfies Plugin;
