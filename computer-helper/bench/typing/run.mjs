#!/usr/bin/env node
// Drives the typing bench. Local only: a loopback fixture server, a throwaway
// browser profile and a small Accessibility driver. Typed text never leaves the Mac.
//
//   node build.mjs
//   swiftc -O drivers/typebench.swift -o dist/typebench
//   node run.mjs --host brave    --method keystroke --field react --trials 10
//   node run.mjs --host electron --method axwrite   --field react --trials 10
//
// Only the page's own state is graded, and only as lengths and hashes.
// The window and its throwaway profile are removed on the way out, success or
// failure, so a crashed run cannot leave windows behind. --keep leaves the
// window open for inspection instead.

import { execFile, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { start } from "./server.mjs";

const root = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(root, "../../..");
const words = "maple river copper lantern pocket grain hollow saddle violet anchor thistle meadow gravel cricket marble thimble harbor clover pebble timber".split(" ");

const argv = process.argv.slice(2);
const args = {};
for (let i = 0; i < argv.length; i += 1) {
  const key = argv[i];
  if (!key.startsWith("--")) continue;
  const next = argv[i + 1];
  if (next && !next.startsWith("--")) { args[key.slice(2)] = next; i += 1; }
  else args[key.slice(2)] = "true";
}

const field = args.field ?? "react";
const method = args.method ?? "keystroke";
const trials = Number(args.trials ?? 10);
const host = args.host ?? "brave";
// The search field is the only one that submits, so the field decides this.
const submit = field === "search";
const keep = args.keep === "true";
const driver = path.join(root, "dist/typebench");
// The page title replaces the window title, so both hosts share one title and
// the URL (Brave) or the app name (Electron) is what tells runs apart.
const title = "UCU typing bench";
const app = host === "electron" ? "Electron" : "Brave Browser";

const get = async (url) => (await fetch(url)).json();
const post = async (url, payload) =>
  (await fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(payload) })).json();

function phrase() {
  const bytes = randomBytes(2);
  const pick = (n, offset) => words[(bytes[offset % bytes.length] + n) % words.length];
  return `${pick(0, 0)}-${pick(7, 1)}-${Math.floor(Math.random() * 900 + 100)}`;
}

// Both hosts are tracked by their throwaway profile path, so cleanup works even
// when the launcher itself has already exited (Brave forks and returns at once).
let profile = null;
let electron = null;

function openBrave(url) {
  profile = mkdtempSync(path.join(tmpdir(), "ucu-bench-brave-"));
  execFile("/Applications/Brave Browser.app/Contents/MacOS/Brave Browser", [
    `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check",
    // Chromium builds its accessibility tree lazily without this, so the driver
    // would never find the fields and every Brave trial would fail to connect.
    "--force-renderer-accessibility", "--window-size=760,820", url,
  ]);
}

// The launcher prints `ready <profile>` once the window has loaded. That line is
// both the readiness signal and the handle to the throwaway profile.
async function openElectron(url) {
  const child = spawn(path.join(repo, "node_modules/.bin/electron"), [path.join(root, "electron/main.mjs"), url], { cwd: repo, detached: true });
  electron = child;
  let buffer = "";
  profile = await new Promise((resolve) => {
    child.stdout.on("data", (data) => {
      buffer += data;
      const line = buffer.split("\n").find((l) => l.startsWith("ready "));
      if (line) resolve(line.trim().replace(/^ready /, ""));
    });
    setTimeout(() => resolve(buffer.trim().replace(/^ready /, "")), 15000);
  });
}

async function sleep(ms) { return new Promise((resolve) => setTimeout(resolve, ms)); }

function type(url, text) {
  return new Promise((resolve) => {
    const flags = ["--method", method, "--field", field, "--text", text, "--title", title, "--app", app];
    if (host === "brave") flags.push("--url", url);
    if (submit) flags.push("--submit");
    execFile(driver, flags, { timeout: 15000 }, (error, stdout, stderr) => {
      resolve({ ok: !error, out: `${stdout}${stderr}`.trim().slice(0, 200) });
    });
  });
}

// Idempotent: safe to call twice (normal end, then a signal).
async function cleanup() {
  if (keep) {
    if (profile) console.log(`kept ${profile}`);
    return;
  }
  if (host === "brave") {
    if (profile) await new Promise((resolve) => execFile("/usr/bin/pkill", ["-f", profile], () => resolve()));
  } else if (electron) {
    // The launcher's process group holds every helper it started.
    try { process.kill(-electron.pid, "SIGTERM"); } catch { try { electron.kill(); } catch {} }
    await sleep(800);
  }
  if (profile) rmSync(profile, { recursive: true, force: true });
}

async function main() {
  const { url, close: stop } = await start();
  console.log(`fixture ${url}  host=${host}  field=${field}  method=${method}  trials=${trials}`);

  if (host === "brave") openBrave(url);
  else if (host === "electron") await openElectron(url);
  else throw new Error(`unknown host ${host}`);
  // Both hosts need a moment: Brave to paint, Electron to build its accessibility
  // tree. Typing before that lands in a window with no reachable fields.
  await sleep(host === "brave" ? 4000 : 3000);

  const rows = [];
  for (let trial = 1; trial <= trials; trial += 1) {
    const text = phrase();
    const started = Date.now();
    await post(`${url}reset`, { field, text, trial });
    await sleep(120);
    const typed = await type(url, text);
    // Let the page's batched report land before grading.
    await sleep(400);
    const score = await get(`${url}score?field=${field}`);
    const reasons = [...(score.reasons ?? [])];
    if (!typed.ok) reasons.push("driver_failed");
    const row = { trial, pass: reasons.length === 0 && !!score.pass, reasons, driver: typed.ok ? "ok" : "failed", ms: Date.now() - started };
    rows.push(row);
    console.log(`${String(trial).padStart(2, "0")}  ${row.pass ? "PASS" : "FAIL"}  ${row.reasons.join(",") || "-"}  ${row.ms}ms`);
  }

  const passed = rows.filter((r) => r.pass).length;
  const times = rows.map((r) => r.ms).sort((a, b) => a - b);
  const report = {
    at: new Date().toISOString(), host, field, method, trials, passed,
    passRate: trials ? Number((passed / trials).toFixed(3)) : 0,
    medianMs: times[Math.floor(times.length / 2)] ?? 0,
    rows,
  };
  console.log(`\n${passed}/${trials} passed  median ${report.medianMs} ms`);
  console.log(JSON.stringify(report));

  await stop();
  return report;
}

let finished = false;
for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, async () => {
    if (finished) return;
    finished = true;
    await cleanup();
    process.exit(1);
  });
}

main()
  .then(async () => {
    finished = true;
    await cleanup();
    process.exit(0);
  })
  .catch(async (error) => {
    console.error(error);
    finished = true;
    await cleanup();
    process.exit(1);
  });
