// Tests how github-publish.mts chooses the builds and the assets of a release, and how it
// reports a program that fails. Run it with `node --test` on this file.

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import process from "node:process";
import { test } from "node:test";
import { buildFolders, copyAssets, releaseAssets, t } from "./github-publish.mts";
import { failureCause } from "./lib/failure-cause.mts";
import { testEnv } from "./lib/test-env.mts";

function folder(files: Record<string, string>): string {
  const root = mkdtempSync(join(tmpdir(), "github-publish-"));
  for (const [name, text] of Object.entries(files)) {
    writeFileSync(join(root, name), text);
  }
  return root;
}

test("each file of the assets joins the release, a link to a file too, without a hidden one", () => {
  const root = folder({ "schema.json": "{}", "b.txt": "b", ".gitkeep": "" });
  try {
    // Windows makes a link only with a privilege that a runner might lack.
    const linked = process.platform !== "win32";
    if (linked) {
      symlinkSync(join(root, "b.txt"), join(root, "c.txt"));
    }
    assert.deepEqual(releaseAssets(root), [
      join(root, "b.txt"),
      ...(linked ? [join(root, "c.txt")] : []),
      join(root, "schema.json"),
    ]);
  } finally {
    rmSync(root, { force: true, recursive: true });
  }
});

test("a release without assets attaches none", () => {
  const root = folder({});
  try {
    assert.deepEqual(releaseAssets(join(root, "assets")), []);
  } finally {
    rmSync(root, { force: true, recursive: true });
  }
});

test("a folder in the assets, a file in their place, and a name of the release's own fail", () => {
  const root = folder({ "notes.md": "notes" });
  try {
    assert.throws(() => releaseAssets(root), {
      message: t("badName", { path: join(root, "notes.md") }),
    });
    rmSync(join(root, "notes.md"));
    writeFileSync(join(root, "a#b.txt"), "");
    assert.throws(() => releaseAssets(root), {
      message: t("badName", { path: join(root, "a#b.txt") }),
    });
    rmSync(join(root, "a#b.txt"));
    for (const name of ["-schema.json", "my schema.json", "Notes.md"]) {
      writeFileSync(join(root, name), "");
      assert.throws(() => releaseAssets(root), {
        message: t("badName", { path: join(root, name) }),
      });
      rmSync(join(root, name));
    }
    mkdirSync(join(root, "schemas"));
    assert.throws(() => releaseAssets(root), {
      message: t("notAFile", { path: join(root, "schemas"), folder: root }),
    });
    writeFileSync(join(root, "file"), "");
    assert.throws(() => releaseAssets(join(root, "file")), {
      message: t("notAFolder", { path: join(root, "file") }),
    });
  } finally {
    rmSync(root, { force: true, recursive: true });
  }
});

test("an asset with the name of an archive fails, and the others are copied", () => {
  const root = folder({ "schema.json": "{}", "tool-1.0.0-linux-x64.tar.gz": "asset" });
  const out = folder({ "tool-1.0.0-linux-x64.tar.gz": "archive" });
  try {
    copyAssets([join(root, "schema.json")], out);
    assert.equal(readFileSync(join(out, "schema.json"), "utf8"), "{}");
    assert.throws(
      () => {
        copyAssets([join(root, "tool-1.0.0-linux-x64.tar.gz")], out);
      },
      {
        message: t("nameTaken", { path: join(root, "tool-1.0.0-linux-x64.tar.gz") }),
      },
    );
    assert.equal(readFileSync(join(out, "tool-1.0.0-linux-x64.tar.gz"), "utf8"), "archive");
    writeFileSync(join(root, "TOOL-1.0.0-linux-x64.tar.gz"), "asset");
    assert.throws(
      () => {
        copyAssets([join(root, "TOOL-1.0.0-linux-x64.tar.gz")], out);
      },
      {
        message: t("nameTaken", { path: join(root, "TOOL-1.0.0-linux-x64.tar.gz") }),
      },
    );
  } finally {
    rmSync(root, { force: true, recursive: true });
    rmSync(out, { force: true, recursive: true });
  }
});

test("each folder named after a platform is a build, and any other folder is left out", () => {
  const root = folder({ "example.node": "a file" });
  // The platforms that rust-cli-npm builds, and others that a project can build itself.
  const packBuilds = ["darwin-arm64", "darwin-x64", "linux-arm64", "linux-x64", "win32-x64"];
  const ownBuilds = ["darwin-universal", "freebsd-x64", "linux-arm-musleabi", "linux-x64-musl"];
  const builds = [...packBuilds, ...ownBuilds];
  const others = ["linux", "linux-packages", "linux-x64-node", "node-linux-x64", "wheels"];
  try {
    for (const name of [...builds, ...others, ".hidden", "assets", "share"]) {
      mkdirSync(join(root, name));
    }
    assert.deepEqual(buildFolders(root), { builds: builds.toSorted(), others });
    assert.deepEqual(buildFolders(join(root, "missing")), { builds: [], others: [] });
  } finally {
    rmSync(root, { force: true, recursive: true });
  }
});

