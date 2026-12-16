#!/usr/bin/env node
// Removes one run's temp folder when run.mjs dies before it can: a kill -9, or an
// agent turn cut short. run.mjs starts this with that folder's exact path and keeps
// a pipe open to it. The pipe closing is the news that run.mjs is gone.
//
// It removes that one folder and nothing else. It never looks for folders by name,
// and it never signals a process.
//
//   node sweep.mjs <folder>     stdin: the bench window's process ID, once there is one

import { existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

const work = path.resolve(process.argv[2] ?? "");
// Only ever a folder run.mjs made with mkdtemp, directly inside the temp folder.
if (path.dirname(work) !== path.resolve(tmpdir()) || !/^ucu-typing-bench-\w{6}$/.test(path.basename(work))) {
  console.error("sweep.mjs only removes a typing bench run's own temp folder");
  process.exit(2);
}
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

let told = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (text) => { told += text; });
process.stdin.on("error", () => {});
process.stdin.on("end", async () => {
  // The window runs from inside the folder, and closes by itself when run.mjs goes.
  // Wait for that, so its files are not pulled out from under it. Asking whether a
  // process exists sends it nothing.
  const pid = Number(told.trim().split("\n").at(-1));
  const until = Date.now() + 15000;
  while (Number.isInteger(pid) && pid > 1 && Date.now() < until) {
    try { process.kill(pid, 0); } catch { break; }
    await sleep(200);
  }
  // A step run.mjs had under way can still be writing here. Keep at it until the
  // folder has stayed gone for two looks in a row.
  let gone = 0;
  for (let look = 0; look < 30 && gone < 2; look += 1) {
    if (existsSync(work)) {
      gone = 0;
      try { rmSync(work, { recursive: true, force: true }); } catch { /* look again */ }
    } else gone += 1;
    if (gone < 2) await sleep(500);
  }
  process.exit(existsSync(work) ? 1 : 0);
});
