"""agent-harness-adapter for Python: one agent setup, every coding agent.

The package installs instructions, skills, and hooks into Claude Code, Codex,
Gemini CLI, GitHub Copilot, Cursor, Factory Droid, Pi, OpenCode, Kilo Code,
Qwen Code, Devin, and any agent that reads ``AGENTS.md``. The project keeps
them once, in ``AGENTS.md`` and ``.agents/`` (the config), or a tool declares
them in its manifest. A hook reads and writes Claude Code's format in every
harness, through ``parse_hook``, ``answer_hook``, and ``run_hook``. A
function that fails raises ``ValueError`` with the library's message.
"""


import json
import os
import re
from typing import Any, Dict, Iterable, List, Optional, Union

from . import _native

__all__ = [
    "install",
    "status",
    "uninstall",
    "edits",
    "keep_instructions",
    "follow",
    "parse_hook",
    "answer_hook",
    "run_hook",
    "schema",
    "MANIFEST_VERSION",
]

__version__: str = _native.__version__
MANIFEST_VERSION: int = _native.MANIFEST_VERSION

Manifest = Union[str, "os.PathLike[str]", Dict[str, Any]]
PathLike = Union[str, "os.PathLike[str]", None]


def _source(manifest: Optional[Manifest]):
    """(path, json) for the native call, from a path, a manifest as a dict,
    or ``None`` for the config."""
    if manifest is None:
        return None, None
    if isinstance(manifest, dict):
        return None, json.dumps(manifest)
    return os.fspath(manifest), None


def _path(p):
    return None if p is None else os.fspath(p)


def _valid_unicode(text: str) -> str:
    """``text`` with ``U+FFFD`` for what isn't valid Unicode, which the native
    module refuses. A Python string can contain half of a surrogate pair, and
    Python gives the halves ``U+DC80`` to ``U+DCFF`` for bytes that aren't
    UTF-8. Don't use this function for a text that goes into a file, or for a
    path, because the text would change without an error, and the path would
    refer to another file."""
    if not isinstance(text, str):
        return text  # The native module refuses it with a `TypeError`.
    # This joins the two halves of a whole pair, as Node.js does.
    text = text.encode("utf-16", "surrogatepass").decode("utf-16", "surrogatepass")
    text = re.sub("[\ud800-\udc7f\udd00-\udfff]", "\ufffd", text)
    # Each half that is left stands for a byte. The bytes are decoded again,
    # because the bytes of one incomplete character become one U+FFFD, as in
    # `run_hook`, not one for each byte.
    return text.encode("utf-8", "surrogateescape").decode("utf-8", "replace")


def _options(harnesses, scope, root, home, force=False) -> str:
    return json.dumps(
        {
            "harnesses": list(harnesses or []),
            "scope": scope,
            "root": _path(root),
            "home": _path(home),
            "force": force if isinstance(force, bool) else list(force),
        }
    )


def install(
    manifest: Optional[Manifest],
    harnesses: Optional[Iterable[str]] = None,
    *,
    scope: str = "project",
    root: PathLike = None,
    home: PathLike = None,
    force: Union[bool, Iterable[str]] = False,
) -> Dict[str, Any]:
    """Install the manifest's integration for ``harnesses`` (ids, or "all").

    From the config, an install follows the project's list of harnesses, the
    config's key ``harnesses``: it adds the named harnesses to the list,
    installs into every harness of the list, and takes the setup out of every
    other harness. Without ``harnesses``, it follows the list as it is.

    ``manifest`` is a manifest file's path (TOML, or JSON when the name ends
    in ``.json``), a manifest as a dict (the paths of its text files and
    sources are relative to the working directory), or ``None`` for the
    config, ``.agents/agent-harness-adapter.toml`` or
    ``.agents/agent-harness-adapter.json``, found as the command finds it.
    ``root`` is the project directory (default: the config's project when
    ``manifest`` is ``None``, outside user scope, else the working
    directory). ``home`` is the home directory.
    ``force`` overwrites parts edited by hand: ``True`` for every part not
    declined, or a list of part names, and from the config only in the named
    harnesses, if any are named. The config declines a part with
    ``[harness.<id>] without = [...]``. Returns the result, as
    ``agent-harness-adapter install --json`` prints it.
    """
    path, text = _source(manifest)
    options = _options(harnesses, scope, root, home, force)
    return json.loads(_native.install(path, text, options))


