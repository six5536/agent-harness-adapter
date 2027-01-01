"""mytool: an example tool in Python, which `agent-harness-adapter` installs into harnesses.

`python3 mytool.py hook` is a hook that follows the hook contract, Claude Code's
hook protocol. It reads Claude Code's hook input on standard input, and answers
in the form read by Claude Code. To block a tool call, it exits with code 2
and writes the reason to standard error. At session start, its plain standard
output becomes context for the agent. `agent-harness-adapter hook` translates
the input and the answer for the harness that runs the hook.

`python3 mytool.py check <command>` prints `refused` or `allowed` for the command.
"""

import json
import sys

REFUSED = ("rm -rf /", "git push --force")


def hook(event):
    """Answer one hook input, as a tuple (exit code, standard output, standard error)."""
    name = event.get("hook_event_name")
    if name == "SessionStart":
        return 0, "mytool is watching shell commands.", ""
    if name == "PreToolUse" and event.get("tool_name") == "Bash":
        command = (event.get("tool_input") or {}).get("command", "")
        for refused in REFUSED:
            if refused in command:
                return 2, "", f"mytool refuses `{refused}`"
    return 0, "", ""


def main():
    if sys.argv[1:] == ["hook"]:
        # A hook reads and writes UTF-8, but on Windows, Python can open these
        # streams in a code page.
        for stream in (sys.stdin, sys.stdout, sys.stderr):
            stream.reconfigure(encoding="utf-8")
        code, out, err = hook(json.load(sys.stdin))
        print(out, end="")
        print(err, end="", file=sys.stderr)
        sys.exit(code)
    elif sys.argv[1:2] == ["check"]:
        refused = [r for r in REFUSED if r in " ".join(sys.argv[2:])]
        print("refused" if refused else "allowed")
    else:
        sys.exit("usage: mytool.py hook | check <command>")


if __name__ == "__main__":
    main()
