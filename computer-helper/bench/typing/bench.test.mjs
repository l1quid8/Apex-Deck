// Scoring, fixture-server and sweeper tests. They run in the normal suite: no
// browser, no app, no Accessibility permission. The server tests bind a loopback
// port and play the page's part with fetch; the sweeper tests only ever touch
// folders they made themselves.

import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { FIELDS, evaluate, expectedFor, parseReport, sha256 } from "./score.mjs";
import { start } from "./server.mjs";

const EMPTY = sha256("");
const held = (text = "", inputs = 0) => ({ len: text.length, hash: sha256(text), inputs });

/** What the page reports for one trial. `over` replaces whole fields. */
function report(over = {}) {
  return {
    trial: "a".repeat(32),
    seq: 1,
    fields: {
      native: held(),
      react: { ...held(), state: { len: 0, hash: EMPTY } },
      search: held(),
      ...over.fields,
    },
    submits: over.submits ?? [],
    submitCount: over.submitCount ?? (over.submits ?? []).length,
    focus: over.focus ?? null,
    probe: over.probe ?? 0,
  };
}
const reactHeld = (text, inputs, state = text) => ({ ...held(text, inputs), state: { len: state.length, hash: sha256(state) } });

// -- scoring -----------------------------------------------------------------

test("typing that reaches the app passes on each field", () => {
  const text = "Deck-3f9a-1-sample-🌍é";
  const expected = expectedFor(text);
  assert.deepEqual(evaluate("native", report({ fields: { native: held(text, 4) } }), expected), { pass: true, reasons: [] });
  assert.deepEqual(evaluate("react", report({ fields: { react: reactHeld(text, 4) } }), expected), { pass: true, reasons: [] });
  const searched = report({ fields: { search: held(text, 4) }, submits: [expected] });
  assert.deepEqual(evaluate("search", searched, expected), { pass: true, reasons: [] });
});

test("a value the field never heard about is not a pass", () => {
  const text = "copper-lantern-118";
  const result = evaluate("native", report({ fields: { native: held(text, 0) } }), expectedFor(text));
  assert.deepEqual(result, { pass: false, reasons: ["no_input_events"] });
});

test("another field's input event cannot stand in for the target's", () => {
  // The false pass from the PR #276 review: the target shows the text but got no
  // event, while a different field did. A page-wide counter called that a pass.
  const text = "copper-lantern-118";
  const state = report({ fields: { native: held(text, 0), search: held("", 1) } });
  const result = evaluate("native", state, expectedFor(text));
  assert.equal(result.pass, false);
  assert.deepEqual(result.reasons, ["no_input_events", "other_field_changed"]);
});

test("text that lands in a different field fails the target", () => {
  const text = "hollow-saddle-902";
  const result = evaluate("native", report({ fields: { react: reactHeld(text, 3) } }), expectedFor(text));
  assert.deepEqual(result.reasons, ["no_input_events", "dom_value_mismatch", "other_field_changed"]);
  // Stray text in the app's own copy counts too, even if the box looks empty.
  const hidden = evaluate("native", report({ fields: { native: held(text, 2), react: reactHeld("", 0, "x") } }), expectedFor(text));
  assert.deepEqual(hidden.reasons, ["other_field_changed"]);
});

test("a React field whose own copy is stale fails", () => {
  const text = "copper-lantern-118";
  const result = evaluate("react", report({ fields: { react: reactHeld(text, 1, "") } }), expectedFor(text));
  assert.deepEqual(result, { pass: false, reasons: ["react_state_stale"] });
});

test("the search field needs exactly one submit, of the right text", () => {
  const text = "pocket-grain-330";
  const expected = expectedFor(text);
  const typed = { fields: { search: held(text, 4) } };
  assert.deepEqual(evaluate("search", report(typed), expected).reasons, ["no_submit"]);
  const twice = report({ ...typed, submits: [expected, expected] });
  assert.deepEqual(evaluate("search", twice, expected).reasons, ["submit_repeated"]);
  const wrong = report({ ...typed, submits: [expectedFor("hollow-saddle-902")] });
  assert.deepEqual(evaluate("search", wrong, expected).reasons, ["submitted_value_mismatch"]);
  // An early Return submits the half-typed query even though the field ends up right.
  const early = report({ ...typed, submits: [expectedFor("pocket")] });
  assert.deepEqual(evaluate("search", early, expected).reasons, ["submitted_value_mismatch"]);
});

