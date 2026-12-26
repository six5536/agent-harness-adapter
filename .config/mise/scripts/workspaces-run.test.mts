// Tests workspaces-run.mts in temporary projects: its search of the workspace's
// packages, and its runs of npm in a workspace with packages, without one, and with a
// package whose script fails.

import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { testEnv } from "./lib/test-env.mts";
import { main, workspaceGlobs, workspacePackages } from "./workspaces-run.mts";

// Runs `body` with the folder of a temporary project that contains the root manifest
// `manifest`, where it is given, and the package manifests `packages`, by their folders,
// and with the environment of a test.
function withProject(
  manifest: Record<string, unknown> | undefined,
  packages: Record<string, Record<string, unknown>>,
  body: (root: string, env: NodeJS.ProcessEnv) => void,
): void {
  const scratch = mkdtempSync(join(tmpdir(), "workspaces-run-"));
  const root = join(scratch, "project");
  try {
    mkdirSync(root);
    if (manifest !== undefined) {
      writeFileSync(join(root, "package.json"), JSON.stringify(manifest));
    }
    for (const [folder, contents] of Object.entries(packages)) {
      mkdirSync(join(root, folder), { recursive: true });
      writeFileSync(join(root, folder, "package.json"), JSON.stringify(contents));
    }
    body(root, testEnv(scratch));
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

// A package whose script `script` writes the value of TEST_TIER to the file `out` in
// the package's folder.
function writer(name: string, script: string): Record<string, unknown> {
  return {
    name,
    private: true,
    scripts: {
      [script]: "node -e \"require('fs').writeFileSync('out', process.env.TEST_TIER ?? '')\"",
    },
  };
}

test("the packages are the folders that the patterns match and that contain a package.json", () => {
  withProject(
    { name: "root", workspaces: ["apps/*", "libs/one", "missing/*"] },
    { "apps/web": { name: "web" }, "apps/docs": { name: "docs" }, "libs/one": { name: "one" } },
    (root) => {
      mkdirSync(join(root, "apps", "empty"));
      mkdirSync(join(root, "apps", "node_modules"), { recursive: true });
      writeFileSync(join(root, "apps", "node_modules", "package.json"), "{}");
      assert.deepEqual(workspacePackages(root), ["apps/docs", "apps/web", "libs/one"]);
    },
  );
});

test("a pattern that starts with ! leaves out the folders that it matches", () => {
  withProject(
    { name: "root", workspaces: ["apps/*", "!apps/old"] },
    { "apps/web": { name: "web" }, "apps/old": { name: "old" } },
    (root) => {
      assert.deepEqual(workspacePackages(root), ["apps/web"]);
    },
  );
  withProject(
    { name: "root", workspaces: ["apps/*", "!apps/old"] },
    { "apps/old": {} },
    (root, env) => {
      assert.equal(main(["build"], root, env), 0);
    },
  );
  withProject({ name: "root", workspaces: ["!apps/web", "apps/*"] }, { "apps/web": {} }, (root) => {
    assert.deepEqual(workspacePackages(root), []);
  });
});

test("a negation that a later positive pattern falls within no longer applies, as in npm", () => {
  assert.deepEqual(workspaceGlobs(["apps/*", "!apps/*", "apps/web"]), {
    include: ["apps/*", "apps/web"],
    exclude: [],
  });
  assert.deepEqual(workspaceGlobs(["!!apps/web", "./libs/*", "!/libs/old"]), {
    include: ["apps/web", "libs/*"],
    exclude: ["libs/old"],
  });
});

// sokf-tests: six5536/project-core:#tasks-12_ac-4
test("without a root package.json, a workspaces field, or a package, the script runs nothing and passes", () => {
  withProject(undefined, {}, (root, env) => {
    assert.deepEqual(workspacePackages(root), []);
    assert.equal(main(["build"], root, env), 0);
  });
  withProject({ name: "root" }, {}, (root, env) => {
    assert.equal(main(["build"], root, env), 0);
  });
  withProject({ name: "root", workspaces: ["apps/*"] }, {}, (root, env) => {
    mkdirSync(join(root, "apps", "web"), { recursive: true });
    assert.equal(main(["build"], root, env), 0);
  });
});

test("the list packages of an object in the workspaces field gives the patterns, as npm reads it", () => {
  withProject(
    { name: "root", workspaces: { packages: ["./apps/*", "/libs/one"] } },
    { "apps/web": { name: "web" }, "libs/one": { name: "one" } },
    (root) => {
      assert.deepEqual(workspacePackages(root), ["apps/web", "libs/one"]);
    },
  );
});

test("a workspaces field that isn't a list of strings fails with a message", () => {
  for (const workspaces of ["apps/*", { packages: "apps/*" }, [1]]) {
    withProject({ name: "root", workspaces }, {}, (root, env) => {
      assert.throws(() => workspacePackages(root), /must be a list of paths and patterns/u);
      assert.equal(main(["build"], root, env), 1);
    });
  }
});

// sokf-tests: six5536/project-core:#tasks-12_ac-1
// sokf-tests: six5536/project-core:#tasks-12_ac-2
// sokf-tests: six5536/project-core:#tasks-12_ac-3
test("the script runs the npm script in each package that has it, with the environment", () => {
  withProject(
    { name: "root", private: true, workspaces: ["apps/*"] },
    { "apps/web": writer("web", "build"), "apps/docs": writer("docs", "lint") },
    (root, env) => {
      assert.equal(main(["build"], root, { ...env, TEST_TIER: "slow" }), 0);
      assert.equal(readFileSync(join(root, "apps", "web", "out"), "utf8"), "slow");
      assert.throws(() => readFileSync(join(root, "apps", "docs", "out")), { code: "ENOENT" });
    },
  );
});

// sokf-tests: six5536/project-core:#tasks-12_ac-7
test("the script runs a script whose name has a colon, such as lint:fix", () => {
  withProject(
    { name: "root", private: true, workspaces: ["apps/*"] },
    { "apps/web": writer("web", "lint:fix") },
    (root, env) => {
      assert.equal(main(["lint:fix"], root, env), 0);
      assert.equal(readFileSync(join(root, "apps", "web", "out"), "utf8"), "");
    },
  );
});

// sokf-tests: six5536/project-core:#tasks-12_ac-5
test("a package's script that fails fails the script", () => {
  withProject(
    { name: "root", private: true, workspaces: ["apps/web"] },
    { "apps/web": { name: "web", private: true, scripts: { typecheck: "exit 3" } } },
    (root, env) => {
      assert.notEqual(main(["typecheck"], root, env), 0);
    },
  );
});

test("the script takes exactly one name of an npm script", () => {
  assert.equal(main([]), 2);
  assert.equal(main(["build", "extra"]), 2);
  assert.equal(main(["--workspaces"]), 2);
  assert.equal(main(["--help"]), 0);
});
