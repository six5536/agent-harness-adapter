// Gives the cause of a program's failure, for the message of the script that ran the
// program. A script that reads only the exit status or the standard error can't tell why
// a program didn't start, or which signal ended it.

import { catalogue } from "./catalogue.mts";

export const t = catalogue({
  exitStatus: "exit status {{status}}",
  signal: "ended by the signal {{signal}}",
});

// The fields of a result of `spawnSync` that can give the cause.
export interface ProgramResult {
  // The error that stopped the program from starting, or that made Node.js end it.
  error?: Error;
  // The text written by the program to its standard error. It is null or undefined where
  // the script gets no text, such as from a program run with `stdio: "inherit"`.
  stderr?: string | null;
  signal: NodeJS.Signals | null;
  status: number | null;
}

// The cause of a program's failure, from the fields of its result: the message of the
// error, or else the program's standard error, or else the signal that ended the program,
// or else its exit status. The caller checks first that the program failed.
export function failureCause({ error, stderr, signal, status }: ProgramResult): string {
  if (error !== undefined) {
    return error.message;
  }
  const text = stderr?.trim() ?? "";
  if (text !== "") {
    return text;
  }
  return signal === null ? t("exitStatus", { status: String(status) }) : t("signal", { signal });
}
