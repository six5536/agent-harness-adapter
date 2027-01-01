// Tests launcher-publish.mts in a scratch project. A stand-in for npm records its
// arguments and the token in its environment, and one test runs the real npm behind a
// proxy on this machine, as a dry run, so that nothing reaches npm's registry.

import assert from "node:assert/strict";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import {
  command,
  runScript,
  writeLauncher,
  writePackage,
  writePlatformPackage,
  writeStandIn,
} from "./lib/launcher-scratch.mts";
import type { Outcome } from "./lib/launcher-scratch.mts";
import { makeTaggedRepository } from "./lib/test-env.mts";
import { t } from "./launcher-publish.mts";

// One run of the stand-in for npm: its arguments, and its setting for the token of
// registry.npmjs.org, or null without one.
interface Call {
  args: string[];
  token: string | null;
}

function isCall(value: unknown): value is Call {
  return (
    typeof value === "object" &&
    value !== null &&
    "args" in value &&
    Array.isArray(value.args) &&
    "token" in value
  );
}

interface Scratch {
  scratch: string;
  project: string;
  publish: (extra?: Record<string, string>) => Promise<Outcome>;
}

const token = "npm_example";
const tokenVariable = "npm_config_//registry.npmjs.org/:_authToken";
const listed = ["tool-darwin-arm64", "tool-linux-x64"];

