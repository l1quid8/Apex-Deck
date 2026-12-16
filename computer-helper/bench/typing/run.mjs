#!/usr/bin/env node
// Runs the web typing bench: every field, typed into by every method, through
// the helper's own tools and its background input. One small window stays on
// screen for the run and never takes the keyboard, so the Mac stays usable.
//
//   node run.mjs [--trials 10] [--fields native,react,search]
//                [--methods set_value,type_text,enter_text] [--text mixed|ascii]
//                [--out results/local.json]
//
// This file owns everything the run makes, and nothing else: one temp folder
// (a private copy of Electron and its throwaway profile), the fixture server,
// the window's process and the driver's process. Each is tracked by handle and
// taken down on the way out, whether the run finished, failed or was
// interrupted. Nothing is ever found by name or pattern.
//
// If this process is killed outright, none of that gets to run. For that case
// the window watches a pipe from here and closes itself, the driver stops when
// the fixture is gone, and sweep.mjs removes the temp folder.

import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { FIELDS } from "./score.mjs";
import { start } from "./server.mjs";

const root = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(root, "../../..");
const spike = path.join(repo, "computer-helper/spike");
const METHODS = ["set_value", "type_text", "enter_text"];
const USAGE = `usage: node run.mjs [--trials 1-50] [--fields ${FIELDS.join(",")}] [--methods ${METHODS.join(",")}] [--text mixed|ascii] [--out file.json]`;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function options(argv) {
  const known = { trials: "10", fields: FIELDS.join(","), methods: METHODS.join(","), text: "mixed", out: "" };
  for (let i = 0; i < argv.length; i += 2) {
    const name = argv[i].replace(/^--/, "");
    if (!argv[i].startsWith("--") || !Object.hasOwn(known, name) || argv[i + 1] === undefined) {
      throw new Error(`unknown or incomplete option ${argv[i]}\n${USAGE}`);
    }
    known[name] = argv[i + 1];
  }
  const list = (text, allowed, what) => {
    const items = [...new Set(text.split(","))];
    for (const item of items) if (!allowed.includes(item)) throw new Error(`unknown ${what} ${item}; choose from ${allowed.join(", ")}`);
    return items;
  };
  const trials = Number(known.trials);
  if (!Number.isInteger(trials) || trials < 1 || trials > 50) throw new Error("--trials takes a whole number from 1 to 50");
  if (!["mixed", "ascii"].includes(known.text)) throw new Error("--text takes mixed or ascii");
  return { trials, fields: list(known.fields, FIELDS, "field"), methods: list(known.methods, METHODS, "method"), text: known.text, out: known.out };
}

// -- what this run owns -------------------------------------------------------

const owned = { work: null, sweeper: null, server: null, host: null, driver: null };

/** A child started in its own session, so it and whatever it started can be ended as one. */
function own(command, args, more) {
  return spawn(command, args, { detached: true, ...more });
}

/** Ends an owned child and everything it started, and waits until they are gone. */
async function stop(child) {
  if (!child?.pid) return;
  // The child leads its own session, so its group is its descendants and nobody else.
  // While any of them is alive the system cannot hand that number to another process.
  const group = -child.pid;
  const alive = () => { try { process.kill(group, 0); return true; } catch { return false; } };
  const gone = async (ms) => {
    const until = Date.now() + ms;
    while (alive() && Date.now() < until) await sleep(50);
    return !alive();
  };
  if (!alive()) return;
  // The window quits by itself when its stdin closes; give it the chance to leave cleanly.
  if (child.stdin) {
    child.stdin.end();
    if (await gone(3000)) return;
  }
  try { process.kill(group, "SIGTERM"); } catch { /* already gone */ }
  if (await gone(5000)) return;
  try { process.kill(group, "SIGKILL"); } catch { /* already gone */ }
  if (!(await gone(3000))) throw new Error(`process group ${child.pid} did not end`);
}

let leaving = null;
let interrupted = false;
/** Idempotent: a normal end and a signal can both ask. */
function cleanup() {
  leaving ??= (async () => {
    const steps = [
      () => stop(owned.driver),
      () => stop(owned.host),
      () => owned.server?.close(),
      // Only the folder this run made with mkdtemp. The copy and the profile are inside it.
      () => owned.work && rmSync(owned.work, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }),
    ];
    // Each step stands alone: one that fails must not leave the next one's thing behind.
    for (const step of steps) {
      try { await step(); } catch (error) { console.error(`cleanup: ${error?.message ?? error}`); }
    }
  })();
  return leaving;
}
for (const [signal, code] of [["SIGINT", 130], ["SIGTERM", 143], ["SIGHUP", 129]]) {
  process.on(signal, () => {
    if (!interrupted) console.error(`\n${signal}: stopping, and taking down what this run started…`);
    interrupted = true;
    cleanup().finally(() => process.exit(code));
  });
}