def uninstall(
    manifest: Optional[Manifest],
    harnesses: Iterable[str],
    *,
    scope: str = "project",
    root: PathLike = None,
    home: PathLike = None,
    force: bool = False,
) -> Dict[str, Any]:
    """Take the manifest's integration back out of ``harnesses`` (ids, or
    "all" for the installed ones). From the config, it also takes the named
    ids off the project's list of harnesses, and "all" leaves the list as it
    is. Without a harness, it does nothing. A part edited by hand stays unless
    ``force`` is true. A part that another installed harness reads stays.
    Returns the result, as ``agent-harness-adapter uninstall --json``
    prints it.
    """
    path, text = _source(manifest)
    return json.loads(_native.uninstall(path, text, _options(harnesses, scope, root, home, force)))


def status(
    manifest: Optional[Manifest],
    harnesses: Optional[Iterable[str]] = None,
    *,
    scope: str = "project",
    root: PathLike = None,
    home: PathLike = None,
) -> Dict[str, Any]:
    """The state of each part, for ``harnesses`` or the installed ones. From
    a config that lists harnesses, a call without ``harnesses`` also gives
    the state for the listed ones. ``not_listed`` then gives the harnesses
    that are only installed, and ``not_installed`` those that are only
    listed."""
    path, text = _source(manifest)
    return json.loads(_native.status(path, text, _options(harnesses, scope, root, home)))


def edits(
    manifest: Optional[Manifest],
    harnesses: Optional[Iterable[str]] = None,
    *,
    scope: str = "project",
    root: PathLike = None,
    home: PathLike = None,
) -> List[Dict[str, Any]]:
    """Each file of a part edited by hand, for ``harnesses`` or the
    installed ones, as ``{"harness", "part", "path", "expected", "found"}``:
    ``expected`` is the text that install would write, and ``found`` the
    text found."""
    path, text = _source(manifest)
    return json.loads(_native.edits(path, text, _options(harnesses, scope, root, home)))


def keep_instructions(
    manifest: Optional[Manifest],
    text: str,
    *,
    scope: str = "project",
    root: PathLike = None,
    home: PathLike = None,
) -> Dict[str, Any]:
    """Write ``text`` as the project's own: plain text right after the
    tool's block, one time in each file of an installed harness's
    instructions. When no file contains the block, write the text in
    ``AGENTS.md`` at project scope, and raise at any other scope. A file
    that already has the text there isn't written. Returns ``{"report"}``,
    a report to print unchanged. A ``text`` that isn't valid Unicode raises
    an error, and no file changes."""
    path, json_text = _source(manifest)
    return json.loads(_native.keep_instructions(path, json_text, text, _options(None, scope, root, home)))


def follow(
    tool: str,
    instructions: Optional[str] = None,
    *,
    allow_commands: Optional[Iterable[str]] = None,
    keep: Optional[str] = None,
    block_order: str = "installed",
    scope: str = "project",
    root: PathLike = None,
    home: PathLike = None,
) -> Dict[str, Any]:
    """Hand over the tool's ``instructions`` (``None`` takes its block out
    of every harness), its ``allow_commands`` (the start of each command that
    an agent can run without asking), a text to ``keep`` as the project's
    own, and whether its block comes ``"last"``. The library removes each
    command that an earlier call had and this one leaves out. The library
    chooses every file, and takes the harnesses from the project's list. For
    a project without a list, a call with ``instructions`` or
    ``allow_commands`` at the project scope writes the first one into the
    config.
    Returns ``{"report", "exit", "kept"}``: a report to print unchanged, the
    command's exit code (0 when done, 1 when the block or the allowed
    commands of a harness were edited by hand and left as found, 2 for a
    refusal), and whether a file has the text to ``keep``. ``kept`` is
    ``True`` only when the library found the text in a file from which a
    harness always loads instructions, outside fenced code and every tool's
    block, so that the tool can delete its own copy. It is ``False`` when the
    library didn't find the text or refused the call, and ``None`` without a
    text to keep. For a call refused because a text or a path isn't valid
    Unicode, ``kept`` is ``False`` even without a text to keep. The function
    never raises for a refusal."""
    if not isinstance(tool, str):
        no_text = keep is None or (isinstance(keep, str) and not keep.strip())
        return {
            "report": "error: give the tool's name as a string\n",
            "exit": 2,
            "kept": None if no_text else False,
        }
    # A single string goes on unchanged, and the native module refuses it.
    # `list` would make each of its letters a command.
    if allow_commands is not None and not isinstance(allow_commands, str):
        allow_commands = list(allow_commands)
    options = {
        "instructions": instructions,
        "allow_commands": allow_commands,
        "keep": keep,
        "block_order": block_order,
        "scope": scope,
        "root": _path(root),
        "home": _path(home),
    }
    return json.loads(_native.follow(_valid_unicode(tool), json.dumps(options)))