test("typing into a plain field must not submit the form", () => {
  const text = "meadow-gravel-441";
  const state = report({ fields: { native: held(text, 4) }, submits: [expectedFor("")] });
  assert.deepEqual(evaluate("native", state, expectedFor(text)).reasons, ["unexpected_submit"]);
});

test("missing state, expectation or field fails instead of passing", () => {
  assert.deepEqual(evaluate("native", null, expectedFor("x")), { pass: false, reasons: ["no_state"] });
  assert.deepEqual(evaluate("native", report(), null), { pass: false, reasons: ["no_expectation"] });
  assert.deepEqual(evaluate("address", report(), expectedFor("x")), { pass: false, reasons: ["unknown_field"] });
});

test("a report is lengths, hashes and counts, and nothing else", () => {
  assert.ok(parseReport(report()));
  const tamper = (edit) => { const r = report(); edit(r); return parseReport(r); };
  // Raw text where a hash belongs is refused, so typed text cannot reach the server.
  assert.equal(tamper((r) => { r.fields.native.hash = "maple-river-204"; }), null);
  assert.equal(tamper((r) => { r.fields.native.value = "maple-river-204"; }), null);
  assert.equal(tamper((r) => { r.submits = ["maple-river-204"]; r.submitCount = 1; }), null);
  assert.equal(tamper((r) => { r.note = "maple-river-204"; }), null);
  assert.equal(tamper((r) => { r.focus = "maple-river-204"; }), null);
  assert.equal(tamper((r) => { r.trial = "not a trial id"; }), null);
  assert.equal(tamper((r) => { r.fields.native.inputs = -1; }), null);
  assert.equal(tamper((r) => { delete r.fields.react.state; }), null);
  assert.equal(tamper((r) => { delete r.fields.search; }), null);
  assert.equal(tamper((r) => { r.submitCount = 3; }), null, "the list and the count must agree");
  assert.equal(tamper((r) => { r.probe = "1"; }), null);
  assert.equal(parseReport(null), null);
  assert.equal(parseReport("maple-river-204"), null);
});

// -- fixture server ----------------------------------------------------------