// Runs `body` with a scratch project whose launcher lists the packages in `listed`, and
// whose dist/ contains the binary of each. packages/ also contains a package not listed
// by the launcher, example-node-linux-x64. The project's repository has the tags `tags`.
async function inProject(
  body: (context: Scratch) => Promise<void>,
  tags: string[] = [],
): Promise<void> {
  const scratch = mkdtempSync(join(tmpdir(), "launcher-publish-"));
  try {
    const project = join(scratch, "project");
    writeLauncher(
      project,
      listed.map((name) => `@example/${name}`),
    );
    writePlatformPackage(project, "example-node-linux-x64", "linux-x64");
    for (const folder of listed) {
      const platform = folder.replace("tool-", "");
      writePlatformPackage(project, folder, platform);
      mkdirSync(join(project, "dist", platform), { recursive: true });
      writeFileSync(join(project, "dist", platform, command), `the binary of ${platform}`);
    }
    makeTaggedRepository(scratch, project, tags);
    await body({
      scratch,
      project,
      publish: (extra = {}) => runScript(scratch, project, "launcher-publish.mts", [], extra),
    });
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

// Writes the stand-in for npm, whose `npm view` finds no package and whose `npm publish`
// passes, and returns a function that reads its calls.
function standInForNpm(scratch: string): () => Call[] {
  const calls = join(scratch, "calls");
  mkdirSync(calls);
  writeStandIn(
    scratch,
    "npm",
    `const { readdirSync, writeFileSync } = require("node:fs");
const folder = ${JSON.stringify(calls)};
const args = process.argv.slice(2);
const token = process.env[${JSON.stringify(tokenVariable)}] ?? null;
const file = String(readdirSync(folder).length).padStart(3, "0");
writeFileSync(require("node:path").join(folder, file), JSON.stringify({ args, token }));
process.exitCode = args[0] === "view" ? 1 : 0;
`,
  );
  return () =>
    readdirSync(calls)
      .toSorted()
      .map((file): unknown => JSON.parse(readFileSync(join(calls, file), "utf8")))
      .filter((call) => isCall(call));
}

// The folders of packages/ published by the calls, in order.
function published(calls: Call[]): string[] {
  return calls
    .filter(({ args }) => args[0] === "publish")
    .map(({ args }) => (args[1] ?? "").replaceAll("\\", "/").replace("./packages/", ""));
}

// sokf-tests: six5536/rust-cli-npm:#st-2
test("the publish puts each binary into its listed package, publishes the launcher last, and skips other packages", async () => {
  await inProject(async ({ scratch, project, publish }) => {
    const calls = standInForNpm(scratch);
    const outcome = await publish();
    assert.equal(outcome.status, 0, outcome.output);
    assert.deepEqual(published(calls()), [...listed, "cli"]);
    assert.ok(!existsSync(join(project, "packages", "example-node-linux-x64", "bin")));
    assert.ok(!existsSync(join(project, "packages", "cli", "bin")));
    for (const folder of listed) {
      const binary = readFileSync(join(project, "packages", folder, "bin", command), "utf8");
      assert.equal(binary, `the binary of ${folder.replace("tool-", "")}`);
    }
  });
});

test("a prerelease goes to npm's tag next, and any other version to latest", async () => {
  for (const [version, tag] of [
    ["1.2.3-rc.1", "next"],
    ["1.2.3", "latest"],
  ]) {
    await inProject(async ({ scratch, project, publish }) => {
      const calls = standInForNpm(scratch);
      for (const folder of [...listed, "cli"]) {
        const path = join(project, "packages", folder, "package.json");
        writeFileSync(path, readFileSync(path, "utf8").replaceAll("1.2.3", version));
      }
      const outcome = await publish();
      assert.equal(outcome.status, 0, outcome.output);
      const publishes = calls().filter(({ args }) => args[0] === "publish");
      assert.deepEqual(
        publishes.map(({ args }) => args.slice(2)),
        [...listed, "cli"].map(() => ["--tag", tag]),
      );
    });
  }
});

test("every package of a release below a higher release goes to its line's dist-tag, with a message", async () => {
  await inProject(
    async ({ scratch, publish }) => {
      const calls = standInForNpm(scratch);
      const outcome = await publish();
      assert.equal(outcome.status, 0, outcome.output);
      const publishes = calls().filter(({ args }) => args[0] === "publish");
      assert.deepEqual(
        publishes.map(({ args }) => args.slice(2)),
        [...listed, "cli"].map(() => ["--tag", "release-1.2.x"]),
      );
      const messages = [...listed, "tool"].map((name) =>
        t("olderLine", {
          package: `@example/${name}@1.2.3`,
          higher: "v1.3.0",
          tag: "release-1.2.x",
        }),
      );
      const lines = messages.map((message) => `${t("line", { message })}\n`);
      assert.equal(outcome.output, lines.join(""));
    },
    ["v1.2.3", "v1.3.0", "v2.0.0-rc.1"],
  );
});

test("a listed package without a folder fails before any publish", async () => {
  await inProject(async ({ scratch, project, publish }) => {
    const calls = standInForNpm(scratch);
    rmSync(join(project, "packages", "tool-linux-x64"), { recursive: true });
    const outcome = await publish();
    assert.equal(outcome.status, 1, outcome.output);
    const message = t("noFolders", { packages: "@example/tool-linux-x64" });
    assert.equal(outcome.output, `${t("line", { message })}\n`);
    assert.deepEqual(calls(), []);
  });
});

test("a listed package without an os or a cpu fails, because no binary is built for it", async () => {
  await inProject(async ({ scratch, project, publish }) => {
    const calls = standInForNpm(scratch);
    writePackage(project, "tool-darwin-arm64", {
      name: "@example/tool-darwin-arm64",
      version: "1.2.3",
    });
    const outcome = await publish();
    assert.equal(outcome.status, 1, outcome.output);
    const message = t("notBuilt", { path: join("dist", "-", command) });
    assert.ok(outcome.output.includes(t("line", { message })), outcome.output);
    assert.deepEqual(published(calls()), []);
  });
});

test("npm publish gets the token in its environment, and no argument contains it", async () => {
  await inProject(async ({ scratch, publish }) => {
    const calls = standInForNpm(scratch);
    const outcome = await publish({ NPM_TOKEN: token });
    assert.equal(outcome.status, 0, outcome.output);
    assert.equal(published(calls()).length, 3);
    for (const call of calls()) {
      assert.ok(!call.args.some((argument) => argument.includes(token)), call.args.join(" "));
      assert.equal(call.token, call.args[0] === "publish" ? token : null);
    }
  });
});

test("an empty NPM_TOKEN gives npm no token", async () => {
  await inProject(async ({ scratch, publish }) => {
    const calls = standInForNpm(scratch);
    const outcome = await publish({ NPM_TOKEN: "" });
    assert.equal(outcome.status, 0, outcome.output);
    assert.equal(published(calls()).length, 3);
    assert.ok(calls().every((call) => call.token === null));
  });
});

// The registry's URL starts with http:, so npm sends each request in full to the proxy,
// which answers it with the status 404. npm finds the token by the registry's host,
// whatever the scheme.
test("the real npm sends the token to registry.npmjs.org in a dry run", async () => {
  const requests: string[] = [];
  const proxy = createServer((request, response) => {
    const auth = request.headers.authorization ?? "none";
    requests.push(`${request.method ?? ""} ${request.url ?? ""} ${auth}`);
    response.writeHead(404, { "content-type": "application/json" });
    response.end('{"error":"Not found"}');
  });
  await new Promise<void>((resolve) => {
    proxy.listen(0, "127.0.0.1", resolve);
  });
  const address = proxy.address();
  const port = typeof address === "object" && address !== null ? address.port : 0;
  try {
    await inProject(async ({ publish }) => {
      const outcome = await publish({
        NPM_TOKEN: token,
        PUBLISH_DRY_RUN: "true",
        npm_config_registry: "http://registry.npmjs.org/",
        npm_config_proxy: `http://127.0.0.1:${String(port)}/`,
        npm_config_update_notifier: "false",
      });
      assert.equal(outcome.status, 0, outcome.output);
      const url = "http://registry.npmjs.org/@example%2ftool-linux-x64";
      assert.ok(requests.includes(`GET ${url} none`), requests.join("\n"));
      assert.ok(requests.includes(`GET ${url} Bearer ${token}`), requests.join("\n"));
      assert.ok(requests.every((request) => request.startsWith("GET ")));
    });
  } finally {
    proxy.close();
  }
});
