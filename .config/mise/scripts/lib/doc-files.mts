// Tells a project's documents from its code, for pack-tests.mts and commit-check.mts.
// A document is a Markdown file, or any file under /knowledge/ or under a pack's
// knowledge store, /.packs/<SCOPE>/<PACK>/knowledge/. pakf gives each path with a
// leading `/`, and git without one, so the rule accepts both.

const DOCUMENT_FOLDER = /^\/?(?:knowledge|\.packs\/[^/]+\/[^/]+\/knowledge)\//u;

// Whether the file at `path`, relative to the project's root, is a document.
export function isDocument(path: string): boolean {
  return path.endsWith(".md") || DOCUMENT_FOLDER.test(path);
}
