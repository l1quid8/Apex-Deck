#!/usr/bin/env node
// Stand-in model provider for the PR 0 signed-path baseline (SCHEMA.md sections 3 and 5).
//
// What it is for: Deck's real agent loop (custom OpenAI-compatible provider) drives the Dev helper
// against the throwaway baseline fixture, but the "model" is this script. Nothing goes to a real
// provider and nothing costs money. Each user turn plays one scripted trial:
//   1. call get_app_state with the script's window_id,
//   2. find the one row whose label equals the script's target in the returned reading and call
//      click with that reading's snapshot id and element number,
//   3. after the click result, reply with a short final text and stop.
// If the reading holds no match, or more than one, it never clicks and says the target was not
// found. It never invents an element number.
//
// Loopback only: it binds 127.0.0.1 and refuses any other host. Synthetic data only: the script
// carries the fixture's synthetic row labels (SCHEMA.md section 2). It needs no API key and ignores
// any key sent. It never logs headers, bodies, labels or anything from a reading.
//
// Example:
//   node computer-helper/bench/baseline/mock-provider.mjs --port 0 \
//     --script /tmp/pr0-lanes/11/script.json --log /tmp/pr0-lanes/11/provider.jsonl --delay-ms 0
// Script file:
//   {"trials":[{"target":"Hinge B-2210","window_id":"w-4711"}]}
// Optional per trial: "include_screenshot" (boolean) and "app" (passed through to get_app_state).
// A user message containing "trial <n>" plays trial n; otherwise the n-th user message plays trial n.
// In Deck, set the agent's base URL to http://127.0.0.1:<port>/v1 with no API key.
//
// Wire format, verified against the Deck adapter (crates/apex-adapters/src/...):
// - POST {base_url}/chat/completions for every non-api.openai.com base URL: openai.rs:413.
// - Deck always sends "stream": true with stream_options.include_usage: openai.rs:217. The
//   request carries "tools" and "tool_choice":"auto" only when the turn has tools: openai.rs:515-518.
// - SSE lines are "data: <json>" and the stream ends at "data: [DONE]": openai.rs:243-249.
//   Text comes from choices[0].delta.content, tool calls from choices[0].delta.tool_calls[] with
//   index, id, function.name and function.arguments pieces concatenated per index: openai.rs:261-289,
//   openai.rs:808-835. A call with no name is dropped: openai.rs:892.
// - After tool calls Deck appends {"role":"assistant","tool_calls":[...]} then one
//   {"role":"tool","tool_call_id","content":<text>} per call: openai.rs:623-652. Screenshots, when
//   sent, follow as a separate user message whose first text part starts "Computer image from tool
//   call": openai.rs:656-669. That message is not counted as a user turn here.
// - The computer tools are not offered one function each. A computer-only turn offers just
//   "mcp_list_tools" and "mcp_call"; mcp_call takes {"server","tool","arguments":{...}} with the
//   server enum listing "apex-computer": api_tools/mod.rs:303-316, mod.rs:401-415, computer.rs:5,
//   mcp.rs:8-9. Inputs outside "arguments" are refused: mod.rs:966-982. This script prefers a function
//   whose name ends in the tool name (e.g. "mcp__apex-computer__click") when one is offered, and
//   otherwise wraps the call in mcp_call.
// - The tool result text is the MCP content text parts joined by "\n": api_tools/mcp_client.rs:204-237.
// - GET {base}/models: Deck reads body.data[].id; "supports_tools" and "supports_vision" are read at
//   the top level of an entry: api_info.rs:107-113, api_info.rs:182-283, api_info.rs:388.
//   supports_vision false makes Deck ask get_app_state for no picture: mod.rs:987-989, openai.rs:438.
// - Reading format from computer-helper/spike/Sources/SpikeApp/AX.swift:464-466 (header lines
//   "snapshot: <id>", "app: ...", "window: ...") and AX.swift:370-372 (element lines
//   `<n>. <role> "<label>"[ value="<value>"] frame=x,y,w,h`), labels passed through oneLine
//   (AX.swift:155-158: newlines to spaces, double quotes to single, first 200 characters).
//   get_app_state returns that text plus notes: Server.swift:596-618. click takes snapshot and
//   element (integer from 1): Server.swift:785-803. window_id is "w-N" or N: SpikeCore/Screenshot.swift:81-83.
//
// Not verified:
// - The non-streaming JSON reply ("stream": false): Deck never sends it, so its shape follows the
//   public OpenAI chat.completion format only.
// - Whether the computer relay between Deck and the helper changes the reading text before Deck
//   sees it. Assumed to pass the helper's text through unchanged (relay code not read).
// - The chunk envelope fields Deck ignores (id, object, created, model, finish_reason) follow the
//   public OpenAI format; Deck's parser only reads the fields listed above.
// - No usage chunk is sent although Deck asks for one; Deck treats usage as optional (openai.rs:293).

