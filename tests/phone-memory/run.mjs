#!/usr/bin/env node
// Does the phone app's memory level off while a host keeps sending?
//
//   node tests/phone-memory/run.mjs build            # the app, with a test host built into the bridge
//   node tests/phone-memory/run.mjs steady           # a steady stream the page keeps up with
//   node tests/phone-memory/run.mjs stall            # the page stops for a while mid-stream
//   options: --bytes 20000 --rate 200 --seconds 60 --stall-seconds 30 --cap-mb 3000
//
// By hand, on a Mac with Xcode: it isn't part of `npm test`. It makes its own
// simulator and deletes it afterwards. `build` leaves a test-only library in
// iphone/ApexRemote (ignored by git) and removes its stamp when done, so the
// next real build makes the real one again.
import { execFileSync, spawn } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { parseArgs } from "node:util";
import { build as bundle } from "vite";

process.chdir(new URL("../..", import.meta.url).pathname);
const BUNDLE_ID = "dev.apexdeck.phone";
const OUT = "target/phone-memory";
const APP = `${OUT}/App.app`;
const { positionals: [mode], values } = parseArgs({ allowPositionals: true, options: {
  bytes: { type: "string", default: "20000" }, rate: { type: "string", default: "200" }, seconds: { type: "string", default: "60" },
  "stall-seconds": { type: "string", default: "30" }, "cap-mb": { type: "string", default: "3000" }, app: { type: "string", default: APP },
} });
const run = (cmd, args, options = {}) => execFileSync(cmd, args, { encoding: "utf8", stdio: ["ignore", "pipe", "inherit"], maxBuffer: 1 << 28, ...options });
const simctl = (...args) => run("xcrun", ["simctl", ...args]).trim();

function buildApp() {
  const target = "aarch64-apple-ios-sim";
  run("cargo", ["build", "--locked", "--release", "--features", "soak", "--manifest-path", "crates/iroh-mobile/Cargo.toml", "--target", target], { env: { ...process.env, IPHONEOS_DEPLOYMENT_TARGET: "15.0" }, stdio: "inherit" });
  const framework = "iphone/ApexRemote/ApexRemote.xcframework";
  const stamp = `${framework}.stamp`;
  rmSync(framework, { recursive: true, force: true });
  run("xcodebuild", ["-create-xcframework", "-library", `crates/iroh-mobile/target/${target}/release/libapex_remote.a`, "-headers", "iphone/ApexRemote/include", "-output", framework]);
  // The app's build phase wants a stamp that matches the sources.
  const script = readFileSync("scripts/build-iroh-mobile.sh", "utf8");
  writeFileSync(`${OUT}/stamp.sh`, `${script.slice(0, script.indexOf('have=$(cat')).replace('cd "$(dirname "$0")/.."', "")}\necho "$want"\n`);
  try {
    writeFileSync(stamp, run("sh", [`${OUT}/stamp.sh`]));
    if (!existsSync("dist-phone/index.html")) run("node", ["scripts/build-phone.mjs"]);
    run("npx", ["cap", "sync", "ios"]);
    run("xcodebuild", ["-project", "iphone/App/App.xcodeproj", "-scheme", "App", "-configuration", "Debug", "-destination", "generic/platform=iOS Simulator", "-derivedDataPath", `${OUT}/DerivedData`, "ARCHS=arm64", "ONLY_ACTIVE_ARCH=NO", "-quiet", "build"], { stdio: ["ignore", "ignore", "inherit"] });
  } finally {
    rmSync(stamp, { force: true });
  }
  rmSync(APP, { recursive: true, force: true });
  cpSync(`${OUT}/DerivedData/Build/Products/Debug-iphonesimulator/App.app`, APP, { recursive: true });
}

/** Physical memory of `pid` in MB, as Activity Monitor counts it. */
function footprint(pid) {
  try {
    const match = /phys_footprint: ([\d.]+) (B|KB|MB|GB)/.exec(run("footprint", ["-p", String(pid)], { stdio: ["ignore", "pipe", "ignore"] }));
    return match ? Math.round(Number(match[1]) * { B: 1e-6, KB: 1 / 1024, MB: 1, GB: 1024 }[match[2]]) : null;
  } catch { return null; }
}

/** The web content processes of the simulator `udid`. */
function webProcesses(udid) {
  const all = run("ps", ["-axo", "pid=,ppid=,command="]).split("\n").map((line) => /^\s*(\d+)\s+(\d+)\s+(.*)$/.exec(line)).filter(Boolean);
  const home = all.find(([, , , command]) => command.includes("launchd_sim") && command.includes(udid))?.[1];
  return all.filter(([, , parent, command]) => parent === home && /WebKit\.WebContent/.test(command)).map(([, pid]) => pid);
}

