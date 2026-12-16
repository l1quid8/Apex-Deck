#!/usr/bin/env node
// Runs the whole bench and writes one report file. Local only.
//   node matrix.mjs [--trials 10] [--out results/local.json]
// Hosts run one after another so two windows never fight for the front.
// Each cell closes its own window; a sweep at the end clears anything a crashed
// cell left behind (stray process or throwaway profile).

import { execFile } from "node:child_process";
import { mkdirSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import path from "node:path";

const root = path.dirname(fileURLToPath(import.meta.url));
const argv = process.argv.slice(2);
const opt = (name, fallback) => {
  const i = argv.indexOf(`--${name}`);
  return i >= 0 && argv[i + 1] && !argv[i + 1].startsWith("--") ? argv[i + 1] : fallback;
};
const trials = Number(opt("trials", "10"));
const out = path.resolve(root, opt("out", "results/local.json"));
const hosts = opt("hosts", "brave,electron").split(",");
const fields = opt("fields", "native,react,search").split(",");
const methods = opt("methods", "axwrite,axfocus,keystroke").split(",");

// Kill any bench window and delete its throwaway profile. Idempotent.
function sweep() {
  for (const pattern of ["ucu-bench-brave-", "ucu-bench-profile-"]) {
    execFile("/usr/bin/pkill", ["-f", path.join(tmpdir(), pattern)], () => {});
  }
  execFile("/usr/bin/pkill", ["-f", path.join(root, "electron/main.mjs")], () => {});
  let names = [];
  try { names = readdirSync(tmpdir()); } catch { names = []; }
  for (const name of names) {
    if (name.startsWith("ucu-bench-brave-") || name.startsWith("ucu-bench-profile-")) {
      rmSync(path.join(tmpdir(), name), { recursive: true, force: true });
    }
  }
}

function run(host, method, field) {
  return new Promise((resolve) => {
    execFile(process.execPath, [path.join(root, "run.mjs"), "--host", host, "--method", method, "--field", field, "--trials", String(trials)], { timeout: trials * 12000 + 60000 }, (error, stdout) => {
      const line = stdout.split("\n").reverse().find((l) => l.startsWith("{\"at\""));
      let report = null;
      try { report = line ? JSON.parse(line) : null; } catch { report = null; }
      resolve(report ?? { host, method, field, error: String(error?.message ?? "no report"), stdout: stdout.slice(-400) });
    });
  });
}

let finished = false;
for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => {
    if (finished) return;
    finished = true;
    sweep();
    process.exit(1);
  });
}

const cells = [];
try {
  for (const host of hosts) {
    for (const method of methods) {
      for (const field of fields) {
        const report = await run(host, method, field);
        const cell = {
          host, method, field,
          passed: report.passed ?? 0,
          trials: report.trials ?? trials,
          medianMs: report.medianMs ?? null,
          reasons: [...new Set((report.rows ?? []).flatMap((r) => r.reasons))],
        };
        if (report.error) cell.error = report.error;
        cells.push(cell);
        console.log(`${host.padEnd(9)} ${method.padEnd(10)} ${field.padEnd(7)} ${cell.passed}/${cell.trials}  ${cell.medianMs ?? "-"} ms  ${cell.reasons.join(",")}`);
        // Belt and braces: a cell should already be closed, but never let them stack up.
        sweep();
      }
    }
  }
} finally {
  sweep();
  finished = true;
}

mkdirSync(path.dirname(out), { recursive: true });
const summary = {
  at: new Date().toISOString(),
  trials,
  note: "Local fixture only. Grades the app's own state, not the visible text.",
  cells,
};
writeFileSync(out, `${JSON.stringify(summary, null, 2)}\n`);
console.log(`\nwrote ${path.relative(root, out)}`);
