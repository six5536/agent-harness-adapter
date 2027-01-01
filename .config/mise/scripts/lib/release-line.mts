// Compares a version with the release tags of a repository, so that a script that publishes
// a release of an older line, such as 0.2.2 after 0.3.0, doesn't make it the latest release.
// A line is the releases with the same major and minor version.

import { spawnSync } from "node:child_process";
import { catalogue } from "./catalogue.mts";
import { failureCause } from "./failure-cause.mts";

export const t = catalogue({
  noTags: "`git tag` failed, so the release tags are unknown: {{reason}}",
});

export interface OlderLine {
  // The tag of the highest release, such as v0.3.0.
  higher: string;
  // The npm dist-tag of the version's line, such as release-0.2.x. npm refuses a dist-tag
  // that is also a version range, such as 0.2.x.
  distTag: string;
}

function parseVersion(version: string): { nums: number[]; pre: string[] } {
  const stripped = version.replace(/^v/u, "").replace(/\+.*$/u, "");
  const dash = stripped.indexOf("-");
  const core = dash === -1 ? stripped : stripped.slice(0, dash);
  const pre = dash === -1 ? "" : stripped.slice(dash + 1);
  return { nums: core.split(".").map(Number), pre: pre === "" ? [] : pre.split(".") };
}

function comparePrerelease(p: string | undefined, q: string | undefined): number {
  if (p === undefined) {
    return -1;
  }
  if (q === undefined) {
    return 1;
  }
  const pn = /^\d+$/.test(p);
  const qn = /^\d+$/.test(q);
  if (pn && qn && Number(p) !== Number(q)) {
    return Number(p) - Number(q);
  }
  if (pn !== qn) {
    return pn ? -1 : 1;
  }
  if (p !== q) {
    return p < q ? -1 : 1;
  }
  return 0;
}

// Compares two versions by the precedence of Semantic Versioning, each with or without a
// leading `v`.
export function compareVersions(a: string, b: string): number {
  const x = parseVersion(a);
  const y = parseVersion(b);
  for (let i = 0; i < 3; i += 1) {
    const diff = (x.nums[i] ?? 0) - (y.nums[i] ?? 0);
    if (diff !== 0) {
      return diff;
    }
  }
  if (x.pre.length === 0 || y.pre.length === 0) {
    return y.pre.length - x.pre.length;
  }
  for (let i = 0; i < Math.max(x.pre.length, y.pre.length); i += 1) {
    const order = comparePrerelease(x.pre[i], y.pre[i]);
    if (order !== 0) {
      return order;
    }
  }
  return 0;
}

// The form of a release tag, a semantic version without build metadata after a `v`.
export const RELEASE_TAG = String.raw`v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?`;

// Returns the release tags of the repository whose git folder is `gitDir`, or without `gitDir`
// those of the repository of the folder `cwd`, from the lowest version to the highest. It
// throws where git fails, because an empty list would make an older line the latest release.
export function releaseTags(gitDir?: string, cwd?: string): string[] {
  const form = new RegExp(`^${RELEASE_TAG}$`, "u");
  const repository = gitDir === undefined ? [] : ["--git-dir", gitDir];
  // With git's setting column.ui or column.tag, git can print several tags on one line.
  const result = spawnSync("git", [...repository, "tag", "--no-column", "--list", "v*"], {
    encoding: "utf8",
    ...(cwd === undefined ? {} : { cwd }),
  });
  if (result.status !== 0) {
    throw new Error(t("noTags", { reason: failureCause(result) }));
  }
  return result.stdout
    .split("\n")
    .filter((tag) => form.test(tag))
    .toSorted(compareVersions);
}

// Returns the higher release and the dist-tag for the release `version`, or undefined where
// no higher release exists or `version` is a prerelease, which never becomes the latest
// release. `version` can have a leading `v`. A prerelease isn't a higher release. A checkout
// without tags, such as a shallow clone, gives undefined, as a first release does.
export function olderLine(version: string): OlderLine | undefined {
  const { nums, pre } = parseVersion(version);
  if (pre.length > 0) {
    return undefined;
  }
  const higher = releaseTags().findLast((tag) => !tag.includes("-"));
  if (higher === undefined || compareVersions(higher, version) <= 0) {
    return undefined;
  }
  const [major, minor] = nums;
  return { higher, distTag: `release-${String(major)}.${String(minor)}.x` };
}
