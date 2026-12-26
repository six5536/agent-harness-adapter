import base from "./.config/oxc/oxfmt.base.json" with { type: "json" };
import { extraIgnorePatterns } from "./.config/oxc/ignore.mts";

export default { ...base, ignorePatterns: [...base.ignorePatterns, ...extraIgnorePatterns()] };
