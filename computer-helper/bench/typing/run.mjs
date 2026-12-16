#!/usr/bin/env node
// Runs the web typing bench: every field, typed into by every method, through
// the helper's own tools and its background input. One small window is on screen
// at a time and never takes the keyboard, so the Mac stays usable.
//
//   node run.mjs [--trials 10] [--fields native,react,search]
//                [--methods set_value,type_text,enter_text] [--window untouched,reused]
//                [--text mixed|ascii] [--out results/local.json]
//   node run.mjs --check        only the bench's check on its own grading; shows no window
//
// No two cells share a window, so a cell's numbers never depend on what ran before
// it. An "untouched" cell opens a new window for every trial; a "reused" cell runs
// all its trials in one. See WINDOWS below.
//
// This file owns everything the run makes, and nothing else: one temp folder
// (a private copy of Electron and a throwaway profile per window), the fixture
// server, and one window process and one driver process at a time. Each is
// tracked by handle and taken down on the way out, whether the run finished,
// failed or was interrupted. Nothing is ever found by name or pattern.
//
// If this process is killed outright, none of that gets to run. For that case
// the window watches a pipe from here and closes itself, the driver stops when
// the fixture is gone, and sweep.mjs removes the temp folder.

import { execFileSync, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { cpus, loadavg, tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { FIELDS } from "./score.mjs";
import { start } from "./server.mjs";
import { parseTrial, tally } from "./tally.mjs";

const root = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(root, "../../..");
const spike = path.join(repo, "computer-helper/spike");
const METHODS = ["set_value", "type_text", "enter_text"];
// The state of the window a trial meets. Each is made true by how the windows are opened,
// not by the order things happen to run in:
//   untouched  a window opened for that one trial. Nothing has clicked, typed or written in
//              it; the helper has only read it. It closes after the trial.
//   reused     one window for the whole cell. The helper clicks the field once, in the
//              background, and then every trial runs in that same window.
const WINDOWS = ["untouched", "reused"];
const USAGE = `usage: node run.mjs [--trials 1-50] [--fields ${FIELDS.join(",")}] [--methods ${METHODS.join(",")}] [--window ${WINDOWS.join(",")}] [--text mixed|ascii] [--out file.json]
       node run.mjs --check
Default: one reused window per field and method. Request untouched explicitly for a new window per trial.`;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function options(all) {
  // The one option without a value: only check the bench's own grading.
  const argv = all.filter((arg) => arg !== "--check");
  const known = { trials: "10", fields: FIELDS.join(","), methods: METHODS.join(","), window: "reused", text: "mixed", out: "" };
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
  if (argv.length !== all.length && argv.length) throw new Error(`--check runs alone\n${USAGE}`);
  return {
    check: argv.length !== all.length, trials, fields: list(known.fields, FIELDS, "field"), methods: list(known.methods, METHODS, "method"),
    windows: list(known.window, WINDOWS, "window"), text: known.text, out: known.out,
  };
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
  // Chromium is chatty on stderr; it is only worth reading if the window fails. One line
  // comes with every launch from a temp folder and means nothing, so it is left out.
  let said = "";
  host.stderr.on("data", (data) => {
    said = `${said}${data}`.split("\n").filter((line) => !line.startsWith("sandbox_extension_issue_file")).join("\n").slice(-2000);
  });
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

// -- the bench's check on itself -------------------------------------------------

/**
 * Has the real page and the real fixture server grade known sequences (electron/check.mjs),
 * in a window that is never shown. Returns how many there were. Throws if one was graded
 * any way but the way it should be: a bench that passes typing the app never received
 * must not print numbers.
 */
async function checkGrading(app, url, profile) {
  const host = own(path.join(app, "Contents/MacOS/Electron"), [path.join(root, "electron/check.mjs"), url, profile], {
    cwd: root,
    // As with the bench window: this pipe closing is how it learns that this process is gone.
    stdio: ["pipe", "pipe", "pipe"],
  });
  owned.host = host;
  host.stdin.on("error", () => {});
  owned.sweeper.stdin.write(`${host.pid}\n`);
  let seen = "";
  let said = "";
  host.stdout.on("data", (data) => { seen += data; });
  host.stderr.on("data", (data) => { said = `${said}${data}`.slice(-2000); });
  let overran = false;
  const timer = setTimeout(() => { overran = true; stop(host).catch(() => {}); }, 60000);
  const how = await new Promise((resolve) => {
    host.once("error", (error) => resolve(String(error)));
    host.once("close", (code, signal) => resolve(code === 0 ? "" : signal ?? `exit ${code}`));
  });
  clearTimeout(timer);
  await stop(host);
  owned.host = null;
  const line = /^checked (.*)$/m.exec(seen)?.[1];
  if (how || !line) {
    throw new Error(`the bench could not check its own grading (${overran ? "it did not finish in time" : how || "it reported nothing"}), so it has no numbers to give\n${said}`.trim());
  }
  const cases = JSON.parse(line);
  const wrong = cases.filter((one) => JSON.stringify(one.got) !== JSON.stringify(one.want));
  if (wrong.length) {
    const reasons = (list) => (list === null ? "nothing" : list.length ? list.join(", ") : "a pass");
    const lines = wrong.map((one) => `  ${one.field}, ${one.what}: graded ${reasons(one.got)}${one.error ? ` (${one.error})` : ""}; should be ${reasons(one.want)}`);
    throw new Error(`the bench's check on its own grading failed, so its numbers would mean nothing:\n${lines.join("\n")}`);
  }
  return cases.length;
}

// -- the driver ---------------------------------------------------------------

// The stops a person can do something about.
const HINTS = {
  session_locked_or_unavailable: "the screen is locked; unlock it and run this again",
  accessibility_not_trusted: "the app this was run from needs Accessibility (System Settings, Privacy & Security)",
  human_event_tap_unavailable: "the app this was run from needs Input Monitoring (System Settings, Privacy & Security)",
  field_off_screen: "the bench window does not fit its page on this display",
  app_has_no_window: "the helper could not reach the bench window: either it was hidden or minimised, or this Mac was too busy to answer in time",
  fixture_window_gone: "the bench window was gone before the helper had finished with it",
};

/** The one-minute load average, and whether it is more than this Mac's cores can carry. */
function load() {
  const [now] = loadavg();
  return { now: Math.round(now * 10) / 10, cores: cpus().length, busy: now > cpus().length };
}
const BUSY = "this Mac is busy with other work, and the bench and the helper work to deadlines: expect slower times, refusals, readings that need another try, or a run that stops early. Run it again when the Mac is quiet for numbers worth keeping.";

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

/** The tools the helper under test has, asked before any window opens, so a method it lacks costs no window. */
function helperTools([xctest, args], rows) {
  writeFileSync(rows, "");
  quietly(xctest, args, { cwd: spike, env: { ...process.env, APEX_WEB_TYPING_BENCH: JSON.stringify({ probe: true, rows }) } });
  return JSON.parse(readFileSync(rows, "utf8")).tools;
}

/**
 * Runs the helper-side driver on one window and returns its trials. The driver appends
 * one line per trial to plan.rows, a file of this run's own, so its results never have
 * to be picked out of the test tool's chatter.
 */
function drive([xctest, args], plan, onTrial) {
  return new Promise((resolve, reject) => {
    writeFileSync(plan.rows, "");
    const driver = own(xctest, args, {
      cwd: spike,
      env: { ...process.env, APEX_WEB_TYPING_BENCH: JSON.stringify(plan) },
      stdio: ["ignore", "pipe", "pipe"],
    });
    owned.driver = driver;
    const trials = [];
    const collect = () => {
      // Only whole lines: the driver may be halfway through writing the next one.
      const text = readFileSync(plan.rows, "utf8");
      const lines = text.slice(0, text.lastIndexOf("\n") + 1).split("\n").filter(Boolean);
      for (const line of lines.slice(trials.length)) {
        const trial = parseTrial(JSON.parse(line));
        // Names, counts and times, numbered in order. Anything else is not a result.
        if (!trial || trial.trial !== plan.first + trials.length) throw new Error("the driver wrote a row this run cannot read");
        trials.push(trial);
        onTrial();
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
    const limit = (plan.count * 30 + 120) * 1000;
    let overran = false;
    const timer = setTimeout(() => { overran = true; stop(driver).catch(() => {}); }, limit);
    const ended = (code, signal) => settle(() => {
      collect();
      if (code === 0 && trials.length === plan.count) return resolve(trials);
      if (code === 0) return reject(new Error(`the driver ran ${trials.length} of ${plan.count} trials and said nothing was wrong`));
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
const HEADER = `${"method".padEnd(11)} ${"window".padEnd(9)} ${"field".padEnd(7)} ${"passed".padEnd(6)} ${"tool p50".padEnd(8)} ${"read p50".padEnd(8)}`;
function row(cell) {
  const cellName = `${cell.method.padEnd(11)} ${cell.window.padEnd(9)} ${cell.field.padEnd(7)}`;
  if (cell.skipped) return `${cellName} skipped: ${cell.skipped}`;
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
  return `${cellName} ${`${cell.passed}/${cell.trials}`.padEnd(6)} ${time.padEnd(8)} ${`${cell.readP50Ms} ms`.padEnd(8)} ${notes.join("; ")}`.trimEnd();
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

  // Slow steps first, so a window is only on screen while it is being typed into.
  quietly(process.execPath, [path.join(root, "build.mjs")]);
  let driver = null;
  if (!opts.check) {
    console.log("building the helper's tests…");
    quietly("swift", ["build", "--build-tests"], { cwd: spike });
    driver = driverCommand();
  }

  unlessLeaving();
  owned.work = mkdtempSync(path.join(tmpdir(), "ucu-typing-bench-"));
  owned.sweeper = startSweeper(owned.work);
  const app = makeApp(owned.work);
  const rows = path.join(owned.work, "rows.jsonl");
  const tools = driver ? helperTools(driver, rows) : [];
  unlessLeaving();
  owned.server = await start();

  // Every window, shown or not, gets a profile of its own, and the profile goes when the window has.
  let opened = 0;
  const withProfile = async (use) => {
    const profile = path.join(owned.work, `profile-${(opened += 1)}`);
    mkdirSync(profile);
    const result = await use(profile);
    // Only once its window is gone. A run on its way out leaves this to cleanup, which takes the whole folder.
    try { rmSync(profile, { recursive: true, force: true, maxRetries: 3, retryDelay: 100 }); } catch { /* cleanup takes it */ }
    return result;
  };

  // Said before anything is timed: on a Mac this busy the steps below can miss their deadlines.
  const before = load();
  if (before.busy) console.log(`load ${before.now} on ${before.cores} cores: ${BUSY}`);
  const known = await withProfile((profile) => checkGrading(app, owned.server.url, profile));
  unlessLeaving();
  console.log(`grading checked first: ${known} known sequences, each graded as it should be`);
  if (opts.check) return undefined;

  /** Opens a window nothing has touched, runs one plan's trials in it, and closes it. */
  const inWindow = (plan, onTrial) => withProfile(async (profile) => {
    unlessLeaving();
    const { host, ready, closed } = openWindow(app, owned.server.url, profile);
    owned.host = host;
    // So the sweeper can wait for the window before it takes the folder away.
    owned.sweeper.stdin.write(`${host.pid}\n`);
    await ready;
    unlessLeaving();
    // Without its window the driver has nothing to type into, so the window going away ends the run.
    const trials = await Promise.race([
      drive(driver, { url: owned.server.url, app, pid: host.pid, rows, text: opts.text, ...plan }, onTrial).catch(async (error) => {
        // The driver can notice its window going before this process hears why it went.
        // The why is the thing to say, so give it a moment to arrive.
        if (!/fixture_window_gone/.test(error.message)) throw error;
        throw new Error(await Promise.race([closed, sleep(2000).then(() => error.message)]));
      }),
      closed.then((reason) => { throw new Error(reason); }),
    ]);
    unlessLeaving();
    // One window at a time: the helper will not act on an app that is running twice.
    await stop(owned.driver);
    await stop(owned.host);
    owned.driver = owned.host = null;
    return trials;
  });

  console.log(`typing: ${opts.trials} trials per cell, ${opts.text} text, background input only`);
  console.log(`\n${HEADER}`);
  const cells = [];
  const show = (cell) => { cells.push(cell); console.log(row(cell)); };
  // A cell's row comes when its last trial is done. On a terminal, say how far along it is meanwhile.
  const progress = (text) => { if (process.stdout.isTTY) process.stdout.write(`\r\x1b[K${text}`); };
  for (const method of opts.methods) {
    for (const window of opts.windows) {
      for (const field of opts.fields) {
        if (!tools.includes(method)) {
          show({ method, window, field, skipped: "tool_not_in_this_helper" });
          continue;
        }
        const trials = [];
        let done = 0;
        const tick = () => progress(`${method} ${window} ${field} ${done + 1}/${opts.trials}`);
        const onTrial = () => { if ((done += 1) < opts.trials) tick(); };
        tick();
        if (window === "untouched") {
          // A window is untouched once. Every trial gets one of its own.
          for (let n = 1; n <= opts.trials; n += 1) trials.push(...await inWindow({ method, window, field, first: n, count: 1 }, onTrial));
        } else {
          trials.push(...await inWindow({ method, window, field, first: 1, count: opts.trials }, onTrial));
        }
        progress("");
        show({ method, window, field, ...tally(trials) });
      }
    }
  }

  const after = load();
  if (after.busy && !before.busy) console.log(`\nload rose to ${after.now} on ${after.cores} cores during the run: ${BUSY}`);
  if (opts.out) {
    // A relative path is taken from this folder, where results/ is ignored by git.
    const out = path.resolve(root, opts.out);
    const electron = JSON.parse(readFileSync(path.join(repo, "node_modules/electron/package.json"), "utf8")).version;
    const commit = execFileSync("git", ["-C", repo, "rev-parse", "--short", "HEAD"], { encoding: "utf8" }).trim();
    mkdirSync(path.dirname(out), { recursive: true });
    const run = { at: new Date().toISOString(), commit, electron, trials: opts.trials, text: opts.text, cores: before.cores, loadBefore: before.now, loadAfter: after.now, gradingChecked: known, cells };
    writeFileSync(out, `${JSON.stringify(run, null, 2)}\n`);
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
