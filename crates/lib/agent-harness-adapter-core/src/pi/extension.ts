// Written by __TOOL_COMMENT__ harness install (agent-harness-adapter). Do not edit: install again instead.
// Runs the tool's hook commands on the events of Pi. A command reads the event
// as JSON from stdin, and writes its answer as JSON to stdout
// ({"answer": "allow" | "deny" | "continue" | "context", "reason"?, "text"?}).
// When a command fails, times out, or answers something else, the extension
// treats the answer as "allow".
import { spawn } from "node:child_process";
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";

type Answer = { answer?: string; reason?: string; text?: string };
type Spec = { event: string; command: string; timeout?: number };

const TOOL: string = __TOOL__;
const HOOKS: Spec[] = __HOOKS__;

function run(spec: Spec, payload: Record<string, unknown>, cwd: string): Promise<Answer> {
	return new Promise((resolve) => {
		let out = "";
		let settled = false;
		const finish = (answer: Answer) => {
			if (!settled) {
				settled = true;
				resolve(answer);
			}
		};
		const child = spawn(spec.command, { shell: true, cwd, stdio: ["pipe", "pipe", "ignore"] });
		child.on("error", () => finish({}));
		// Without a free file descriptor, Node.js gives the child no streams.
		if (!child.stdout || !child.stdin) return;
		const timer = spec.timeout
			? setTimeout(() => {
					child.kill();
					finish({});
				}, spec.timeout)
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
		child.stdin.end(JSON.stringify({ ...payload, cwd }));
	});
}

/** Runs every hook of `event`, and returns the first answer of `kind`. */
async function first(event: string, kind: string, payload: Record<string, unknown>, ctx: ExtensionContext): Promise<Answer | undefined> {
	let found: Answer | undefined;
	const session = { session_id: ctx.sessionManager.getSessionId(), transcript_path: ctx.sessionManager.getSessionFile() };
	for (const spec of HOOKS.filter((h) => h.event === event)) {
		const answer = await run(spec, { event, ...session, ...payload }, ctx.cwd);
		if (!found && answer.answer === kind) found = answer;
	}
	return found;
}

/** Translates `reason`, Pi's reason for a session start, into Claude Code's `source`. Returns undefined for a start that Claude Code doesn't have, such as a reload, or when Pi doesn't answer. */
function sourceOf(reason: string, ctx: ExtensionContext): string | undefined {
	switch (reason) {
		case "startup":
			// Pi also gives this reason when it opens an earlier session, as with
			// `pi --continue`.
			try {
				return ctx.sessionManager.getEntries().some((e) => e.type === "message") ? "resume" : "startup";
			} catch {
				return undefined;
			}
		case "new":
			return "clear";
		case "resume":
		case "fork":
			return reason;
		default:
			return undefined;
	}
}

export default function (pi: ExtensionAPI) {
	// Whether a stop hook continued the session at the last stop. The extension
	// sends the value as `continuing` to the next stop's hooks, and a new prompt
	// resets it to false.
	let continued = false;
	// The context of the session-start hooks. The extension keeps it until the
	// next prompt, because Pi accepts no context from a handler of
	// `session_start`.
	let pending: string[] = [];

	pi.on("session_start", async (event, ctx) => {
		const a = await first("session-start", "context", { source: sourceOf(event.reason, ctx) }, ctx);
		if (a?.text) pending.push(a.text);
	});

	pi.on("session_shutdown", async (event, ctx) => {
		await first("session-end", "", { reason: event.reason }, ctx);
	});

	pi.on("before_agent_start", async (event, ctx) => {
		continued = false;
		const a = await first("prompt-submit", "context", { prompt: event.prompt }, ctx);
		const texts = [...pending, ...(a?.text ? [a.text] : [])];
		pending = [];
		if (texts.length > 0) {
			return { message: { customType: TOOL, content: texts.join("\n\n"), display: false } };
		}
	});

	pi.on("tool_call", async (event, ctx) => {
		const a = await first("pre-tool", "deny", { tool_name: event.toolName, tool_input: event.input }, ctx);
		if (a) return { block: true, reason: a.reason ?? `${TOOL} denied this tool call` };
	});

	pi.on("tool_result", async (event, ctx) => {
		const a = await first(
			"post-tool",
			"context",
			{ tool_name: event.toolName, tool_input: event.input, tool_output: event.content },
			ctx,
		);
		if (a?.text) return { content: [...event.content, { type: "text" as const, text: a.text }] };
	});

	pi.on("session_before_compact", async (event, ctx) => {
		await first("pre-compact", "", { reason: event.reason }, ctx);
	});

	// The extension treats every settle as a stop. It ignores
	// `event.context.canContinue`, which is false whenever the model's answer is
	// the last entry, and becomes true only after Pi adds the entry below.
	pi.on("agent_before_settle", async (_event, ctx) => {
		const a = await first("stop", "continue", { continuing: continued }, ctx);
		continued = a !== undefined;
		if (a) {
			return {
				continue: true,
				entries: [{ type: "custom_message" as const, customType: TOOL, content: a.reason ?? "", display: true }],
			};
		}
	});
}
