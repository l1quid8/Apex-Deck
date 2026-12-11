#!/usr/bin/env node
// Download the crash reports testers sent from TestFlight.
//
// When the iPhone app crashes, TestFlight offers "Share" with a comment box.
// The full crash log rides along with that comment; App Store Connect keeps
// both, and this pulls them with the App Store Connect API key.
//
//   set -a; source ~/.cache/jigga-build/asc-key.env; set +a
//   node scripts/testflight-crashes.mjs [--app dev.apexdeck.phone] [--out DIR] [--since 2026-12-01]
//
// Needs ASC_KEY_PATH (the .p8), ASC_KEY_ID and ASC_ISSUER_ID. Logs are written
// outside the repository (they name the tester's device and account), one
// <date>-<build>-<id>.crash per report plus the comment, and a summary prints:
// when, which build, the comment, the exception and the crashing thread.
import { createPrivateKey, sign } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const API = "https://api.appstoreconnect.apple.com";

function args(argv) {
  const out = { app: "dev.apexdeck.phone", out: join(homedir(), "Library/Logs/Apex Deck/testflight-crashes"), since: "" };
  for (let i = 0; i < argv.length; i += 1) {
    const key = argv[i].replace(/^--/, "");
    if (!(key in out) || argv[i + 1] === undefined) throw new Error(`usage: --app <bundle id> --out <dir> --since <YYYY-MM-DD>`);
    out[key] = argv[++i];
  }
  return out;
}

const b64 = (data) => Buffer.from(data).toString("base64url");

function token() {
  const { ASC_KEY_PATH, ASC_KEY_ID, ASC_ISSUER_ID } = process.env;
  if (!ASC_KEY_PATH || !ASC_KEY_ID || !ASC_ISSUER_ID) throw new Error("set ASC_KEY_PATH, ASC_KEY_ID and ASC_ISSUER_ID (source asc-key.env)");
  const key = createPrivateKey(readFileSync(ASC_KEY_PATH.replace(/^~/, homedir())));
  const now = Math.floor(Date.now() / 1000);
  const body = `${b64(JSON.stringify({ alg: "ES256", kid: ASC_KEY_ID, typ: "JWT" }))}.${b64(JSON.stringify({ iss: ASC_ISSUER_ID, iat: now, exp: now + 600, aud: "appstoreconnect-v1" }))}`;
  return `${body}.${b64(sign("sha256", Buffer.from(body), { key, dsaEncoding: "ieee-p1363" }))}`;
}

async function get(path) {
  const res = await fetch(path.startsWith("http") ? path : API + path, { headers: { Authorization: `Bearer ${token()}` } });
  if (!res.ok) throw new Error(`${res.status} from App Store Connect for ${path}: ${(await res.text()).slice(0, 400)}`);
  return res.json();
}

/** The exception lines and the top of the crashing thread, from an Apple crash report. */
export function crashSummary(log) {
  const lines = log.split("\n");
  const pick = (prefix) => lines.find((l) => l.startsWith(prefix))?.slice(prefix.length).trim() ?? "";
  const crashed = lines.findIndex((l) => /^Thread \d+ Crashed:/.test(l));
  // The crashing thread's frames run until the blank line that ends it.
  const rest = crashed < 0 ? [] : lines.slice(crashed + 1);
  const end = rest.findIndex((l) => l.trim() === "");
  const frames = (end < 0 ? rest : rest.slice(0, end)).filter((l) => /^\d+\s/.test(l)).slice(0, 12)
    .map((l) => l.replace(/\s+0x[0-9a-f]+\s+/, "  ").replace(/\s+/g, " ").slice(0, 200));
  const termIndex = lines.findIndex((l) => l.startsWith("Termination Reason:"));
  const reason = termIndex < 0 ? "" : lines[termIndex + 1] ?? "";
  return {
    version: pick("Version:"),
    exception: pick("Exception Type:"),
    termination: pick("Termination Reason:"),
    // Apple puts a plain-words cause on the line after, when it has one.
    explanation: /^[A-Z][a-z]/.test(reason) && !reason.includes(":") ? reason.trim() : "",
    frames,
  };
}

async function main() {
  const opt = args(process.argv.slice(2));
  const apps = await get(`/v1/apps?filter[bundleId]=${encodeURIComponent(opt.app)}&fields[apps]=bundleId`);
  const app = apps.data.find((a) => a.attributes.bundleId === opt.app);
  if (!app) throw new Error(`no App Store Connect app for ${opt.app}`);

  const reports = [];
  for (let page = `/v1/apps/${app.id}/betaFeedbackCrashSubmissions?limit=200&sort=-createdDate`; page;) {
    const res = await get(page);
    reports.push(...res.data);
    page = res.links?.next ?? "";
  }
  const wanted = reports.filter((r) => !opt.since || r.attributes.createdDate >= opt.since);
  mkdirSync(opt.out, { recursive: true });
  console.log(`${wanted.length} crash report(s) for ${opt.app}${opt.since ? ` since ${opt.since}` : ""} → ${opt.out}\n`);

  for (const report of wanted) {
    const a = report.attributes;
    const day = a.createdDate.slice(0, 10);
    let log = "";
    try {
      log = (await get(`/v1/betaFeedbackCrashSubmissions/${report.id}/crashLog`)).data?.attributes?.logText ?? "";
    } catch (err) {
      console.log(`  (couldn't fetch the log for ${report.id}: ${err.message})`);
    }
    const s = crashSummary(log);
    const base = join(opt.out, `${day}-${(s.version || "unknown").replace(/[^\w.()-]+/g, "")}-${report.id}`);
    if (log && !existsSync(`${base}.crash`)) writeFileSync(`${base}.crash`, log);
    writeFileSync(`${base}.json`, JSON.stringify({
      id: report.id, createdDate: a.createdDate, comment: a.comment ?? "", deviceModel: a.deviceModel,
      osVersion: a.osVersion, buildBundleId: a.buildBundleId, summary: s,
    }, null, 2));
    console.log(`${a.createdDate}  ${s.version || "?"}  ${a.deviceModel} iOS ${a.osVersion}`);
    if (a.comment) console.log(`  comment: ${a.comment}`);
    console.log(`  ${s.exception}${s.termination ? ` — ${s.termination}` : ""}`);
    if (s.explanation) console.log(`  ${s.explanation}`);
    for (const f of s.frames) console.log(`    ${f}`);
    console.log(`  log: ${log ? `${base}.crash` : "none"}\n`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((err) => {
    console.error(err.message);
    process.exit(1);
  });
}
