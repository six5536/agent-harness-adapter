// region: hook
// `mytool hook <harness> <event>`: `runHook` translates the input of the
// harness that ran the hook into Claude Code's input for the callback, and
// translates the callback's answer, in Claude Code's form, back into that
// harness's form.
import aha from "@six5536/agent-harness-adapter-node";

const [harness, event] = process.argv.slice(2);
const code = await aha.runHook(harness, event, (hook) =>
  String(hook.tool_input?.command ?? "").includes("rm -rf")
    ? { decision: "block", reason: "mytool: no rm -rf here" }
    : null,
);
process.exit(code);
// endregion: hook
