// The message catalogue of the actions cache-restore and cache-save: what each cache's
// restore and save did or couldn't do, and the faults of the project's settings. The module
// that logs a message writes GitHub's command, such as `::warning::`, before it.

import { catalogue } from "../../../.config/mise/scripts/lib/catalogue.mts";

export const t = catalogue({
  // The project's list of caches and its settings.
  fileError: "{{file}}: {{reason}}",
  notJson: "the file isn't valid JSON: {{reason}}",
  notCaches: "the file must contain a list of caches",
  notCache: "cache {{number}} must be an object with name and paths",
  keyFiles:
    "cache {{number}} has keyFiles, which the pack no longer reads. Remove keyFiles. The pack keeps one archive of each cache, and writes the archive again when the cache has changed.",
  invalidName:
    "cache {{number}} must have a name that starts with a lowercase letter or a digit, and contains only lowercase letters, digits, dots, and hyphens",
  reservedName:
    "cache {{number}} has the name {{name}}, which is reserved for the pack's own caches",
  repeatedName: "cache {{number}} has the name {{name}}, which an earlier cache already has",
  noPaths: "cache {{number}}, {{name}}, must have paths, a list of at least one path",
  invalidPath:
    "cache {{number}}, {{name}}, has the invalid path {{path}}. Give the path of a file or a folder inside the home folder or the repository. The path can't start with -, and can't contain an empty part, a . part, or a .. part.",
  mixedPaths:
    "cache {{number}}, {{name}}, has paths from both the home folder and the repository. Split it into two caches.",
  notSettings: "the file must contain an object of settings",
  unknownSettings:
    "the file has {{names}}, which the pack doesn't read. The only setting is bound.",
  invalidBound:
    'bound is {{value}}, but it must be a multiple of the baseline greater than 1, such as "3x", or a size, such as "4 GiB" or "800 MB"',

  // The runner and the store.
  invalidRunner:
    "GITHUB_REPOSITORY must be the name of a repository, and RUNNER_OS and RUNNER_ARCH must identify a platform",
  invalidState: "{{file}} doesn't contain the state of the restore",
  emptySetting: "ci-cache-s3 uses no store, because {{name}} is empty",
  emptySettings: "ci-cache-s3 uses no store, because {{names}} are empty",
  bucketUnreadable:
    "ci-cache-s3 uses no store, because the bucket {{bucket}} can't be read: {{reason}}",

  // The restore of a cache.
  missed: "ci-cache-s3: the store has no archive of the cache {{name}} at {{key}}",
  restored: "ci-cache-s3: restored the cache {{name}} from {{key}}",
  noRead: "ci-cache-s3: couldn't read the archive of the cache {{name}} at {{key}}: {{reason}}",
  noExtract:
    "ci-cache-s3: couldn't extract the archive of the cache {{name}} at {{key}}: {{reason}}",
  noRestore: "ci-cache-s3: couldn't restore the cache {{name}} from {{key}}: {{reason}}",

  // sccache.
  sccacheMissing:
    "ci-cache-s3 builds without sccache, because mise doesn't provide it. To use sccache, pin it in the mise files.",
  sccacheLineBreak: "ci-cache-s3 builds without sccache, because a setting contains a line break",
  sccacheNotStarted:
    "ci-cache-s3 builds without sccache, because its server didn't start: {{reason}}",
  sccacheOn: "ci-cache-s3: sccache caches the build under {{prefix}}",
  sccacheNotStopped: "ci-cache-s3: sccache --stop-server failed: {{reason}}",

  // The save of a cache.
  saveFailed: "ci-cache-s3: couldn't save the cache {{name}}: {{reason}}",
  notSavedUnread:
    "ci-cache-s3: didn't save the cache {{name}}, because the restore of its archive at {{key}} failed, and the archive might contain what other branches installed",
  notSavedPlatform:
    "ci-cache-s3: didn't save the cache {{name}}, because no full run of CI has shown that the restore of an archive on {{platform}} recreates junctions and broken links exactly. The next job builds the cache cold.",
  nothingToSave: "ci-cache-s3: the cache {{name}} has nothing to save",
  unchanged:
    "ci-cache-s3: didn't save the cache {{name}} at {{key}}, because the cache hasn't changed since the restore",
  changed: "ci-cache-s3: the cache {{name}} has changed since the restore, first at {{path}}",
  notArchived:
    "ci-cache-s3: didn't save the cache {{name}}, because its paths couldn't be archived exactly: {{reason}}",
  savedElsewhere:
    "ci-cache-s3: didn't save the cache {{name}}, because another job has saved it at {{key}} since the restore",
  saved:
    "ci-cache-s3: saved the cache {{name}} at {{key}}. The archive has {{size}} bytes, and its baseline is {{baseline}} bytes.",
  uploadRepeated:
    "ci-cache-s3: couldn't write the archive of the cache {{name}} at {{key}}, and will try again in {{seconds}} s: {{reason}}",
  noWrite: "ci-cache-s3: couldn't write the archive of the cache {{name}} at {{key}}: {{reason}}",
  notSavedPastBound:
    "ci-cache-s3: didn't save the cache {{name}}, because its archive would have {{size}} bytes, more than its bound of {{limit}} bytes, which is {{bound}}",
  boundMultiple: "{{multiple}} times its baseline of {{baseline}} bytes",
  boundFixed: "the size set by the project",
  deletedBroken:
    "ci-cache-s3: deleted the archive of the cache {{name}} at {{key}} and its baseline, because the restore couldn't extract the archive, and none of the cache's paths existed at the end of the job",
  deletedPastBound:
    "ci-cache-s3: deleted the archive of the cache {{name}} at {{key}} and its baseline, because the new archive would have {{size}} bytes, more than its bound of {{limit}} bytes, which is {{bound}}. The next job builds the cache cold and sets a new baseline.",
  noDelete: "ci-cache-s3: couldn't delete the archive of the cache {{name}} at {{key}}: {{reason}}",

  // Why an archive couldn't be written or extracted.
  commandFailed: "{{command}}: {{reason}}",
  notAscii:
    "the name of {{path}} contains characters outside printable ASCII, which bsdtar can't read from its list",
  linkKindsFailed: "PowerShell couldn't determine the kinds of the links: {{reason}}",
  linkKindsUnreadable:
    "PowerShell gave an unexpected answer for the kinds of the links: {{output}}",
  unknownLinkKind: "{{path}} is a link of the unknown kind {{kind}}",
  linksNotJson: "{{file}} isn't valid JSON: {{reason}}",
  linksInvalid: "{{file}} doesn't contain a list of links",
  linksNotMade: "these links couldn't be made: {{reasons}}",
  linkNotMade: "{{path}}: {{reason}}",
});