interface Published {
  status: number | null;
  stdout: string;
  stderr: string;
  // What the programs wrote to the file `log` of the project.
  log: string;
}

// Runs publish:github for the tag `tag`, as a dry run unless `dryRun` is false, in a scratch
// project with the files `builds` in dist/. The PATH contains only the shell scripts in
// `programs`, which maps the name of each to its lines, so any other program is missing.
function publish(
  programs: Record<string, string>,
  builds: readonly string[],
  { tag = "v1.2.3", dryRun = true } = {},
): Published {
  const root = folder({ log: "" });
  try {
    const bin = join(root, "bin");
    mkdirSync(bin);
    for (const [name, lines] of Object.entries(programs)) {
      writeFileSync(join(bin, name), `#!/bin/sh\n${lines}\n`, { mode: 0o755 });
    }
    for (const file of builds) {
      mkdirSync(join(root, "dist", dirname(file)), { recursive: true });
      writeFileSync(join(root, "dist", file), "the build");
    }
    const script = join(import.meta.dirname, "github-publish.mts");
    const { status, stdout, stderr } = spawnSync(process.execPath, [script], {
      cwd: root,
      encoding: "utf8",
      env: { ...testEnv(root), PATH: bin, GITHUB_REF_NAME: tag, PUBLISH_DRY_RUN: String(dryRun) },
    });
    return { status, stdout, stderr, log: readFileSync(join(root, "log"), "utf8") };
  } finally {
    rmSync(root, { force: true, recursive: true });
  }
}

const skip = process.platform === "win32" ? "Windows can't run the stand-ins" : false;

test("a folder of another artefact joins neither the archives nor the checksums", { skip }, () => {
  const programs = {
    chmod: "",
    git: "",
    node: "echo notes",
    // Each packer writes an empty archive to the path in its second argument.
    tar: ': > "$2"',
    zip: ': > "$2"',
    // It runs in dist/.out, two folders below the project.
    sha256sum: 'echo "$@" > ../../log',
  };
  const wheel = "wheels/example-1.2.3-py3-none-any.whl";
  const result = publish(programs, ["linux-x64/tool", "win32-x64/tool.exe", wheel]);
  assert.equal(result.stderr, "");
  assert.equal(result.log, "tool-1.2.3-linux-x64.tar.gz tool-1.2.3-win32-x64.zip\n");
  const messages = [
    t("leftOut", { path: join("dist", "wheels") }),
    t("files", { tag: "v1.2.3", count: 3 }),
  ];
  assert.equal(result.stdout, messages.map((message) => `${t("line", { message })}\n`).join(""));
  assert.equal(result.status, 0);
});

test(
  "a program that is missing or ends on a signal fails the release with the cause",
  { skip },
  () => {
    const zip = `zip -qr ${join("..", ".out", "tool-1.2.3-win32-x64.zip")} tool-1.2.3-win32-x64`;
    const failures: [Record<string, string>, string][] = [
      [{ chmod: "" }, "spawnSync zip ENOENT"],
      [{ chmod: "", zip: "kill -KILL $$" }, failureCause({ signal: "SIGKILL", status: null })],
    ];
    for (const [programs, reason] of failures) {
      const result = publish(programs, ["win32-x64/tool.exe"]);
      const message = t("commandFailed", { command: zip, reason });
      assert.equal(result.stderr, `${t("line", { message })}\n`);
      assert.equal(result.status, 1);
    }
  },
);

test(
  "a release below a higher release isn't the latest one on GitHub, with a message",
  { skip },
  () => {
    // git lists the tags, and gh finds no release and records the arguments of the others.
    const programs = {
      git: "printf '%s\\n' v1.2.3 v1.3.0 v2.0.0-rc.1",
      node: "echo notes",
      gh: '[ "$2" = view ] && exit 1\necho "$@" >> log',
    };
    const notes = join("dist", ".out", "notes.md");
    for (const [tag, option] of [
      ["v1.2.3", " --latest=false"],
      ["v1.3.0", ""],
      ["v1.2.4-rc.1", " --prerelease"],
    ] as const) {
      const messages = [
        t("files", { tag, count: 0 }),
        ...(tag === "v1.2.3" ? [t("olderLine", { tag, higher: "v1.3.0" })] : []),
      ];
      const output = messages.map((message) => `${t("line", { message })}\n`).join("");
      const result = publish(programs, [], { tag, dryRun: false });
      assert.equal(result.stderr, "");
      assert.equal(result.stdout, output);
      assert.equal(
        result.log,
        `release create ${tag} --title ${tag} --notes-file ${notes}${option}\n`,
      );
      const dry = publish(programs, [], { tag });
      assert.equal(dry.stdout, output);
      assert.equal(dry.log, "");
    }
  },
);
