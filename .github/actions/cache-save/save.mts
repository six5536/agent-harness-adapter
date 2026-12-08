// Runs the action cache-save. It saves each cache whose paths changed since
// cache-restore, or whose archive cache-restore couldn't use, and stops sccache, which
// prints its statistics. A failure only warns, because the job's work is done, and a
// later step, such as the upload of an artifact, still has to run.

import { homedir } from "node:os";
import process from "node:process";
import { runnerContext, save } from "../cache-s3/cache-s3.mts";

try {
  await save(runnerContext(process.env, homedir()));
} catch (error) {
  console.log(`::warning::${error instanceof Error ? error.message : String(error)}`);
}
