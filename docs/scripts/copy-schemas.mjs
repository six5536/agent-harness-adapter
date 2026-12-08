// Copies the published JSON schemas from the repository's schema/ to
// docs/public/schema/, from which the site serves them. The dev and build
// scripts of package.json run this script before they start Astro.
import fs from "node:fs";

const from = new URL("../../schema/", import.meta.url);
const to = new URL("../public/schema/", import.meta.url);
fs.rmSync(to, { recursive: true, force: true });
fs.mkdirSync(to, { recursive: true });
for (const name of fs.readdirSync(from)) {
  if (name.endsWith(".json")) fs.copyFileSync(new URL(name, from), new URL(name, to));
}
