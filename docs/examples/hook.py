# region: hook
# `mytool hook <harness> <event>`: `run_hook` translates the input of the
# harness that ran the hook into Claude Code's input for `decide`, and
# translates the answer of `decide`, in Claude Code's form, back into that
# harness's form.
import sys

import agent_harness_adapter as aha


def decide(hook):
    if "rm -rf" in str((hook.get("tool_input") or {}).get("command", "")):
        return {"decision": "block", "reason": "mytool: no rm -rf here"}
    return None  # allow


sys.exit(aha.run_hook(sys.argv[1], sys.argv[2], decide))
# endregion: hook
