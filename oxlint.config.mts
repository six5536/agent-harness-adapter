import base from "./.config/oxc/oxlint.base.json" with { type: "json" };
import { extraIgnorePatterns } from "./.config/oxc/ignore.mts";

// The packages of the npm workspace under apps/ and libs/ each lint themselves with their
// own settings, through their script `lint`, which lint:check:workspaces runs.
// sokf-implements: six5536/project-core:#tasks-7_ac-1
export default {
  extends: [base],
  ignorePatterns: [
    ".sokf/**",
    ".pakf/**",
    "packs/*/files/**",
    "apps/**",
    "libs/**",
    ...extraIgnorePatterns(),
  ],
};
