// Local-only fixture server for the typing bench. Binds 127.0.0.1 on a port the
// system picks, and holds one trial at a time in memory.
//
// Typed text never reaches it. The driver arms a trial with the length and hash
// of the text it is about to type; the page reports lengths, hashes and counts
// (parseReport refuses anything else). Nothing is written to disk.
//
//   POST /arm     {field, expected:{len,hash}}  driver: start a trial; answers once the page has cleared itself
//   GET  /events                                page:   server-sent "arm" and "probe" events for the trial
//   POST /report  (see score.mjs parseReport)   page:   its state for that trial
//   GET  /score?trial=<id>                      driver: the grade, from what the page holds once it has gone quiet

import { randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { FIELDS, cleared, evaluate, isTrial, parseHeld, parseReport } from "./score.mjs";

const root = path.dirname(fileURLToPath(import.meta.url));
const files = {
  "/": ["pages/index.html", "text/html; charset=utf-8"],
  "/app.css": ["pages/app.css", "text/css; charset=utf-8"],
  "/app.js": ["dist/app.js", "text/javascript; charset=utf-8"],
};
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/**
 * ackMs: how long /arm waits for the page to clear itself.
 * quietMs: /score asks the page what it holds once it has sent nothing for this long.
 * settleMs: the longest /score waits for quiet, and then for the page's answer.
 */
export async function start({ port = 0, ackMs = 5000, quietMs = 250, settleMs = 1500 } = {}) {
  let trial = null;
  const pages = new Set();
  let waiting = [];
  let origin = "";

  function json(res, code, payload) {
    const data = JSON.stringify(payload);
    res.writeHead(code, { "content-type": "application/json; charset=utf-8", "content-length": Buffer.byteLength(data), "cache-control": "no-store" });
    res.end(data);
  }
  async function body(req, limit = 16 * 1024) {
    const chunks = [];
    let size = 0;
    for await (const chunk of req) {
      size += chunk.length;
      if (size > limit) return undefined;
      chunks.push(chunk);
    }
    try { return JSON.parse(Buffer.concat(chunks).toString("utf8")); } catch { return undefined; }
  }
  const armEvent = (id) => `event: arm\ndata: ${JSON.stringify({ trial: id })}\n\n`;
  const tell = (text) => { for (const page of pages) page.write(text); };

  async function arm(req, res) {
    const input = await body(req);
    const expected = parseHeld(input?.expected);
    if (!input || Object.keys(input).length !== 2 || !FIELDS.includes(input.field) || !expected) {
      return json(res, 400, { error: "bad_arm", fields: FIELDS });
    }
    const mine = { id: randomBytes(16).toString("hex"), field: input.field, expected, acked: false, state: null, seq: -1, reports: 0, lastReportAt: 0, probe: 0 };
    trial = mine;
    tell(armEvent(mine.id));
    for (const resolve of waiting.splice(0)) resolve(mine.id);
    const deadline = Date.now() + ackMs;
    while (trial === mine && !mine.acked && Date.now() < deadline) await sleep(5);
    if (trial !== mine) return json(res, 409, { error: "stale_trial" });
    if (!mine.acked) {
      // Without a cleared page there is nothing to grade, so the trial is void.
      trial = null;
      return json(res, 503, { error: "page_not_ready" });
    }
    return json(res, 200, { ok: true, trial: mine.id });
  }

  async function report(req, res) {
    const state = parseReport(await body(req));
    if (!state) return json(res, 400, { error: "bad_report" });
    if (!trial || state.trial !== trial.id) return json(res, 409, { error: "stale_trial" });
    // A report already in flight cannot answer a probe we have yet to send.
    if (state.probe > trial.probe) return json(res, 409, { error: "unknown_probe" });
    if (state.seq <= trial.seq) return json(res, 409, { error: "stale_report" });
    trial.state = state;
    trial.seq = state.seq;
    trial.lastReportAt = Date.now();
    if (trial.acked) trial.reports += 1;
    else if (cleared(state)) trial.acked = true;
    return json(res, 200, { ok: true });
  }

  async function score(url, res) {
    const id = url.searchParams.get("trial");
    if (!isTrial(id)) return json(res, 400, { error: "bad_trial" });
    const mine = trial;
    if (!mine || mine.id !== id || !mine.acked) return json(res, 409, { error: "stale_trial" });
    // Keys already sent can still be on their way into the page: let it go quiet.
    const quiet = Date.now() + settleMs;
    while (trial === mine && Date.now() < quiet && Date.now() - mine.lastReportAt < quietMs) await sleep(5);
    // Then ask. A change that fired no event (a silent write) was never reported,
    // so the grade comes from what the page says it holds now, not from its last news.
    const probe = (mine.probe += 1);
    tell(`event: probe\ndata: ${JSON.stringify({ trial: id, probe })}\n\n`);
    const answer = Date.now() + settleMs;
    while (trial === mine && mine.state.probe < probe && Date.now() < answer) await sleep(5);
    if (trial !== mine) return json(res, 409, { error: "stale_trial" });
    if (mine.state.probe < probe) return json(res, 504, { error: "page_not_answering" });
    return json(res, 200, { trial: id, field: mine.field, ...evaluate(mine.field, mine.state, mine.expected), focus: mine.state.focus, reports: mine.reports });
  }

  const server = createServer(async (req, res) => {
    try {
      // Only this server's own page and a local driver may talk to it.
      if (req.headers.host !== new URL(origin).host) return json(res, 403, { error: "wrong_host" });
      if (req.headers.origin !== undefined && req.headers.origin !== origin) return json(res, 403, { error: "wrong_origin" });
      const url = new URL(req.url, origin);

      if (req.method === "GET") {
        if (url.pathname === "/health") return json(res, 200, { ok: true });
        if (url.pathname === "/score") return await score(url, res);
        if (url.pathname === "/events") {
          res.writeHead(200, { "content-type": "text/event-stream; charset=utf-8", "cache-control": "no-store", connection: "keep-alive" });
          pages.add(res);
          res.on("close", () => pages.delete(res));
          // A page that loads, or reloads, mid-trial still learns which trial is live.
          res.write(trial ? armEvent(trial.id) : ": ready\n\n");
          return undefined;
        }
        const file = files[url.pathname];
        if (!file) return json(res, 404, { error: "not_found" });
        const data = await readFile(path.join(root, file[0]));
        res.writeHead(200, { "content-type": file[1], "cache-control": "no-store" });
        return res.end(data);
      }

      if (req.method !== "POST") return json(res, 405, { error: "method_not_allowed" });
      // A JSON body cannot be sent cross-site without a preflight this server never grants.
      if (!/^application\/json\b/.test(req.headers["content-type"] ?? "")) return json(res, 415, { error: "json_only" });
      if (url.pathname === "/arm") return await arm(req, res);
      if (url.pathname === "/report") return await report(req, res);
      return json(res, 404, { error: "not_found" });
    } catch {
      return res.headersSent ? res.end() : json(res, 500, { error: "internal_error" });
    }
  });

  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", resolve);
  });
  const bound = server.address().port;
  origin = `http://127.0.0.1:${bound}`;
  return {
    port: bound,
    url: `${origin}/`,
    /** For tests playing the page: the id of the trial that is waiting for its cleared report. */
    armed: () => (trial && !trial.acked ? Promise.resolve(trial.id) : new Promise((resolve) => waiting.push(resolve))),
    close: () => new Promise((resolve) => {
      waiting = [];
      trial = null;
      server.close(() => resolve());
      server.closeAllConnections();
    }),
  };
}
