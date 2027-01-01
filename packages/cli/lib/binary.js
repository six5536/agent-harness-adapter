"use strict";

// Maps the host platform to its prebuilt binary package. The package names come
// from the package.json of this package, so this file contains no project's name.
// The functions of this file take their inputs as parameters, so the tests run
// without the platform packages.

const manifest = require("../package.json");

/**
 * Returns a function that gives the message of a key, with each placeholder replaced by its
 * value. `catalogue` is a copy of project-core's function of the same name, because npm
 * installs the launcher without project-core's files.
 */
function catalogue(texts) {
  return (key, values = {}) =>
    texts[key].replaceAll(/\{\{(.+?)\}\}/g, (_, name) => String(values[name]));
}

/** The messages of the launcher. */
const t = catalogue({
  noStart: "failed to run {{command}}: {{reason}}",
  noPlatform:
    "There is no prebuilt {{command}} binary for {{platform}}.\n{{command}} has prebuilt binaries for {{supported}}.\nInstall from source instead: {{install}}",
  noPackage:
    'The {{command}} platform package "{{package}}" is not installed.\nnpm most likely skipped the optional dependencies when it installed {{command}}.\nReinstall {{command}} without --no-optional, or build from source: {{install}}',
  unknownRepository:
    "{{install}}\nReplace {{placeholder}} with the address of the git repository of {{command}}.",
});

const PLATFORM_SUFFIX = /-(linux|darwin|win32)-(x64|arm64)$/u;

/** Maps "<platform> <arch>" to the name of the package that contains its binary. */
function packagesFrom(optionalDependencies) {
  const packages = {};
  for (const name of Object.keys(optionalDependencies ?? {})) {
    const match = PLATFORM_SUFFIX.exec(name);
    if (match) {
      packages[`${match[1]} ${match[2]}`] = name;
    }
  }
  return packages;
}

/** Returns the name of the installed command, the first key of `bin`. */
function commandName(bin = manifest.bin) {
  return Object.keys(bin)[0];
}

function selectPackage(platform, arch, packages = packagesFrom(manifest.optionalDependencies)) {
  return packages[`${platform} ${arch}`] ?? null;
}

function binaryName(platform, command = commandName()) {
  return platform === "win32" ? `${command}.exe` : command;
}

const GITHUB_URL = /^(?:[a-z+]+:\/\/)?(?:\w+@)?github\.com[/:]([\w.-]+\/[\w.-]+)/u;
const GITHUB_SHORT = /^(?:github:)?([\w.-]+\/[\w.-]+)(?:#.*)?$/u;

/**
 * Returns the `https` URL of the git repository in the `repository` field of a package.json,
 * or null where the function can't derive one from the field. npm accepts forms that cargo
 * rejects, such as `git+https://…` and `owner/name`. An SSH address on GitHub becomes an
 * `https` URL too, because GitHub refuses SSH to a user without a key, even for a public
 * repository.
 */
function repositoryUrl(repository) {
  const address = String(repository?.url ?? repository);
  const github = GITHUB_URL.exec(address) ?? GITHUB_SHORT.exec(address);
  if (github) {
    return `https://github.com/${github[1]}`;
  }
  return /^(?:git\+)?(https:\/\/[^#]+)/u.exec(address)?.[1] ?? null;
}

/**
 * Returns the cargo command that builds the installed version from the project's repository.
 * Where `repositoryUrl` returns null, the cargo command contains a placeholder, and a second
 * line asks the user to replace it.
 * With `--locked`, cargo uses the dependencies in the project's `Cargo.lock`, as the build of
 * the release does.
 * The function uses `command`, the name of the installed command, as the crate's name. If the
 * crate has a different name, cargo finds no such crate in the repository and installs nothing.
 * The cargo command doesn't install from crates.io, because a crate of the same name there can
 * be another project's.
 */
function sourceInstall(command, { repository, version } = manifest) {
  const url = repositoryUrl(repository);
  const placeholder = "REPOSITORY";
  const install = `cargo install --locked --git ${url ?? placeholder} --tag v${version} ${command}`;
  return url ? install : t("unknownRepository", { install, placeholder, command });
}

/**
 * Returns the path of the binary for a platform. Each error tells the user what
 * to do. `requireResolve` defaults to Node's own `require.resolve`.
 */
function resolveBinary(
  platform,
  arch,
  requireResolve = require.resolve,
  packages = packagesFrom(manifest.optionalDependencies),
  command = commandName(),
  source = manifest,
) {
  const pkg = selectPackage(platform, arch, packages);
  if (!pkg) {
    const supported = Object.keys(packages)
      .map((key) => key.replace(" ", "-"))
      .join(", ");
    const install = sourceInstall(command, source);
    throw new Error(
      t("noPlatform", { command, platform: `${platform}-${arch}`, supported, install }),
    );
  }
  try {
    return requireResolve(`${pkg}/bin/${binaryName(platform, command)}`);
  } catch {
    const install = sourceInstall(command, source);
    throw new Error(t("noPackage", { command, package: pkg, install }));
  }
}

/**
 * Returns this process's exit code for the `status` and the `signal` of a child
 * process that has ended. If a signal ended the child process, the code is 128
 * plus the signal's number, as shells report it.
 */
function exitCode(result, signals = require("node:os").constants.signals) {
  if (result.signal) {
    const signum = signals[result.signal];
    if (signum) {
      return 128 + signum;
    }
  }
  return result.status ?? 1;
}

module.exports = {
  t,
  packagesFrom,
  commandName,
  selectPackage,
  binaryName,
  sourceInstall,
  resolveBinary,
  exitCode,
};
