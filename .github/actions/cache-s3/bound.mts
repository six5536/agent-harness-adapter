// The bound of the size of ci-cache-s3's archives: the project's setting of the bound, and
// the size past which a save deletes an archive rather than write it. The next job then
// builds the cache cold, and its archive gets a new baseline.

import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { t } from "./texts.mts";

// The path of the project's settings of the pack, relative to the root of the repository.
export const settingsPath = ".config/ci-cache-s3/settings.project.json";

// The bound of an archive's size: a multiple of its baseline, or a fixed number of bytes.
// The baseline is the size of the archive made by a save after a cold start.
export type Bound = { multiple: number } | { bytes: number };

// The archive of a cold start contains only what the project needs, so an archive of more
// than twice that size contains mostly what the project no longer needs. No fixed size suits
// every project.
export const defaultBound: Bound = { multiple: 2 };

const units = new Map(
  Object.entries({
    B: 1,
    KB: 1e3,
    MB: 1e6,
    GB: 1e9,
    TB: 1e12,
    KiB: 1024,
    MiB: 1024 ** 2,
    GiB: 1024 ** 3,
    TiB: 1024 ** 4,
  }),
);

// Parses the project's settings of the pack. The settings must be an object whose only key,
// `bound`, is a multiple above 1, such as "3x", or a size, such as "4 GiB". Without `bound`,
// the function returns the default bound. If the settings are malformed, the function
// throws an error that starts with the file's path.
export function parseSettings(text: string, file = settingsPath): { bound: Bound } {
  const fail = (reason: string): never => {
    throw new Error(t("fileError", { file, reason }));
  };
  let settings: unknown;
  try {
    settings = JSON.parse(text);
  } catch (error) {
    return fail(t("notJson", { reason: error instanceof Error ? error.message : String(error) }));
  }
  if (typeof settings !== "object" || settings === null || Array.isArray(settings)) {
    return fail(t("notSettings"));
  }
  const unknown = Object.keys(settings).filter((key) => key !== "bound");
  if (unknown.length > 0) {
    return fail(t("unknownSettings", { names: unknown.join(", ") }));
  }
  const value: unknown = "bound" in settings ? settings.bound : undefined;
  if (value === undefined) {
    return { bound: defaultBound };
  }
  const bound = typeof value === "string" ? value.trim() : "";
  const multiple = /^(?<value>\d+(?:\.\d+)?)x$/u.exec(bound)?.groups?.value;
  if (multiple !== undefined && Number(multiple) > 1) {
    return { bound: { multiple: Number(multiple) } };
  }
  const size = /^(?<value>\d+(?:\.\d+)?) ?(?<unit>[KMGT]i?B|B)$/u.exec(bound)?.groups;
  const unit = units.get(size?.unit ?? "");
  if (size?.value !== undefined && unit !== undefined && Number(size.value) > 0) {
    return { bound: { bytes: Math.round(Number(size.value) * unit) } };
  }
  return fail(t("invalidBound", { value: JSON.stringify(value) }));
}

// The project's bound of the archives, or the default if the project sets none.
export function readBound(workspace: string): Bound {
  const file = join(workspace, settingsPath);
  return existsSync(file) ? parseSettings(readFileSync(file, "utf8")).bound : defaultBound;
}

// The size past which a save deletes the archive rather than write it.
export function limitOf(bound: Bound, baseline: number): number {
  return "multiple" in bound ? Math.floor(baseline * bound.multiple) : bound.bytes;
}

export function describe(bound: Bound, baseline: number): string {
  return "multiple" in bound
    ? t("boundMultiple", { multiple: bound.multiple, baseline })
    : t("boundFixed");
}
