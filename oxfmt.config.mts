import base from "./.config/oxc/oxfmt.base.json" with { type: "json" };
import { extraIgnorePatterns } from "./.config/oxc/ignore.mts";

// A file written by sokf or pakf outside .sokf/ and .pakf/, such as AGENTS.md, needs no
// pattern, because both tools compare it by its meaning, so a new layout isn't an edit.
export default { ...base, ignorePatterns: [...base.ignorePatterns, ...extraIgnorePatterns()] };