/** Plays the page: follows the server's events and reports what a test tells it to hold. */
class Page {
  clears = true;
  constructor(url, { answers = true } = {}) { this.url = url; this.answers = answers; }
  async open() {
    const stream = await fetch(`${this.url}events`);
    this.contentType = stream.headers.get("content-type");
    this.reader = stream.body.getReader();
    this.first = new TextDecoder().decode((await this.reader.read()).value);
    this.feed(this.first);
    this.pump();
    return this;
  }
  async pump() {
    try {
      for (;;) {
        const { done, value } = await this.reader.read();
        if (done) return;
        this.feed(new TextDecoder().decode(value));
      }
    } catch { /* the test closed the stream */ }
  }
  feed(text) {
    for (const block of text.split("\n\n")) {
      const [, event, data] = /^event: (\w+)\ndata: (.*)$/.exec(block) ?? [];
      if (!event) continue;
      const message = JSON.parse(data);
      if (event === "arm") {
        this.trial = message.trial; this.seq = 0; this.probe = 0;
        if (this.clears) this.held = {};
        if (this.answers) this.send().catch(() => {});
      } else if (event === "probe" && message.trial === this.trial) {
        this.probe = message.probe;
        if (this.answers) this.send().catch(() => {});
      }
    }
  }
  /** The page now holds this; it says so, as the real one does on every change. */
  hold(over) { this.held = over; return this.send(); }
  send(as = {}) {
    const body = { ...report({ ...this.held, probe: this.probe }), trial: this.trial, seq: (this.seq += 1), ...as };
    return fetch(`${this.url}report`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  }
  close() { return this.reader.cancel(); }
}

// Waits that should succeed get plenty of room, so a slow machine cannot fail them;
// only the tests that expect a timeout ask for a short one.
async function fixture(t, options = {}) {
  const server = await start({ quietMs: 20, ...options });
  t.after(() => server.close());
  const post = (path, body, headers = { "content-type": "application/json" }) =>
    fetch(`${server.url}${path}`, { method: "POST", headers, body: JSON.stringify(body) });
  const arm = async (field, text) => {
    const res = await post("arm", { field, expected: expectedFor(text) });
    return { status: res.status, ...(await res.json()) };
  };
  const score = async (trial) => {
    const res = await fetch(`${server.url}score?trial=${trial}`);
    return { status: res.status, ...(await res.json()) };
  };
  const page = await new Page(server.url).open();
  t.after(() => page.close());
  return { server, page, post, arm, score };
}

test("a trial is graded only on its own reports", async (t) => {
  const { page, arm, score } = await fixture(t);
  const first = (await arm("native", "maple-river-204")).trial;
  await page.hold({ fields: { native: held("maple-river-204", 3) } });
  assert.equal((await score(first)).pass, true);

  // The next trial is armed. A late report from the trial before must not count.
  const second = (await arm("native", "copper-lantern-118")).trial;
  const late = await page.send({ trial: first, fields: report({ fields: { native: held("copper-lantern-118", 3) } }).fields });
  assert.equal(late.status, 409);
  const graded = await score(second);
  assert.equal(graded.pass, false);
  assert.deepEqual(graded.reasons, ["no_input_events", "dom_value_mismatch"]);
  // And the finished trial can no longer be asked about.
  assert.equal((await score(first)).error, "stale_trial");
});

test("the grade is taken from what the page holds when asked", async (t) => {
  // A silent write fires no event, so the page has no reason to report it. The
  // probe makes the page say what it holds anyway: the value is right, and the
  // only thing wrong is that the app was never told.
  const { page, arm, score } = await fixture(t);
  const trial = (await arm("native", "maple-river-204")).trial;
  page.held = { fields: { native: held("maple-river-204", 0) } };
  const graded = await score(trial);
  assert.deepEqual(graded.reasons, ["no_input_events"]);
});

test("a page that stops answering is an error, not a grade", async (t) => {
  const { page, arm, score } = await fixture(t, { settleMs: 200 });
  const trial = (await arm("native", "maple-river-204")).trial;
  await page.hold({ fields: { native: held("maple-river-204", 3) } });
  page.answers = false;
  const graded = await score(trial);
  assert.equal(graded.status, 504);
  assert.equal(graded.error, "page_not_answering");
  assert.equal(graded.pass, undefined);
});

test("an older report cannot overwrite a newer one", async (t) => {
  const { page, arm, score } = await fixture(t);
  const trial = (await arm("native", "maple-river-204")).trial;
  await page.hold({ fields: { native: held("maple-river-204", 3) } });
  const stale = await page.send({ seq: 1, fields: report({ fields: { native: held("maple", 1) } }).fields });
  assert.equal(stale.status, 409);
  assert.equal((await score(trial)).pass, true);
});

test("arming fails when the page does not answer with a cleared state", async (t) => {
  const { page, arm } = await fixture(t, { ackMs: 200 });
  page.answers = false;
  const silent = await arm("native", "maple-river-204");
  assert.equal(silent.status, 503);
  assert.equal(silent.error, "page_not_ready");

  // A page that still holds the last trial's text has not cleared either.
  page.answers = true;
  page.clears = false;
  page.held = { fields: { native: held("left-over", 0) } };
  assert.equal((await arm("native", "maple-river-204")).status, 503);
});

test("the server refuses raw text, other origins and unknown routes", async (t) => {
  const { server, page, post, arm } = await fixture(t);
  const trial = (await arm("native", "maple-river-204")).trial;
  const raw = await page.send({ fields: { native: { value: "maple-river-204" } } });
  assert.equal(raw.status, 400);
  assert.equal((await post("arm", { field: "native", text: "maple-river-204" })).status, 400);
  const good = { ...report(), trial, seq: 99 };
  assert.equal((await post("report", good, { "content-type": "application/json", origin: "https://example.com" })).status, 403);
  assert.equal((await post("report", good, { "content-type": "text/plain" })).status, 415);
  assert.equal((await fetch(`${server.url}state`)).status, 404);
  assert.equal((await fetch(`${server.url}score?trial=${"b".repeat(32)}`)).status, 409);
  assert.equal((await post("report", good)).status, 200, "the same report is accepted when it is sent properly");
});

test("the page is told about the trial that is armed", async (t) => {
  const { server, page, arm } = await fixture(t);
  assert.match(page.contentType, /^text\/event-stream/);
  const trial = (await arm("react", "maple-river-204")).trial;
  assert.equal(page.trial, trial);
  // A page that loads mid-trial learns of it at once.
  const late = await new Page(server.url, { answers: false }).open();
  t.after(() => late.close());
  assert.equal(late.first, `event: arm\ndata: ${JSON.stringify({ trial })}\n\n`);
});

test("every field can be armed, and an untouched page never passes", async (t) => {
  const { arm, score } = await fixture(t);
  for (const field of FIELDS) {
    const graded = await score((await arm(field, "maple-river-204")).trial);
    assert.equal(graded.field, field);
    assert.equal(graded.pass, false);
  }
});

// -- the sweeper -------------------------------------------------------------

const sweep = fileURLToPath(new URL("./sweep.mjs", import.meta.url));
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function eventually(check, ms = 10000) {
  const end = Date.now() + ms;
  while (!check() && Date.now() < end) await pause(50);
  return check();
}

test("a run killed outright still has its temp folder removed, and only its own", { skip: process.platform === "win32" }, async (t) => {
  const mine = mkdtempSync(path.join(tmpdir(), "ucu-typing-bench-"));
  const theirs = mkdtempSync(path.join(tmpdir(), "ucu-typing-bench-"));
  t.after(() => { for (const folder of [mine, theirs]) rmSync(folder, { recursive: true, force: true }); });
  writeFileSync(path.join(mine, "rows.jsonl"), "{}\n");
  // Stands in for run.mjs: starts the sweeper the same way, then waits to be killed.
  const runner = spawn(process.execPath, ["-e", `
    const { spawn } = require("node:child_process");
    const sweeper = spawn(process.execPath, [process.argv[1], process.argv[2]], { detached: true, stdio: ["pipe", "ignore", "ignore"] });
    sweeper.unref();
    console.log("up");
    setInterval(() => {}, 1000);
  `, sweep, mine], { stdio: ["ignore", "pipe", "inherit"] });
  t.after(() => runner.kill("SIGKILL"));
  await once(runner.stdout, "data");
  // While the runner is alive the sweeper leaves the folder alone.
  await pause(400);
  assert.ok(existsSync(mine));
  runner.kill("SIGKILL");
  assert.ok(await eventually(() => !existsSync(mine)), "the killed run's folder is removed");
  assert.ok(existsSync(theirs), "another run's folder is not touched");
});

test("the sweeper refuses a folder that is not a run's own temp folder", async (t) => {
  // Both are folders this test made, so a broken check could only ever cost these.
  const stray = mkdtempSync(path.join(tmpdir(), "not-a-bench-"));
  const nested = path.join(stray, "ucu-typing-bench-abc123");
  mkdirSync(nested);
  t.after(() => rmSync(stray, { recursive: true, force: true }));
  for (const folder of [stray, nested]) {
    const sweeper = spawn(process.execPath, [sweep, folder], { stdio: ["pipe", "ignore", "ignore"] });
    sweeper.stdin.end();
    const [code] = await once(sweeper, "exit");
    assert.equal(code, 2, folder);
  }
  assert.ok(existsSync(nested));
});
