// Checks or prints the release notes of a version, which come from the message of its
// tag. `mise run release` writes the notes assembled from the release notes into the
// message, and the export of a public mirror writes the public notes into the message of
// the public mirror's tag.
//
// Usage: changelog.mts check|notes <version>

import { spawnSync } from "node:child_process";
import process from "node:process";

function tagNotes(version: string): string {
  const tag = `refs/tags/v${version}`;
  spawnSync("git", ["fetch", "--force", "origin", `${tag}:${tag}`], { stdio: "ignore" });
  return spawnSync("git", ["for-each-ref", tag, "--format=%(contents:body)"], {
    encoding: "utf8",
  }).stdout.trim();
}

const mode = process.argv.at(2);
const version = process.argv.at(3);
if (version === undefined) {
  console.error("usage: changelog.mts check|notes <version>");
  process.exit(2);
}
const notes = tagNotes(version);
// sokf-implements: six5536/publish:#rel-3_ac-1
if (notes === "") {
  console.error(`changelog: the tag of version ${version} has no release notes in its message`);
  process.exit(1);
}
if (mode === "notes") {
  console.log(notes);
}