import http from "node:http";
import fs from "node:fs";
import { performance } from "node:perf_hooks";
import { pathToFileURL } from "node:url";

export const LOOPBACK = "127.0.0.1";
const BODY_MAX = 64 * 1024 * 1024;
const COMPUTER_SERVERS = ["apex-computer", "apex_computer"];
const IMAGE_NOTE = "Computer image from tool call";

/// Same transform as AX.swift `oneLine`, so a label compares the way the helper prints it.
export function oneLine(s, limit = 200) {
  return Array.from(String(s)).slice(0, limit).join("").replace(/\n/g, " ").replace(/\r/g, " ").replace(/"/g, "'");
}

/// The snapshot id and numbered elements of one reading. Unnumbered lines are skipped.
export function parseReading(text) {
  const snap = /^snapshot: (\S+)\s*$/m.exec(text);
  const elements = [];
  for (const line of String(text).split("\n")) {
    const m = /^(\d+)\. ([^"\n]+?) "([^"\n]*)"(?: value="[^"\n]*")? frame=\S+\s*$/.exec(line);
    if (m) elements.push({ n: Number(m[1]), role: m[2], label: m[3] });
  }
  return { snapshot: snap ? snap[1] : null, elements };
}

/// The element number of the one row labelled exactly `target`, or null.
export function findTarget(reading, target) {
  const want = oneLine(target);
  const hits = reading.elements.filter((e) => e.label === want);
  return reading.snapshot && hits.length === 1 ? hits[0].n : null;
}

function textOf(content) {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) return content.map((p) => (p && typeof p.text === "string" ? p.text : "")).join("\n");
  return "";
}

function isImageNote(message) {
  return Array.isArray(message.content) && typeof message.content[0]?.text === "string" && message.content[0].text.startsWith(IMAGE_NOTE);
}

function nameMatches(name, tool) {
  if (name === tool) return 2;
  if (!name.endsWith(tool)) return 0;
  const before = name[name.length - tool.length - 1];
  return before && !/[A-Za-z0-9]/.test(before) ? 1 : 0;
}

/// How the request offers `tool`: a function of its own, or mcp_call on the computer server.
export function presentTool(tools, tool) {
  const fns = (Array.isArray(tools) ? tools : []).map((t) => t?.function).filter((f) => f && typeof f.name === "string");
  let best = null;
  for (const f of fns) {
    if (f.name === "mcp_call" || f.name === "mcp_list_tools") continue;
    const rank = nameMatches(f.name, tool);
    if (rank && (!best || rank > best.rank)) best = { rank, name: f.name };
  }
  if (best) return { name: best.name, wrap: null };
  const mcp = fns.find((f) => f.name === "mcp_call");
  if (!mcp) return null;
  const names = mcp.parameters?.properties?.server?.enum;
  const list = Array.isArray(names) ? names.filter((s) => typeof s === "string") : [];
  const server = list.find((s) => COMPUTER_SERVERS.includes(s)) ?? list.find((s) => s.includes("computer")) ?? "apex-computer";
  return { name: "mcp_call", wrap: server };
}

/// The logical tool behind an earlier call: its own name by suffix, or mcp_call's "tool".
function logicalTool(call) {
  const name = call?.function?.name ?? "";
  if (name === "mcp_call") {
    try { return JSON.parse(call.function.arguments || "{}").tool ?? ""; } catch { return ""; }
  }
  for (const t of ["get_app_state", "click"]) if (nameMatches(name, t)) return t;
  return name;
}

/// What to do next for this request: {tool, name, arguments} or {final}.
export function decide(body, script) {
  const messages = Array.isArray(body.messages) ? body.messages : [];
  const users = [];
  messages.forEach((m, i) => { if (m?.role === "user" && !isImageNote(m)) users.push(i); });
  if (!users.length) return { final: "No user turn to play." };
  const last = users[users.length - 1];
  const marker = /\btrial\s+(\d+)\b/i.exec(textOf(messages[last].content));
  const trialNo = marker ? Number(marker[1]) : users.length;
  const trial = script.trials?.[trialNo - 1];
  if (!trial || typeof trial.target !== "string") return { final: `No scripted trial ${trialNo}.` };

  // This turn's calls and results, after the latest user message.
  const calls = [];
  const results = new Map();
  for (const m of messages.slice(last + 1)) {
    if (m?.role === "assistant") for (const c of m.tool_calls ?? []) calls.push(c);
    if (m?.role === "tool") results.set(m.tool_call_id, textOf(m.content));
  }
  const offer = (tool, args) => {
    const how = presentTool(body.tools, tool);
    if (!how) return { final: "No computer tool was offered." };
    const payload = how.wrap ? { server: how.wrap, tool, arguments: args } : args;
    return { tool, name: how.name, arguments: JSON.stringify(payload) };
  };
  const prev = calls[calls.length - 1];
  if (!prev) {
    const args = {};
    if (trial.app !== undefined) args.app = trial.app;
    if (trial.window_id !== undefined) args.window_id = trial.window_id;
    if (trial.include_screenshot !== undefined) args.include_screenshot = trial.include_screenshot;
    return offer("get_app_state", args);
  }
  const kind = logicalTool(prev);
  if (calls.some((c) => logicalTool(c) === "click")) return { final: "Clicked the target row. Done." };
  if (kind === "get_app_state" && results.has(prev.id)) {
    const reading = parseReading(results.get(prev.id));
    const element = findTarget(reading, trial.target);
    if (element === null) return { final: "Target not found in the reading, so nothing was clicked." };
    return offer("click", { snapshot: reading.snapshot, element });
  }
  return { final: "Stopped: unexpected tool state." };
}

function openLog(path) {
  if (!path) return () => {};
  const fd = fs.openSync(path, "a");
  return (event) => fs.writeSync(fd, JSON.stringify(event) + "\n");
}

function isLoopbackPeer(addr) {
  return addr === "127.0.0.1" || addr === "::ffff:127.0.0.1";
}

/// Builds the server. Call `.listen(port, "127.0.0.1")`, or use `start()` which does so.
/// Options: script (object or path), log (path), delayMs, model, vision, host.
export function createServer(options = {}) {
  const host = options.host ?? LOOPBACK;
  if (host !== LOOPBACK) throw new Error(`refusing to bind ${host}: loopback 127.0.0.1 only`);
  const script = typeof options.script === "string" ? JSON.parse(fs.readFileSync(options.script, "utf8")) : (options.script ?? { trials: [] });
  const delayMs = Math.max(0, Number(options.delayMs ?? 0) | 0);
  const model = options.model ?? "mock-baseline";
  const vision = options.vision === true;
  const log = openLog(options.log);
  log({ ev: "start", delay_ms: delayMs });
  let n = 0;
  const stamp = () => ({ wall_ms: Date.now(), mono_ms: Math.round(performance.now() * 1000) / 1000 });

  const server = http.createServer((req, res) => {
    if (!isLoopbackPeer(req.socket.remoteAddress)) { res.writeHead(403).end(); return; }
    const path = (req.url ?? "").split("?")[0].replace(/\/+$/, "");
    if (req.method === "GET" && (path === "/v1/models" || path === "/models")) {
      const body = JSON.stringify({ object: "list", data: [{ id: model, object: "model", created: 0, owned_by: "mock", supports_tools: true, supports_vision: vision }] });
      res.writeHead(200, { "content-type": "application/json" }).end(body);
      return;
    }
    if (req.method !== "POST" || !(path === "/v1/chat/completions" || path === "/chat/completions")) {
      res.writeHead(404, { "content-type": "application/json" }).end(JSON.stringify({ error: { message: "not found" } }));
      return;
    }
    const chunks = [];
    let size = 0;
    let over = false;
    req.on("data", (c) => {
      size += c.length;
      if (size > BODY_MAX) over = true; else chunks.push(c);
    });
    req.on("end", () => {
      if (over) { res.writeHead(413, { "content-type": "application/json" }).end(JSON.stringify({ error: { message: "request too large" } })); return; }
      const at = stamp();
      let body;
      try {
        body = JSON.parse(Buffer.concat(chunks).toString("utf8"));
        if (!body || typeof body !== "object" || Array.isArray(body)) throw new Error("not an object");
      } catch {
        // Malformed requests are not model decisions, so they take no n and no log line.
        res.writeHead(400, { "content-type": "application/json" }).end(JSON.stringify({ error: { message: "malformed JSON body" } }));
        return;
      }
      const id = ++n;
      log({ ev: "request", ...at, n: id, bytes: size });
      let plan;
      try { plan = decide(body, script); } catch { plan = { final: "Stopped: could not read the request." }; }
      const tool = plan.final !== undefined ? "final" : plan.tool;
      res.on("finish", () => log({ ev: "done", ...stamp(), n: id, tool }));
      const created = Math.floor(Date.now() / 1000);
      const chatId = `chatcmpl-mock-${id}`;
      const callId = `call_mock_${id}`;
      setTimeout(() => {
        if (body.stream === true) {
          res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache", connection: "close" });
          const send = (delta, finish = null) => res.write(`data: ${JSON.stringify({ id: chatId, object: "chat.completion.chunk", created, model, choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`);
          send({ role: "assistant", content: "" });
          log({ ev: "first_delta", ...stamp(), n: id });
          if (plan.final !== undefined) {
            const cut = Math.ceil(plan.final.length / 2);
            send({ content: plan.final.slice(0, cut) });
            send({ content: plan.final.slice(cut) });
            send({}, "stop");
          } else {
            const cut = Math.ceil(plan.arguments.length / 2);
            send({ tool_calls: [{ index: 0, id: callId, type: "function", function: { name: plan.name, arguments: "" } }] });
            send({ tool_calls: [{ index: 0, function: { arguments: plan.arguments.slice(0, cut) } }] });
            send({ tool_calls: [{ index: 0, function: { arguments: plan.arguments.slice(cut) } }] });
            send({}, "tool_calls");
          }
          res.end("data: [DONE]\n\n");
          return;
        }
        const message = plan.final !== undefined
          ? { role: "assistant", content: plan.final }
          : { role: "assistant", content: null, tool_calls: [{ id: callId, type: "function", function: { name: plan.name, arguments: plan.arguments } }] };
        const out = JSON.stringify({ id: chatId, object: "chat.completion", created, model, choices: [{ index: 0, message, finish_reason: plan.final !== undefined ? "stop" : "tool_calls" }] });
        res.writeHead(200, { "content-type": "application/json" });
        log({ ev: "first_delta", ...stamp(), n: id });
        res.end(out);
      }, delayMs);
    });
  });
  const listen = server.listen.bind(server);
  // Whatever the caller asks, the socket only ever binds loopback.
  server.listen = (port = 0, h = LOOPBACK, ...rest) => {
    if (typeof h === "function") { rest.unshift(h); h = LOOPBACK; }
    if (h !== LOOPBACK) throw new Error(`refusing to bind ${h}: loopback 127.0.0.1 only`);
    return listen(port, LOOPBACK, ...rest);
  };
  return server;
}

function parseArgs(argv) {
  const out = {};
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const value = () => { if (i + 1 >= argv.length) throw new Error(`${a} needs a value`); return argv[++i]; };
    if (a === "--port") out.port = Number(value());
    else if (a === "--script") out.script = value();
    else if (a === "--log") out.log = value();
    else if (a === "--delay-ms") out.delayMs = Number(value());
    else if (a === "--model") out.model = value();
    else if (a === "--host") out.host = value();
    else if (a === "--vision") out.vision = true;
    else throw new Error(`unknown option ${a}`);
  }
  if (!Number.isInteger(out.port ?? 0) || (out.port ?? 0) < 0 || (out.port ?? 0) > 65535) throw new Error("--port must be 0 to 65535");
  if (out.delayMs !== undefined && !(Number.isFinite(out.delayMs) && out.delayMs >= 0)) throw new Error("--delay-ms must be 0 or more");
  return out;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  try {
    const args = parseArgs(process.argv.slice(2));
    const server = createServer(args);
    server.listen(args.port ?? 0, LOOPBACK, () => {
      process.stdout.write(`listening http://${LOOPBACK}:${server.address().port}\n`);
    });
    const stop = () => server.close(() => process.exit(0));
    process.on("SIGINT", stop);
    process.on("SIGTERM", stop);
  } catch (e) {
    process.stderr.write(`mock-provider: ${e.message}\n`);
    process.exit(2);
  }
}
