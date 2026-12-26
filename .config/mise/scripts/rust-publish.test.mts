// Tests how rust-publish.mts decides which crates are left to publish, with a
// stand-in for crates.io.

import assert from "node:assert/strict";
import { test } from "node:test";
import type { Package } from "./lib/cargo-metadata.mts";
import { type Fetch, needed, unpublished } from "./rust-publish.mts";

function crate(name: string): Package {
  return {
    name,
    version: "0.1.0",
    manifest: `/w/crates/${name}/Cargo.toml`,
    publish: null,
    metadata: null,
  };
}

const crates = [crate("demo-core"), crate("demo-cli")];

// A stand-in for crates.io that answers each request for a version with the status
// given for the crate's name, or with `404` for a crate that `statuses` leaves out.
function registry(statuses: Record<string, number>): Fetch {
  return (url) => {
    const name = /\/crates\/([^/]+)\//.exec(url)?.[1] ?? "";
    return Promise.resolve({ status: statuses[name] ?? 404 });
  };
}

// A stand-in for crates.io that doesn't answer. Each call returns a promise that
// rejects, as `fetch` does when the network fails.
const silent: Fetch = () => Promise.reject(new TypeError("fetch failed"));

test("each request names the crate and its version", async () => {
  const urls: string[] = [];
  const fetcher: Fetch = (url) => {
    urls.push(url);
    return Promise.resolve({ status: 200 });
  };
  await unpublished([crate("demo-core")], fetcher);
  assert.deepEqual(urls, ["https://crates.io/api/v1/crates/demo-core/0.1.0"]);
});

test("a crate whose version crates.io lacks is left to publish", async () => {
  const left = await unpublished(crates, registry({ "demo-core": 200 }));
  assert.deepEqual(
    left.map((c) => c.name),
    ["demo-cli"],
  );
});

// sokf-tests: six5536/rust:#rust-4_ac-1
test("needed is false where crates.io has the version of every crate", async () => {
  assert.equal(await needed(crates, registry({ "demo-core": 200, "demo-cli": 200 })), false);
});

test("needed is false where the workspace has no crate to publish", async () => {
  assert.equal(await needed([], silent), false);
});

// sokf-tests: six5536/rust:#rust-4_ac-2
test("needed is true where crates.io lacks the version of a crate", async () => {
  assert.equal(await needed(crates, registry({ "demo-core": 200 })), true);
});

test("needed is true where crates.io answers with an error", async () => {
  assert.equal(await needed(crates, registry({ "demo-core": 200, "demo-cli": 500 })), true);
});

// sokf-tests: six5536/rust:#rust-7_ac-1
test("needed is true where crates.io doesn't answer, and writes the cause", async (t) => {
  const error = t.mock.method(console, "error", () => {});
  assert.equal(await needed(crates, silent), true);
  assert.match(String(error.mock.calls[0]?.arguments[0]), /didn't answer: TypeError: fetch failed/);
});

// sokf-tests: six5536/rust:#rust-7_ac-1
test("each request has a time limit", async () => {
  const signals: (AbortSignal | null | undefined)[] = [];
  const fetcher: Fetch = (_, init) => {
    signals.push(init.signal);
    return Promise.resolve({ status: 200 });
  };
  await unpublished([crate("demo-core")], fetcher);
  assert.ok(signals[0] instanceof AbortSignal);
});
