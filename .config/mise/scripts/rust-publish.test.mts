// Tests how rust-publish.mts decides which crates are left to publish, with stand-ins for
// crates.io and for `cargo publish`, and how it reads the default registry from cargo's own
// configuration.

import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import type { Package } from "./lib/cargo-metadata.mts";
import { inTempFolder, testEnv } from "./lib/test-env.mts";
import {
  type Cargo,
  defaultRegistry,
  type Fetch,
  needed,
  publish,
  t as text,
  unpublished,
} from "./rust-publish.mts";

// `registries` is the crate's `publish` list, as `cargo metadata` reports it.
function crate(name: string, registries: string[] | null = null): Package {
  return {
    name,
    version: "0.1.0",
    manifest: `/w/crates/${name}/Cargo.toml`,
    publish: registries,
    metadata: null,
  };
}

const crates = [crate("demo-core"), crate("demo-cli")];

// Crates that can't be published to crates.io: one for another registry, and one whose
// `Cargo.toml` sets `publish = false`.
const elsewhere = [crate("demo-internal", ["internal"]), crate("demo-private", [])];

// A stand-in for crates.io that answers each request for a version with the status
// given for the crate's name, or with `404` for a crate that `statuses` leaves out.
function registry(statuses: Record<string, number>): Fetch {
  return (url) => {
    const name = /\/crates\/([^/]+)\//.exec(url)?.[1] ?? "";
    return Promise.resolve({ status: statuses[name] ?? 404 });
  };
}

// A stand-in for crates.io that doesn't answer. Each call returns a promise that
// rejects with `cause`, as `fetch` does when the network fails.
function unreachable(cause: Error): Fetch {
  return () => Promise.reject(new TypeError("fetch failed", { cause }));
}

const silent = unreachable(new Error("getaddrinfo ENOTFOUND crates.io"));
const silentReason = "fetch failed: getaddrinfo ENOTFOUND crates.io";

// The arguments of each `cargo publish`, before the crates that it excludes.
const publishArgs = ["publish", "--workspace", "--locked", "--registry", "crates-io"];

// The default registry of a cargo configuration that sets none.
const noDefault = (): undefined => undefined;

// A stand-in for cargo, for a test in which cargo must not run.
const noCargo: Cargo = () => {
  throw new Error("cargo ran");
};

test("each request names the crate and its version", async () => {
  const urls: string[] = [];
  const fetcher: Fetch = (url) => {
    urls.push(url);
    return Promise.resolve({ status: 200 });
  };
  await unpublished([crate("demo-core")], fetcher);
  assert.deepEqual(urls, ["https://crates.io/api/v1/crates/demo-core/0.1.0"]);
});

// sokf-tests: six5536/rust:#st-4
test("a crate whose version crates.io lacks is left to publish", async () => {
  const left = await unpublished(crates, registry({ "demo-core": 200 }));
  assert.deepEqual(
    left.map((c) => c.name),
    ["demo-cli"],
  );
});

// sokf-tests: six5536/rust:#st-4
test("needed is false where crates.io has the version of every crate", async () => {
  assert.equal(await needed(crates, registry({ "demo-core": 200, "demo-cli": 200 })), false);
});

test("needed is false where the workspace has no crate to publish", async () => {
  assert.equal(await needed([], silent), false);
});

test("needed is false where no crate can be published to crates.io", async () => {
  assert.equal(await needed(elsewhere, registry({})), false);
});

test("needed is true where crates.io lacks the version of a crate", async () => {
  assert.equal(await needed(crates, registry({ "demo-core": 200 })), true);
});

test("needed is true where crates.io answers with an error, and writes the cause", async (t) => {
  const error = t.mock.method(console, "error", () => {});
  assert.equal(await needed(crates, registry({ "demo-core": 200, "demo-cli": 500 })), true);
  const reason = text("errorStatus", { crates: "demo-cli 0.1.0 (500)" });
  assert.equal(
    error.mock.calls[0]?.arguments[0],
    text("lookupFailed", { task: "publish:needed:rust", reason }),
  );
});

