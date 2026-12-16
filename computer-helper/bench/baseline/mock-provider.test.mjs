// Tests for mock-provider.mjs. In-process, 127.0.0.1 only, ephemeral port, synthetic data only.
// Run: node --test computer-helper/bench/baseline/mock-provider.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { createServer, parseReading, findTarget } from "./mock-provider.mjs";

const LABELS = ["Bracket A-1042", "Bracket A-1077", "Clamp A-1190", "Hinge B-2210", "Hinge B-2218", "Latch C-3301",
  "Latch C-3355", "Spring D-4409", "Washer E-5507", "Spacer F-6012", "Gasket G-7120", "Rivet H-8031"];

// Deck's computer-only tool list (api_tools/mod.rs:401-415, kept to mcp_* by mod.rs:312-314).
const MCP_TOOLS = [
  { type: "function", function: { name: "mcp_list_tools", description: "x", parameters: { type: "object", properties: { server: { type: "string", enum: ["apex-computer"] } }, required: ["server"] } } },
  { type: "function", function: { name: "mcp_call", description: "x", parameters: { type: "object", properties: { server: { type: "string", enum: ["apex-computer"] }, tool: { type: "string" }, arguments: { type: "object" }, timeout_seconds: { type: "integer" } }, required: ["server", "tool"] } } },
];
// A client that offers each MCP tool as its own function.
const DIRECT_TOOLS = ["get_app_state", "click", "click_point", "read_screen"].map((name) => ({ type: "function", function: { name: `mcp__apex-computer__${name}`, parameters: { type: "object" } } }));

/// A reading in the AX.swift `Snapshot.output` format, rows in the given order.
function reading(order, { snapshot = "3F2A9C1E-7B44-4D0A-9E51-0C6D2B8A1F37", extra = [] } = {}) {
  const lines = [
    `snapshot: ${snapshot}`,
    "app: dev.apexdeck.baselinefixture.00000000-0000-4000-8000-000000000000",
    `window: "UCU baseline inventory" frame=120,80,480,640`,
    `1. AXWindow "UCU baseline inventory" frame=120,80,480,640`,
    `2. AXStaticText "" value="none" frame=140,100,200,18`,
  ];
  order.forEach((row, i) => lines.push(`${i + 3}. AXButton "${LABELS[row]}" frame=140,${130 + i * 32},200,28`));
  extra.forEach((l, i) => lines.push(`${order.length + 3 + i}. ${l}`));
  return lines.join("\n") + "\nscreenshot: skipped (include_screenshot is false)";
}

async function withServer(options, fn) {
  const server = createServer(options);
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const base = `http://127.0.0.1:${server.address().port}`;
  try { return await fn(base); } finally { await new Promise((resolve) => server.close(resolve)); }
}

/// Parse an SSE reply the way openai.rs:243-289 and 808-835 do.
function parseSse(text) {
  let content = "";
  let done = false;
  const calls = [];
  const lines = [];
  for (const line of text.split("\n")) {
    if (!line.startsWith("data:")) continue;
    const data = line.slice(5).trim();
    lines.push(data);
    if (data === "[DONE]") { done = true; continue; }
    const delta = JSON.parse(data).choices?.[0]?.delta ?? {};
    if (typeof delta.content === "string") content += delta.content;
    for (const c of delta.tool_calls ?? []) {
      const call = (calls[c.index] ??= { id: "", name: "", arguments: "" });
      if (c.id) call.id = c.id;
      if (c.function?.name) call.name = c.function.name;
      call.arguments += c.function?.arguments ?? "";
    }
  }
  return { content, calls, done, lines };
}

async function chat(base, body) {
  const res = await fetch(`${base}/v1/chat/completions`, { method: "POST", headers: { "content-type": "application/json", authorization: "Bearer ignored" }, body: JSON.stringify({ model: "mock-baseline", stream: true, stream_options: { include_usage: true }, tool_choice: "auto", ...body }) });
  assert.equal(res.status, 200);
  assert.match(res.headers.get("content-type"), /text\/event-stream/);
  return parseSse(await res.text());
}