async function measure() {
  const number = (name) => Number(values[name]);
  const plan = { plan: `soak:${values.bytes}:${values.rate}:${values.seconds}`, stallAfter: 10, stallSeconds: mode === "stall" ? number("stall-seconds") : 0, reconnect: true };
  const [{ output: [script] }] = [await bundle({ configFile: false, logLevel: "warn", build: { write: false, lib: { entry: "tests/phone-memory/page.ts", formats: ["iife"], name: "soak" } } })].flat();
  const app = `${OUT}/run-${process.pid}.app`;
  cpSync(values.app, app, { recursive: true });
  writeFileSync(`${app}/public/index.html`, `<!doctype html><meta charset="utf-8"><body>Memory test<script>globalThis.SOAK=${JSON.stringify(plan)};</script><script>${script.code.replaceAll("</script", "<\\/script")}</script>`);
  const runtime = JSON.parse(simctl("list", "-j", "runtimes")).runtimes.filter((r) => r.platform === "iOS" && r.isAvailable).at(-1);
  const type = runtime.supportedDeviceTypes.find((t) => t.productFamily === "iPhone").identifier;
  const udid = simctl("create", `Apex memory test ${process.pid}`, type, runtime.identifier);
  // simctl reads this path inside the simulator's own data folder.
  const consoleLog = "/tmp/apex-phone-memory.log";
  const seen = [];
  let child;
  try {
    simctl("bootstatus", udid, "-b");
    simctl("install", udid, app);
    // The app's lock would cover the page and wait for a passcode.
    simctl("spawn", udid, "defaults", "write", BUNDLE_ID, `${BUNDLE_ID}.lock.enabled`, "-bool", "NO");
    const pid = /: (\d+)/.exec(simctl("launch", `--stdout=${consoleLog}`, `--stderr=${consoleLog}`, udid, BUNDLE_ID))[1];
    child = spawn("tail", ["-n", "+1", "-F", `${homedir()}/Library/Developer/CoreSimulator/Devices/${udid}/data${consoleLog}`], { stdio: ["ignore", "pipe", "ignore"] });
    let rest = "";
    child.stdout.on("data", (chunk) => {
      const parts = (rest + chunk).split("\n");
      rest = parts.pop();
      for (const line of parts) {
        const said = /SOAK (\{.*\})/.exec(line);
        if (said) try { seen.push(JSON.parse(said[1])); } catch { /* a cut-off console line */ }
      }
    });
    console.log("second   app MB   web MB   lines received");
    const began = Date.now();
    const end = number("seconds") + plan.stallSeconds + 25;
    let last = -5, peak = 0, kept = 0;
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, 1000));
      const at = Math.round((Date.now() - began) / 1000);
      const appMb = footprint(pid);
      if (appMb === null) { console.log(`${at}: the app is gone`); break; }
      peak = Math.max(peak, appMb);
      kept = appMb;
      if (at - last >= 5) {
        last = at;
        const web = webProcesses(udid).map(footprint).reduce((sum, mb) => sum + (mb ?? 0), 0);
        console.log(`${String(at).padStart(6)} ${String(appMb).padStart(8)} ${String(web).padStart(8)}   ${seen.findLast((s) => "lines" in s)?.lines ?? 0}`);
        peak = Math.max(peak, web);
      }
      if (peak > number("cap-mb")) { console.log(`STOPPED: over the ${values["cap-mb"]} MB cap`); break; }
      if (at > end) break;
    }
    for (const said of seen.filter((s) => !("at" in s))) console.log(JSON.stringify(said));
    // Once the stream is over, a healthy app is back near where it began (about 20 MB).
    const received = Math.max(0, ...seen.filter((s) => "lines" in s).map((s) => s.lines));
    const arrivedMb = Math.round(received * number("bytes") / 1e6);
    const ok = received > 0 && kept < 60 + arrivedMb / 10 && !seen.some((s) => s.outOfOrder);
    console.log(`peak ${peak} MB, ${kept} MB kept after about ${arrivedMb} MB of messages: ${ok ? "PASS" : "FAIL"}`);
    if (!ok) process.exitCode = 1;
  } finally {
    child?.kill();
    try { simctl("shutdown", udid); } catch { /* already down */ }
    simctl("delete", udid);
    rmSync(app, { recursive: true, force: true });
  }
}

mkdirSync(OUT, { recursive: true });
if (mode === "build") buildApp();
else if (mode === "steady" || mode === "stall") await measure();
else { console.error("Use build, steady or stall."); process.exit(2); }