def parse_hook(harness: str, event: str, text: str) -> Dict[str, Any]:
    """The hook contract's input for what ``harness`` sent at ``event``:
    Claude Code's input (``hook_event_name``, ``tool_name``, ``tool_input``,
    …), with ``harness`` and ``tool_kind``. A ``text`` that doesn't parse
    gives an input with only ``hook_event_name``, ``harness``, and the cause
    as ``parse_error``. A hook that denies anything must then deny too, as
    ``run_hook`` does, because it can't check the tool call. ``U+FFFD``
    replaces what isn't valid Unicode in ``text``. Read the input with
    ``sys.stdin.buffer.read().decode("utf-8", errors="replace")``, because in
    most locales ``sys.stdin.read()`` raises an error for a byte that isn't
    UTF-8."""
    return json.loads(_native.parse_hook(harness, event, _valid_unicode(text)))


def answer_hook(harness: str, event: str, answer: Dict[str, Any]) -> Dict[str, Any]:
    """What the hook command writes for ``answer``, Claude Code's answer
    JSON (for example ``{"decision": "block", "reason": "..."}``), as
    ``harness`` expects it: ``{"stdout", "stderr", "exit"}``.
    """
    return json.loads(_native.answer_hook(harness, event, json.dumps(answer)))


def _read_utf8(stream) -> str:
    """The text of ``stream``, which harnesses write in UTF-8. Python before
    3.15 decodes a pipe with the code page on Windows. A stream without a byte
    buffer, such as ``io.StringIO``, gives its own text."""
    buffer = getattr(stream, "buffer", None)
    if buffer is None:
        return _valid_unicode(stream.read())
    # A byte that isn't UTF-8 must not stop the hook, which would then check
    # nothing.
    return buffer.read().decode("utf-8", errors="replace")


def _write_in_utf8(stream) -> None:
    """Make ``stream`` encode its text in UTF-8, which harnesses read. A stream
    without an encoding to change, such as ``io.StringIO``, stays as it is."""
    reconfigure = getattr(stream, "reconfigure", None)
    if reconfigure is not None:
        # Without ``errors``, the call would make stderr strict.
        reconfigure(encoding="utf-8", errors=stream.errors)


def run_hook(harness: str, event: str, decide) -> int:
    """Be a hook command: read the harness's input on stdin, call
    ``decide(input) -> answer`` (Claude Code's answer JSON as a dict, or
    ``None`` to allow), write what the harness expects, and return the exit
    code, for ``sys.exit(run_hook(...))``. At an event that a hook can deny,
    an input that doesn't parse is denied without a call of ``decide``. From the call on, ``sys.stdout``
    and ``sys.stderr`` write UTF-8, also for what ``decide`` prints.
    """
    import sys

    _write_in_utf8(sys.stdout)
    _write_in_utf8(sys.stderr)
    read = json.loads(_native.read_hook(harness, event, _read_utf8(sys.stdin)))
    out = read["denial"] or answer_hook(harness, event, decide(read["input"]) or {})
    if out["stderr"]:
        sys.stderr.write(out["stderr"])
    sys.stdout.write(out["stdout"])
    sys.stdout.flush()
    return out["exit"]


def schema(contract: str) -> Dict[str, Any]:
    """The JSON Schema of "manifest", "hooks", "hook-input", "hook-answer",
    or "result"."""
    return json.loads(_native.schema(contract))