/**
 * The second line of defence for the temp folder. It holds the other end of a pipe from
 * this process, and when the pipe closes with the folder still there, it removes it.
 */
function startSweeper(work) {
  const sweeper = spawn(process.execPath, [path.join(root, "sweep.mjs"), work], { detached: true, stdio: ["pipe", "ignore", "ignore"] });
  sweeper.stdin.on("error", () => {});
  sweeper.unref();
  return sweeper;
}

// -- the window ---------------------------------------------------------------

/**
 * A private copy of Electron with its own bundle ID. The helper refuses to act when
 * two running apps share an ID, so the copy can never be confused with Deck's dev
 * build or any other Electron app, and LSUIElement keeps it from coming to the front.
 */
function makeApp(work) {
  const source = path.join(repo, "node_modules/electron/dist/Electron.app");
  if (!existsSync(source)) throw new Error("node_modules has no Electron; run npm ci first");
  const app = path.join(work, "UCU Typing Bench.app");
  // -c clones on APFS: instant, and no extra disk until something changes.
  quietly("/bin/cp", ["-Rc", source, app]);
  const id = `dev.apexdeck.typingbench.${randomBytes(8).toString("hex")}`;
  quietly("/usr/libexec/PlistBuddy", [
    "-c", `Set :CFBundleIdentifier ${id}`, "-c", "Set :CFBundleName UCU Typing Bench",
    "-c", "Set :CFBundleDisplayName UCU Typing Bench", "-c", "Add :LSUIElement bool true",
    path.join(app, "Contents/Info.plist"),
  ]);
  // The helper checks an app's signature before it will touch it.
  quietly("/usr/bin/codesign", ["--force", "--deep", "--sign", "-", app]);
  return app;
}

function openWindow(app, url, profile) {
  const host = own(path.join(app, "Contents/MacOS/Electron"), [path.join(root, "electron/main.mjs"), url, profile], {
    cwd: root,
    // The window watches this stdin: if this process dies without cleaning up, the pipe
    // closes and the window closes itself.
    stdio: ["pipe", "pipe", "pipe"],
  });
  host.stdin.on("error", () => {});
  // Chromium is chatty on stderr; it is only worth reading if the window fails to open.
  let said = "";
  host.stderr.on("data", (data) => { said = `${said}${data}`.slice(-2000); });
  let seen = "";
  const ready = new Promise((resolve, reject) => {
    const failed = (what) => { clearTimeout(timer); reject(new Error(`${what}\n${said}`.trim())); };
    const timer = setTimeout(() => failed("the bench window did not open within 30 s"), 30000);
    host.stdout.on("data", (data) => {
      seen += data;
      if (/^ready$/m.test(seen)) { clearTimeout(timer); resolve(); }
    });
    host.once("exit", (code) => failed(`the bench window closed before it was ready (exit ${code})`));
    host.once("error", (error) => failed(String(error)));
  });
  /** Settles only if the window goes away: closed by hand, or lost some other way. */
  const closed = new Promise((resolve) => {
    host.once("exit", (code, signal) => {
      const say = () => resolve(/^closed$/m.test(seen)
        ? "the bench window was closed by hand, so the run stopped there"
        : `the bench window went away mid-run (${signal ?? `exit ${code}`})\n${said}`.trim());
      // Its last line can still be in the pipe; "close" comes once that has been read.
      const late = setTimeout(say, 1000);
      host.once("close", () => { clearTimeout(late); say(); });
    });
  });
  return { host, ready, closed };
}

// -- the driver ---------------------------------------------------------------

// The stops a person can do something about.
const HINTS = {
  session_locked_or_unavailable: "the screen is locked; unlock it and run this again",
  accessibility_not_trusted: "the app this was run from needs Accessibility (System Settings, Privacy & Security)",
  human_event_tap_unavailable: "the app this was run from needs Input Monitoring (System Settings, Privacy & Security)",
  field_off_screen: "the bench window does not fit its page on this display",
  app_has_no_window: "the helper could not see the bench window; if it was hidden or minimised, leave it showing and run this again",
};