test("needed is true where crates.io doesn't answer, and writes the cause", async (t) => {
  const error = t.mock.method(console, "error", () => {});
  assert.equal(await needed(crates, silent), true);
  assert.equal(
    error.mock.calls[0]?.arguments[0],
    text("lookupFailed", { task: "publish:needed:rust", reason: silentReason }),
  );
});

// sokf-tests: six5536/rust:#st-4
test("publish publishes only the crates whose version crates.io lacks", async () => {
  const runs: string[][] = [];
  const cargo: Cargo = (args) => {
    runs.push(args);
    return 0;
  };
  assert.equal(await publish(crates, registry({ "demo-core": 200 }), cargo, noDefault), true);
  assert.deepEqual(runs, [[...publishArgs, "--exclude", "demo-core"]]);
});

test("publish leaves out each crate that can't be published to crates.io", async (t) => {
  t.mock.method(console, "error", () => {});
  const runs: string[][] = [];
  const cargo: Cargo = (args) => {
    runs.push(args);
    return 0;
  };
  const both = crate("demo-both", ["internal", "crates-io"]);
  assert.equal(
    await publish([...crates, both, ...elsewhere], registry({}), cargo, noDefault),
    true,
  );
  assert.deepEqual(runs, [
    [...publishArgs, "--exclude", "demo-internal", "--exclude", "demo-private"],
  ]);
});

test("publish lists each crate for another registry, and passes where no other is left", async (t) => {
  const error = t.mock.method(console, "error", () => {});
  assert.equal(await publish(elsewhere, registry({}), noCargo, noDefault), true);
  assert.deepEqual(
    error.mock.calls.map((call) => String(call.arguments[0])),
    [text("leftOut", { crates: "demo-internal" })],
  );
});

// sokf-tests: six5536/rust:#st-4
test("publish sends crates whose publish settings differ to crates.io", async () => {
  const runs: string[][] = [];
  const cargo: Cargo = (args) => {
    runs.push(args);
    return 0;
  };
  const differing = [
    crate("demo-core"),
    crate("demo-cli", ["crates-io"]),
    crate("demo-both", ["internal", "crates-io"]),
  ];
  for (const registryName of [undefined, "crates-io"]) {
    assert.equal(await publish(differing, registry({}), cargo, () => registryName), true);
  }
  assert.deepEqual(runs, [publishArgs, publishArgs]);
});

test("publish publishes nothing, and lists each crate without a registry, where cargo's default registry isn't crates.io", async (t) => {
  const error = t.mock.method(console, "error", () => {});
  const all = [...crates, crate("demo-listed", ["crates-io"])];
  assert.equal(await publish(all, registry({}), noCargo, () => "internal"), false);
  assert.deepEqual(
    error.mock.calls.map((call) => String(call.arguments[0])),
    [text("noRegistry", { registry: "internal", crates: "demo-core, demo-cli" })],
  );
});

test("publish ignores cargo's default registry where each crate left to publish lists its registries", async () => {
  const runs: string[][] = [];
  const cargo: Cargo = (args) => {
    runs.push(args);
    return 0;
  };
  const listed = [crate("demo-core"), crate("demo-cli", ["crates-io"])];
  const fetcher = registry({ "demo-core": 200 });
  assert.equal(await publish(listed, fetcher, cargo, () => "internal"), true);
  assert.deepEqual(runs, [[...publishArgs, "--exclude", "demo-core"]]);
});

test("publish publishes nothing where it can't read cargo's default registry", async (t) => {
  const error = t.mock.method(console, "error", () => {});
  const published = await publish(crates, registry({}), noCargo, () => {
    throw new Error("exit status 101");
  });
  assert.equal(published, false);
  assert.deepEqual(
    error.mock.calls.map((call) => String(call.arguments[0])),
    [text("defaultFailed", { reason: "exit status 101" })],
  );
});

// Runs `defaultRegistry` in a new folder whose cargo configuration is `config`, with
// `variables` added to the environment. CARGO_HOME is in the folder too, because cargo
// also reads the configuration there, which on the machine is the user's.
function defaultOf(config: string, variables: Record<string, string> = {}): string | undefined {
  return inTempFolder((dir) => {
    mkdirSync(join(dir, ".cargo"));
    writeFileSync(join(dir, ".cargo", "config.toml"), config);
    const env = { ...testEnv(dir), CARGO_HOME: join(dir, "cargo-home"), ...variables };
    return defaultRegistry(dir, env);
  });
}