/// Runs one trial the way Deck's loop does (openai.rs:623-652). Returns each step's reply.
async function playTrial(base, { tools = MCP_TOOLS, user = "trial 1", history = [], readingText }) {
  const messages = [{ role: "system", content: "You are a test agent." }, ...history, { role: "user", content: user }];
  const steps = [];
  for (let round = 0; round < 4; round++) {
    const reply = await chat(base, { messages, tools });
    steps.push(reply);
    if (!reply.calls.length) break;
    messages.push({ role: "assistant", content: reply.content, tool_calls: reply.calls.map((c) => ({ id: c.id, type: "function", function: { name: c.name, arguments: c.arguments } })) });
    for (const c of reply.calls) {
      const args = JSON.parse(c.arguments);
      const tool = c.name === "mcp_call" ? args.tool : c.name.split("__").pop();
      messages.push({ role: "tool", tool_call_id: c.id, content: tool === "get_app_state" ? readingText : "clicked; change=changed" });
    }
  }
  return steps;
}

const SCRIPT = { trials: [
  { target: "Hinge B-2210", window_id: "w-4711" },
  { target: "Hinge B-2218", window_id: "w-4711" },
  { target: "Rivet H-8031", window_id: 4711 },
] };

test("models endpoint lists one tool-capable text model", async () => {
  await withServer({ script: SCRIPT }, async (base) => {
    for (const p of ["/v1/models", "/models"]) {
      const res = await fetch(base + p);
      assert.equal(res.status, 200);
      const body = await res.json();
      assert.equal(body.object, "list");
      assert.equal(body.data.length, 1);
      assert.equal(body.data[0].id, "mock-baseline");
      assert.equal(body.data[0].supports_tools, true);
      assert.equal(body.data[0].supports_vision, false);
    }
  });
});

test("full three-step trial over streaming through mcp_call", async () => {
  const order = [7, 3, 11, 0, 4, 9, 1, 5, 10, 2, 8, 6];
  await withServer({ script: SCRIPT }, async (base) => {
    const steps = await playTrial(base, { readingText: reading(order) });
    assert.equal(steps.length, 3);
    for (const s of steps) { assert.equal(s.done, true); assert.equal(s.lines.at(-1), "[DONE]"); }
    const [observe, click, final] = steps;
    assert.equal(observe.calls.length, 1);
    assert.equal(observe.calls[0].name, "mcp_call");
    assert.deepEqual(JSON.parse(observe.calls[0].arguments), { server: "apex-computer", tool: "get_app_state", arguments: { window_id: "w-4711" } });
    assert.equal(click.calls[0].name, "mcp_call");
    // Row 3 is the 2nd button, element 4 (window 1, status 2, buttons from 3).
    assert.deepEqual(JSON.parse(click.calls[0].arguments), { server: "apex-computer", tool: "click", arguments: { snapshot: "3F2A9C1E-7B44-4D0A-9E51-0C6D2B8A1F37", element: 4 } });
    assert.notEqual(observe.calls[0].id, click.calls[0].id);
    assert.equal(final.calls.length, 0);
    assert.match(final.content, /Clicked/);
  });
});

test("tools offered one function each are matched by suffix", async () => {
  await withServer({ script: SCRIPT }, async (base) => {
    const steps = await playTrial(base, { tools: DIRECT_TOOLS, readingText: reading([3, 4, 0]) });
    assert.equal(steps[0].calls[0].name, "mcp__apex-computer__get_app_state");
    assert.deepEqual(JSON.parse(steps[0].calls[0].arguments), { window_id: "w-4711" });
    assert.equal(steps[1].calls[0].name, "mcp__apex-computer__click");
    assert.deepEqual(JSON.parse(steps[1].calls[0].arguments), { snapshot: "3F2A9C1E-7B44-4D0A-9E51-0C6D2B8A1F37", element: 3 });
    assert.equal(steps.length, 3);
  });
});

test("not found: no click, final text says so", async () => {
  await withServer({ script: SCRIPT }, async (base) => {
    const steps = await playTrial(base, { readingText: reading([0, 1, 2, 4, 5]) });
    assert.equal(steps.length, 2);
    assert.equal(steps[1].calls.length, 0);
    assert.match(steps[1].content, /not found/);
    // An error reply instead of a reading also never clicks.
    const failed = await playTrial(base, { readingText: "app_has_no_window" });
    assert.equal(failed.length, 2);
    assert.match(failed[1].content, /not found/);
  });
});

test("two rows with the same label count as not found", async () => {
  await withServer({ script: SCRIPT }, async (base) => {
    const steps = await playTrial(base, { readingText: reading([3, 4], { extra: [`AXButton "Hinge B-2210" frame=1,2,3,4`] }) });
    assert.equal(steps.length, 2);
    assert.match(steps[1].content, /not found/);
  });
});

