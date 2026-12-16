// Local-only fixture server. Binds 127.0.0.1, hashes everything on arrival and
// keeps only hashes in memory, so no typed value is ever written to disk.
//
// The page reports running totals; a reset records a baseline so every trial is
// graded on its own activity, not on everything since the browser opened.

import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { FIELDS, blankState, evaluate, expectedFor, sha256 } from "./score.mjs";

const root = path.dirname(fileURLToPath(import.meta.url));
const totals = { inputEvents: 0, submitCount: 0, submits: [] };
let base = { inputEvents: 0, submitCount: 0 };
let state = blankState();
let expected = { native: null, react: null, search: null };
let updated = Date.now();

const files = {
  "/index.html": ["pages/index.html", "text/html; charset=utf-8"],
  "/app.css": ["pages/app.css", "text/css; charset=utf-8"],
  "/dist/app.js": ["dist/app.js", "text/javascript; charset=utf-8"],
};

function json(res, code, payload) {
  const data = JSON.stringify(payload);
  res.writeHead(code, { "content-type": "application/json; charset=utf-8", "content-length": Buffer.byteLength(data), "cache-control": "no-store" });
  res.end(data);
}

async function body(req, limit = 64 * 1024) {
  const chunks = [];
  let size = 0;
  for await (const chunk of req) {
    size += chunk.length;
    if (size > limit) throw new Error("body_too_large");
    chunks.push(chunk);
  }
  return JSON.parse(Buffer.concat(chunks).toString("utf8") || "{}");
}

function grade(field) {
  return { field, ...evaluate(field, state, expected[field]), expected: expected[field], updatedAt: updated };
}

export async function start({ port = 0 } = {}) {
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    try {
      if (req.method === "GET") {
        if (url.pathname === "/health") return json(res, 200, { ok: true, port: server.address().port });
        if (url.pathname === "/fields") return json(res, 200, { fields: FIELDS, expected });
        if (url.pathname === "/state") return json(res, 200, { state, totals, expected, updatedAt: updated });
        if (url.pathname === "/score") {
          const field = url.searchParams.get("field");
          if (!FIELDS.includes(field)) return json(res, 400, { error: "unknown_field", fields: FIELDS });
          return json(res, 200, grade(field));
        }
        const file = files[url.pathname === "/" ? "/index.html" : url.pathname];
        if (!file) return json(res, 404, { error: "not_found" });
        const data = await readFile(path.join(root, file[0]));
        res.writeHead(200, { "content-type": file[1], "cache-control": "no-store" });
        return res.end(data);
      }

      if (req.method !== "POST") return json(res, 405, { error: "method_not_allowed" });

      if (url.pathname === "/state") {
        const input = await body(req);
        for (const field of FIELDS) {
          const value = input.values?.[field];
          if (typeof value === "string") state.values[field] = { len: [...value].length, hash: sha256(value) };
        }
        if (typeof input.reactState === "string") state.reactState = sha256(input.reactState);
        if (Number.isFinite(input.inputEvents)) totals.inputEvents = Math.max(totals.inputEvents, input.inputEvents);
        if (Number.isFinite(input.submitCount)) totals.submitCount = Math.max(totals.submitCount, input.submitCount);
        if (Array.isArray(input.submits)) totals.submits = input.submits.slice(-8).map((t) => ({ len: [...t].length, hash: sha256(t) }));
        if (typeof input.focus === "string" || input.focus === null) state.focus = input.focus;
        state.inputEvents = totals.inputEvents - base.inputEvents;
        state.submitCount = totals.submitCount - base.submitCount;
        state.submits = totals.submits;
        updated = Date.now();
        return json(res, 200, { ok: true });
      }

      if (url.pathname === "/reset") {
        const input = await body(req);
        const field = input.field;
        if (!FIELDS.includes(field)) return json(res, 400, { error: "unknown_field", fields: FIELDS });
        if (typeof input.text !== "string") return json(res, 400, { error: "text_required" });
        base = { inputEvents: totals.inputEvents, submitCount: totals.submitCount };
        state = blankState();
        state.values[field] = { len: 0, hash: sha256("") };
        state.reactState = sha256("");
        expected = { ...expected, [field]: expectedFor(input.text) };
        updated = Date.now();
        return json(res, 200, { ok: true, field, expected: expected[field], trial: input.trial ?? null });
      }

      return json(res, 404, { error: "not_found" });
    } catch (error) {
      return json(res, 400, { error: String(error?.message ?? error) });
    }
  });

  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", resolve);
  });
  const actual = server.address().port;
  return { server, port: actual, url: `http://127.0.0.1:${actual}/`, close: () => new Promise((r) => server.close(r)) };
}

// Run directly: node server.mjs [port]
if (import.meta.url === `file://${process.argv[1]}`) {
  const { url } = await start({ port: Number(process.argv[2] ?? 0) });
  console.log(url);
}