/**
 * The command that runs the driver: the helper's own test bundle, handed straight to
 * xctest. `swift test` would start that same process in a process group of its own,
 * out of this run's reach. Run this way the driver is one process, and it is this
 * run's own child.
 */
function driverCommand() {
  const run = (command, args) => execFileSync(command, args, { cwd: spike, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
  const products = run("swift", ["build", "--build-tests", "--show-bin-path"]);
  // SwiftPM names the bundle after the test target, or after the package on older toolchains.
  const bundle = ["SpikeAppTests.xctest", "ApexComputerSpikePackageTests.xctest"].map((name) => path.join(products, name)).find(existsSync);
  if (!bundle) throw new Error(`the helper's test bundle is not in ${products}`);
  return [run("xcrun", ["--find", "xctest"]), ["-XCTest", "SpikeAppTests.WebTypingBenchmarkTests/testTypeIntoWebFields", bundle]];
}

/**
 * Runs the helper-side driver and returns its cells. The driver appends one line per
 * cell to plan.rows, a file of this run's own, so a row can be shown as soon as its
 * cell is done and never has to be picked out of the test tool's chatter.
 */
function drive([xctest, args], plan, onCell) {
  return new Promise((resolve, reject) => {
    writeFileSync(plan.rows, "");
    const driver = own(xctest, args, {
      cwd: spike,
      env: { ...process.env, APEX_WEB_TYPING_BENCH: JSON.stringify(plan) },
      stdio: ["ignore", "pipe", "pipe"],
    });
    owned.driver = driver;
    const cells = [];
    const collect = () => {
      // Only whole lines: the driver may be halfway through writing the next one.
      const text = readFileSync(plan.rows, "utf8");
      const lines = text.slice(0, text.lastIndexOf("\n") + 1).split("\n").filter(Boolean);
      for (const line of lines.slice(cells.length)) {
        cells.push(JSON.parse(line));
        onCell(cells.at(-1));
      }
    };
    let settled = false;
    let lastWords = null;
    const settle = (finish) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      clearTimeout(lastWords);
      clearInterval(watch);
      try { finish(); } catch (error) { reject(error); }
    };
    const watch = setInterval(() => { try { collect(); } catch (error) { settle(() => reject(error)); } }, 250);
    // Kept only to explain a driver that fails.
    let said = "";
    const hear = (data) => { said = `${said}${data}`.slice(-4000); };
    driver.stdout.on("data", hear);
    driver.stderr.on("data", hear);
    // The driver bounds itself; this only catches one that hangs outright.
    const limit = (plan.trials * plan.fields.length * plan.methods.length * 30 + 120) * 1000;
    let overran = false;
    const timer = setTimeout(() => { overran = true; stop(driver).catch(() => {}); }, limit);
    const ended = (code, signal) => settle(() => {
      collect();
      if (code === 0) return resolve(cells);
      if (overran) return reject(new Error("the driver did not finish in time and was stopped"));
      const stopped = /benchmark stopped: (.*)/.exec(said)?.[1];
      if (!stopped) return reject(new Error(`the driver ${signal ? `was ended by ${signal}` : `failed (exit ${code})`}\n${said}`.trim()));
      const hint = Object.entries(HINTS).find(([name]) => stopped.includes(name))?.[1];
      return reject(new Error(`the helper stopped the run: ${stopped}${hint ? `\n${hint}` : ""}`));
    });
    driver.once("error", (error) => settle(() => reject(error)));
    // "close" comes once the driver's last words have been read, which "exit" does not
    // promise. Something it started could hold the pipe open, so do not wait on it for long.
    driver.once("close", ended);
    driver.once("exit", (code, signal) => { lastWords = setTimeout(() => ended(code, signal), 2000); });
  });
}

const has = (counts) => Object.keys(counts ?? {}).length > 0;
const why = (counts) => Object.entries(counts ?? {}).map(([name, n]) => `${name}×${n}`).join(" ");
function row(cell) {
  if (cell.skipped) return `${cell.field.padEnd(7)} ${cell.method.padEnd(11)} skipped: ${cell.skipped}`;
  const time = cell.toolP50Ms === undefined ? "-" : `${cell.toolP50Ms} ms`;
  const notes = [];
  if (has(cell.reasons)) {
    // Whether the helper gave any sign of it: a caution in its reply, or nothing at all.
    const sign = [has(cell.flagged?.failed) && `helper flagged ${why(cell.flagged.failed)}`, cell.failedSilently && `no warning ×${cell.failedSilently}`];
    notes.push(`failed: ${why(cell.reasons)} (${sign.filter(Boolean).join(", ")})`);
  }
  if (has(cell.flagged?.passed)) notes.push(`flagged though it worked: ${why(cell.flagged.passed)}`);
  if (has(cell.refused)) notes.push(`refused: ${why(cell.refused)}${cell.refusedLanded ? ` (text went in anyway ×${cell.refusedLanded})` : ""}`);
  if (has(cell.front)) notes.push(`front app: ${why(cell.front)}`);
  if (has(cell.readRetries)) notes.push(`read again: ${why(cell.readRetries)}`);
  return `${cell.field.padEnd(7)} ${cell.method.padEnd(11)} ${`${cell.passed}/${cell.trials}`.padEnd(6)} ${time.padEnd(8)} ${`${cell.readP50Ms} ms`.padEnd(8)} ${notes.join("; ")}`.trimEnd();
}

/** Runs a step whose output only matters if it fails. */
function quietly(command, args, more = {}) {
  try {
    execFileSync(command, args, { ...more, stdio: ["ignore", "pipe", "pipe"] });
  } catch (error) {
    throw new Error(`${path.basename(command)} ${args[0] ?? ""} failed\n${error.stdout ?? ""}${error.stderr ?? ""}`.trim());
  }
}

async function main() {
  const argv = process.argv.slice(2);
  if (argv.includes("--help") || argv.includes("-h")) return console.log(USAGE);
  const opts = options(argv);
  if (process.platform !== "darwin") throw new Error("the typing bench drives the macOS helper");
  // A signal is only heard between steps; never start something new after one.
  const unlessLeaving = () => { if (leaving) throw new Error("interrupted"); };

  // Slow steps first, so the window is only on screen while it is being typed into.
  quietly(process.execPath, [path.join(root, "build.mjs")]);
  console.log("building the helper's tests…");
  quietly("swift", ["build", "--build-tests"], { cwd: spike });
  const driver = driverCommand();

  unlessLeaving();
  owned.work = mkdtempSync(path.join(tmpdir(), "ucu-typing-bench-"));
  owned.sweeper = startSweeper(owned.work);
  const app = makeApp(owned.work);
  const profile = path.join(owned.work, "profile");
  mkdirSync(profile);
  unlessLeaving();
  owned.server = await start();
  unlessLeaving();
  const { host, ready, closed } = openWindow(app, owned.server.url, profile);
  owned.host = host;
  // So the sweeper can wait for the window before it takes the folder away.
  owned.sweeper.stdin.write(`${host.pid}\n`);
  await ready;
  unlessLeaving();

  console.log(`typing: ${opts.trials} trials per cell, ${opts.text} text, background input only\n`);
  console.log(`${"field".padEnd(7)} ${"method".padEnd(11)} ${"passed".padEnd(6)} ${"tool p50".padEnd(8)} ${"read p50".padEnd(8)}`);
  // Without its window the driver has nothing to type into, so the window going away ends the run.
  const cells = await Promise.race([
    drive(driver, { url: owned.server.url, app, pid: host.pid, rows: path.join(owned.work, "rows.jsonl"), ...opts, out: undefined }, (cell) => console.log(row(cell))),
    closed.then((reason) => { throw new Error(reason); }),
  ]);

  if (opts.out) {
    // A relative path is taken from this folder, where results/ is ignored by git.
    const out = path.resolve(root, opts.out);
    const electron = JSON.parse(readFileSync(path.join(repo, "node_modules/electron/package.json"), "utf8")).version;
    const commit = execFileSync("git", ["-C", repo, "rev-parse", "--short", "HEAD"], { encoding: "utf8" }).trim();
    mkdirSync(path.dirname(out), { recursive: true });
    writeFileSync(out, `${JSON.stringify({ at: new Date().toISOString(), commit, electron, trials: opts.trials, text: opts.text, cells }, null, 2)}\n`);
    console.log(`\nwrote ${path.relative(process.cwd(), out)}`);
  }
  return undefined;
}

main()
  .then(() => cleanup().finally(() => process.exit(0)))
  .catch((error) => {
    // An interrupt takes its own way out; the driver ending under it is not news.
    if (interrupted) return;
    console.error(String(error?.message ?? error));
    cleanup().finally(() => process.exit(1));
  });
