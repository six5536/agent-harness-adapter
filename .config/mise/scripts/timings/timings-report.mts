// Prints how the time of each task has changed on this machine, from the history recorded
// by task-times.mts: for each entry, such as test or release:check, and for each of its
// tasks, the number of runs, the median of the last passed runs, the time of the last run,
// and the change of the last run from the median. It gives no warning about a slower run,
// because such a warning would often be wrong while several agents share the machine. A
// task that skips its own work, such as a pack's tests, counts as a fast run, because mise
// can't tell the two apart.
//
// Usage: timings-report.mts
//
// The script exits with 0 when it has printed the report, 1 when it can't read the
// history, and 2 for a wrong argument.

import process from "node:process";
import { parseArgs } from "node:util";
import { catalogue } from "../lib/catalogue.mts";
import {
  historyPath,
  readHistory,
  type RecordedRun,
  type TaskTime,
  thisMachine,
} from "./task-times.mts";

export const t = catalogue({
  usage: "usage: timings-report.mts",
  failed: "timings-report: {{reason}}",
  noTimes: "No times are recorded for this machine. Each run of the tests records its times.",
  machine: "Machine: {{platform}} {{arch}}, CPU {{cpu}}, {{cpus}} CPUs, {{memory}} GiB",
  history: "History: {{path}}, since {{since}}",
  broken: "Lines of the history that aren't the record of a run: {{count}}",
  name: "Run or task",
  runs: "Runs",
  median: "Median",
  last: "Last",
  change: "Change",
  milliseconds: "{{value}} ms",
  seconds: "{{value}} s",
  percent: "{{value}}%",
  notPassed: "{{time}} ({{status}})",
  none: "-",
});

// The largest number of passed runs from which the median is computed.
const MEDIAN_RUNS = 20;

// A run of an entry or of a task.
interface Timed {
  status: string;
  duration_ms: number;
}

export interface Trend {
  runs: number;
  // The median time of the last passed runs, or undefined where no run passed.
  median?: number;
  last: Timed;
}

export interface EntryTrend {
  entry: string;
  trend: Trend;
  tasks: { name: string; trend: Trend }[];
}

function median(values: number[]): number | undefined {
  if (values.length === 0) return undefined;
  const sorted = values.toSorted((a, b) => a - b);
  const middle = (sorted.length - 1) / 2;
  return (sorted[Math.floor(middle)] + sorted[Math.ceil(middle)]) / 2;
}

// The trend of the runs `runs`, oldest first, or undefined for no runs.
function trendOf(runs: Timed[]): Trend | undefined {
  const last = runs.at(-1);
  if (last === undefined) return undefined;
  const passed = runs.filter((run) => run.status === "passed").slice(-MEDIAN_RUNS);
  const middle = median(passed.map((run) => run.duration_ms));
  return { runs: runs.length, last, ...(middle === undefined ? {} : { median: middle }) };
}

function byName(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

// The time by which the report sorts a task.
function usual({ median: middle, last }: Trend): number {
  return middle ?? last.duration_ms;
}

// Whether mise ran the task. mise reports 0 ms for a task that it skipped, and no time for a
// task that it never started.
function ran(task: TaskTime): task is TaskTime & Timed {
  return task.status !== "skipped" && task.duration_ms !== null;
}

// The trend of each entry, in the order of the names, and of each of its tasks, the slowest
// first. A run counts for a task only where mise ran the task.
export function trends(history: RecordedRun[]): EntryTrend[] {
  const entries: EntryTrend[] = [];
  for (const [entry, runs] of Map.groupBy(history, (run) => run.entry)) {
    const trend = trendOf(runs);
    if (trend === undefined) continue;
    const times = runs.flatMap((run) => run.tasks).filter((task) => ran(task));
    const tasks = [...Map.groupBy(times, (task) => task.name)]
      .map(([name, own]) => ({ name, trend: trendOf(own) }))
      .filter((task): task is { name: string; trend: Trend } => task.trend !== undefined)
      .toSorted((a, b) => usual(b.trend) - usual(a.trend) || byName(a.name, b.name));
    entries.push({ entry, trend, tasks });
  }
  return entries.toSorted((a, b) => byName(a.entry, b.entry));
}

function time(ms: number): string {
  return ms < 1000
    ? t("milliseconds", { value: Math.round(ms) })
    : t("seconds", { value: (ms / 1000).toFixed(1) });
}

function change({ median: middle, last }: Trend): string {
  if (middle === undefined || middle === 0) return t("none");
  const percent = Math.round((last.duration_ms / middle - 1) * 100);
  return t("percent", { value: percent > 0 ? `+${String(percent)}` : percent });
}

function row(name: string, trend: Trend): string[] {
  const last = time(trend.last.duration_ms);
  return [
    name,
    String(trend.runs),
    trend.median === undefined ? t("none") : time(trend.median),
    trend.last.status === "passed"
      ? last
      : t("notPassed", { time: last, status: trend.last.status }),
    change(trend),
  ];
}

// The rows as lines, with the first column aligned to the left and the others to the right.
function table(rows: string[][]): string[] {
  const widths = (rows[0] ?? []).map((_, column) =>
    Math.max(...rows.map((cells) => cells[column]?.length ?? 0)),
  );
  return rows.map((cells) =>
    cells
      .map((cell, column) =>
        column === 0 ? cell.padEnd(widths[column] ?? 0) : cell.padStart(widths[column] ?? 0),
      )
      .join("  "),
  );
}

// The lines of the table of the trends.
export function trendTable(entries: EntryTrend[]): string[] {
  return table([
    [t("name"), t("runs"), t("median"), t("last"), t("change")],
    ...entries.flatMap(({ entry, trend, tasks }) => [
      row(entry, trend),
      ...tasks.map((task) => row(`  ${task.name}`, task.trend)),
    ]),
  ]);
}

function report(env: NodeJS.ProcessEnv): string[] {
  const path = historyPath(env);
  const { runs, broken } = readHistory(path);
  const first = runs.at(0);
  const faults = broken === 0 ? [] : [t("broken", { count: broken })];
  if (first === undefined) return [t("noTimes"), ...faults];
  const { memory_gib: memory, ...machine } = thisMachine();
  return [
    t("machine", { ...machine, memory }),
    t("history", { path, since: first.started_at.slice(0, 10) }),
    ...faults,
    "",
    ...trendTable(trends(runs)),
  ];
}

export function main(args: string[], env: NodeJS.ProcessEnv): number {
  let help: boolean | undefined;
  try {
    ({ help } = parseArgs({
      args,
      strict: true,
      options: { help: { type: "boolean", short: "h" } },
    }).values);
  } catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    console.error(`${t("failed", { reason })}\n${t("usage")}`);
    return 2;
  }
  if (help === true) {
    console.log(t("usage"));
    return 0;
  }
  try {
    console.log(report(env).join("\n"));
    return 0;
  } catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    console.error(t("failed", { reason }));
    return 1;
  }
}

if (import.meta.main) {
  process.exitCode = main(process.argv.slice(2), process.env);
}