test("near-identical rows pick the exact one", async () => {
  const order = [4, 3, 8];
  const text = reading(order);
  assert.equal(findTarget(parseReading(text), "Hinge B-2210"), 4);
  assert.equal(findTarget(parseReading(text), "Hinge B-2218"), 3);
  assert.equal(findTarget(parseReading(text), "Hinge B-221"), null);
  await withServer({ script: SCRIPT }, async (base) => {
    const one = await playTrial(base, { user: "trial 1", readingText: text });
    assert.equal(JSON.parse(one[1].calls[0].arguments).arguments.element, 4);
    // Trial 2 by position: the second user message in the thread.
    const history = [{ role: "user", content: "go" }, { role: "assistant", content: "Clicked the target row. Done." }];
    const two = await playTrial(base, { user: "go", history, readingText: text });
    assert.equal(JSON.parse(two[1].calls[0].arguments).arguments.element, 3);
    // Trial 3 passes an integer window_id through unchanged.
    const three = await playTrial(base, { user: "trial 3", readingText: reading([11]) });
    assert.deepEqual(JSON.parse(three[0].calls[0].arguments).arguments, { window_id: 4711 });
  });
});

test("non-loopback bind is refused", () => {
  for (const host of ["0.0.0.0", "::", "localhost", "192.168.1.10"]) {
    assert.throws(() => createServer({ host }), /loopback/);
  }
  const server = createServer({});
  assert.throws(() => server.listen(0, "0.0.0.0"), /loopback/);
  assert.equal(server.listening, false);
});

test("log has start then request, first_delta, done in order, with no labels", async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "mock-provider-"));
  const log = path.join(dir, "provider.jsonl");
  try {
    await withServer({ script: SCRIPT, log, delayMs: 30 }, async (base) => {
      await playTrial(base, { readingText: reading([3, 4, 0]) });
    });
    const raw = fs.readFileSync(log, "utf8");
    for (const label of LABELS) assert.ok(!raw.includes(label), "label leaked into log");
    for (const word of ["snapshot", "UCU", "AXButton", "apex-computer", "w-4711", "authorization", "Bearer"]) assert.ok(!raw.includes(word), `${word} leaked into log`);
    const events = raw.trim().split("\n").map((l) => JSON.parse(l));
    assert.deepEqual(events[0], { ev: "start", delay_ms: 30 });
    const rest = events.slice(1);
    assert.equal(rest.length, 9);
    const tools = ["get_app_state", "click", "final"];
    for (let i = 0; i < 3; i++) {
      const [req, first, done] = rest.slice(i * 3, i * 3 + 3);
      assert.deepEqual([req.ev, first.ev, done.ev], ["request", "first_delta", "done"]);
      for (const e of [req, first, done]) {
        assert.equal(e.n, i + 1);
        assert.equal(typeof e.wall_ms, "number");
        assert.equal(typeof e.mono_ms, "number");
      }
      assert.ok(req.bytes > 0);
      assert.deepEqual(Object.keys(req).sort(), ["bytes", "ev", "mono_ms", "n", "wall_ms"]);
      assert.deepEqual(Object.keys(first).sort(), ["ev", "mono_ms", "n", "wall_ms"]);
      assert.deepEqual(Object.keys(done).sort(), ["ev", "mono_ms", "n", "tool", "wall_ms"]);
      assert.equal(done.tool, tools[i]);
      assert.ok(first.mono_ms - req.mono_ms >= 25, "delay applied before the first delta");
      assert.ok(req.mono_ms <= first.mono_ms && first.mono_ms <= done.mono_ms);
    }
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("malformed JSON gets a 400 and the server stays up", async () => {
  await withServer({ script: SCRIPT }, async (base) => {
    for (const body of ["{not json", "[1,2]", ""]) {
      const res = await fetch(`${base}/v1/chat/completions`, { method: "POST", headers: { "content-type": "application/json" }, body });
      assert.equal(res.status, 400);
      await res.text();
    }
    const res = await fetch(`${base}/v1/models`);
    assert.equal(res.status, 200);
    const steps = await playTrial(base, { readingText: reading([3]) });
    assert.equal(steps.length, 3);
  });
});

test("non-streaming request gets a plain chat.completion", async () => {
  await withServer({ script: SCRIPT }, async (base) => {
    const res = await fetch(`${base}/v1/chat/completions`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ model: "mock-baseline", messages: [{ role: "user", content: "trial 1" }], tools: MCP_TOOLS }) });
    assert.equal(res.status, 200);
    const body = await res.json();
    assert.equal(body.object, "chat.completion");
    assert.equal(body.choices[0].finish_reason, "tool_calls");
    assert.equal(body.choices[0].message.tool_calls[0].function.name, "mcp_call");
  });
});