test("the default registry is the one that cargo uses", async (t) => {
  const internal = '[registry]\ndefault = "internal"\n';
  await t.test("none where nothing sets it", () => {
    assert.equal(defaultOf(""), undefined);
  });
  await t.test("the one of the configuration file", () => {
    assert.equal(defaultOf(internal), "internal");
  });
  await t.test("the one of the environment variable", () => {
    assert.equal(defaultOf("", { CARGO_REGISTRY_DEFAULT: "other" }), "other");
  });
  const replaced = '[source.crates-io]\nreplace-with = "mirror"\n';
  await t.test("the source that replaces crates.io where nothing sets a default", () => {
    assert.equal(defaultOf(replaced), "mirror");
  });
  await t.test("the one of the file before the source that replaces crates.io", () => {
    assert.equal(defaultOf(`[registry]\ndefault = "crates-io"\n${replaced}`), "crates-io");
  });
  await t.test("the one of the variable before the one of the file", () => {
    assert.equal(defaultOf(internal, { CARGO_REGISTRY_DEFAULT: "crates-io" }), "crates-io");
  });
});

test("reading the default registry fails where cargo can't read its configuration", () => {
  assert.throws(() => defaultOf("[registry"), /could not load Cargo configuration/);
});

test("reading the default registry fails where its value isn't a string", () => {
  assert.throws(() => defaultOf('[registry]\ndefault = ["internal"]\n'), {
    message: text("notAName", { key: "registry.default" }),
  });
});

// sokf-tests: six5536/rust:#st-4
test("publish passes without cargo where crates.io has the version of every crate", async () => {
  const statuses = { "demo-core": 200, "demo-cli": 200 };
  assert.equal(await publish(crates, registry(statuses), noCargo, () => "internal"), true);
});

test("publish fails where cargo fails or ends on a signal", async () => {
  for (const status of [101, null]) {
    assert.equal(await publish(crates, registry({}), () => status, noDefault), false);
  }
});

test("publish fails before it runs cargo where it can't tell which versions exist", async (t) => {
  const cases: { title: string; fetcher: Fetch; reason: string }[] = [
    {
      title: "crates.io answers with an error for one crate and lacks the other",
      fetcher: registry({ "demo-cli": 503 }),
      reason: text("errorStatus", { crates: "demo-cli 0.1.0 (503)" }),
    },
    {
      title: "crates.io answers with an error for each crate",
      fetcher: registry({ "demo-core": 429, "demo-cli": 503 }),
      reason: text("errorStatus", { crates: "demo-core 0.1.0 (429), demo-cli 0.1.0 (503)" }),
    },
    { title: "crates.io doesn't answer", fetcher: silent, reason: silentReason },
    {
      title: "each address of crates.io refuses the connection",
      fetcher: unreachable(Object.assign(new AggregateError([]), { code: "ECONNREFUSED" })),
      reason: "fetch failed: ECONNREFUSED",
    },
    {
      title: "crates.io doesn't answer in time",
      fetcher: () => Promise.reject(new DOMException("timed out", "TimeoutError")),
      reason: "timed out",
    },
  ];
  for (const { title, fetcher, reason } of cases) {
    await t.test(title, async (sub) => {
      const error = sub.mock.method(console, "error", () => {});
      assert.equal(await publish(crates, fetcher, noCargo, noDefault), false);
      assert.deepEqual(
        error.mock.calls.map((call) => String(call.arguments[0])),
        [text("lookupFailed", { task: "publish:rust", reason })],
      );
    });
  }
});

test("each request has a time limit", async () => {
  const signals: (AbortSignal | null | undefined)[] = [];
  const fetcher: Fetch = (_, init) => {
    signals.push(init.signal);
    return Promise.resolve({ status: 200 });
  };
  await unpublished([crate("demo-core")], fetcher);
  assert.ok(signals[0] instanceof AbortSignal);
});
