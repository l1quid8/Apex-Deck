// Scoring, page-bookkeeping, fixture-server and sweeper tests. They run in the
// normal suite: no browser, no app, no Accessibility permission. The page tests
// run the page's own bookkeeping (pages/trial.mjs) with no DOM. The server tests
// bind a loopback port and play the page's part with fetch; the sweeper tests
// only ever touch folders they made themselves.

import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { SUBMITS_KEPT, createTrial, digest, held as hashedInPage } from "./pages/trial.mjs";
import { FIELDS, cleared, evaluate, expectedFor, parseHeld, parseReport, sha256 } from "./score.mjs";
import { start } from "./server.mjs";
import { parseTrial, tally } from "./tally.mjs";

const EMPTY = sha256("");
/**
 * One field as the page reports it: what it shows, how many input events it fired, and
 * what the last of them carried. Unless a test says otherwise the last event carried
 * everything the field shows, which is what typing does.
 */
const held = (text = "", inputs = 0, heard = text) =>
  ({ len: text.length, hash: sha256(text), inputs, lastInput: inputs ? expectedFor(heard) : null });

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
const reactHeld = (text, inputs, state = text, heard = text) => ({ ...held(text, inputs, heard), state: { len: state.length, hash: sha256(state) } });
/**
 * One submit as the page reports it: what the form sent, and what the search field's last
 * input event had carried by then. Unless a test says otherwise the two are the same text.
 */
const sent = (text, heard = text) => ({ sent: expectedFor(text), heard: heard === null ? null : expectedFor(heard) });

// -- scoring -----------------------------------------------------------------

test("typing that reaches the app passes on each field", () => {
  const text = "Deck-3f9a-1-sample-🌍é";
  const expected = expectedFor(text);
  assert.deepEqual(evaluate("native", report({ fields: { native: held(text, 4) } }), expected), { pass: true, reasons: [] });
  assert.deepEqual(evaluate("react", report({ fields: { react: reactHeld(text, 4) } }), expected), { pass: true, reasons: [] });
  const searched = report({ fields: { search: held(text, 4) }, submits: [sent(text)] });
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

test("a field told only part of the text fails, whatever it ends up showing", () => {
  // The false pass from the PR #277 review. The field's input event carried the first 16
  // units, the rest was written with no event, and the field ends up showing all of it.
  // The app was only ever told the first 16.
  const text = "Deck-3f9a-1-sample-🌍é";
  const expected = expectedFor(text);
  const part = text.slice(0, 16);
  const native = evaluate("native", report({ fields: { native: held(text, 1, part) } }), expected);
  assert.deepEqual(native, { pass: false, reasons: ["input_value_mismatch"] });
  // React heard the same event, so its copy is the part as well.
  const react = evaluate("react", report({ fields: { react: reactHeld(text, 1, part, part) } }), expected);
  assert.deepEqual(react, { pass: false, reasons: ["input_value_mismatch", "react_state_stale"] });
  // A Return afterwards sends what the field shows. The form is right and the app's own picture is not.
  const search = evaluate("search", report({ fields: { search: held(text, 1, part) }, submits: [sent(text, part)] }), expected);
  assert.deepEqual(search, { pass: false, reasons: ["input_value_mismatch", "submit_before_input"] });
});

test("a form sent before the app had heard the text fails, even if it hears it afterwards", () => {
  // The text is written with no event, Return sends it, and only then does an input event
  // carry it. Everything ends up right. But at the moment of the submit the app had heard
  // nothing, and an app that sends its own copy of the query would have sent the old one:
  // the failure first seen in the Brave address bar.
  const text = "pocket-grain-330";
  const expected = expectedFor(text);
  const late = evaluate("search", report({ fields: { search: held(text, 1) }, submits: [sent(text, null)] }), expected);
  assert.deepEqual(late, { pass: false, reasons: ["submit_before_input"] });
  // The same when it had heard only part of it by then.
  const partly = evaluate("search", report({ fields: { search: held(text, 2) }, submits: [sent(text, "pocket")] }), expected);
  assert.deepEqual(partly, { pass: false, reasons: ["submit_before_input"] });
});

test("the last input event is the one that counts", () => {
  const text = "copper-lantern-118";
  const expected = expectedFor(text);
  // Many events, as typing fires: only the last has to carry the whole text.
  assert.equal(evaluate("native", report({ fields: { native: held(text, 18) } }), expected).pass, true);
  // An event after the right one, carrying something else, leaves the app wrong
  // even if the right text is then put back with no event.
  const undone = evaluate("native", report({ fields: { native: held(text, 19, `${text}x`) } }), expected);
  assert.deepEqual(undone.reasons, ["input_value_mismatch"]);
  // No event at all is its own reason, and the only one given.
  assert.deepEqual(evaluate("native", report({ fields: { native: held(text, 0) } }), expected).reasons, ["no_input_events"]);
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
  const twice = report({ ...typed, submits: [sent(text), sent(text)] });
  assert.deepEqual(evaluate("search", twice, expected).reasons, ["submit_repeated"]);
  // The form sent something else, though the field had heard the right text.
  const wrong = report({ ...typed, submits: [sent("hollow-saddle-902", text)] });
  assert.deepEqual(evaluate("search", wrong, expected).reasons, ["submitted_value_mismatch"]);
  // An early Return submits the half-typed query even though the field ends up right.
  const early = report({ ...typed, submits: [sent("pocket")] });
  assert.deepEqual(evaluate("search", early, expected).reasons, ["submitted_value_mismatch", "submit_before_input"]);
});

test("typing into a plain field must not submit the form", () => {
  const text = "meadow-gravel-441";
  const state = report({ fields: { native: held(text, 4) }, submits: [sent("", null)] });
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

test("what an input event carried is reported as a length and hash, or not at all", () => {
  const text = "maple-river-204";
  const typed = () => report({ fields: { native: held(text, 3), react: reactHeld(text, 3), search: held(text, 3) } });
  assert.deepEqual(parseReport(typed()).fields.native.lastInput, expectedFor(text));
  assert.equal(parseReport(report()).fields.native.lastInput, null);
  const tamper = (edit) => { const r = typed(); edit(r); return parseReport(r); };
  for (const field of FIELDS) {
    // Raw text where the hash belongs, or in place of the pair, is refused.
    assert.equal(tamper((r) => { r.fields[field].lastInput = text; }), null, field);
    assert.equal(tamper((r) => { r.fields[field].lastInput.hash = text; }), null, field);
    assert.equal(tamper((r) => { r.fields[field].lastInput.value = text; }), null, field);
    assert.equal(tamper((r) => { delete r.fields[field].lastInput; }), null, field);
    // Events with nothing carried, or something carried with no event, cannot both be true.
    assert.equal(tamper((r) => { r.fields[field].lastInput = null; }), null, field);
    assert.equal(tamper((r) => { r.fields[field].inputs = 0; }), null, field);
  }
});

test("a submit is what the form sent and what the field had heard by then, and nothing else", () => {
  const text = "maple-river-204";
  const submitted = (edit) => {
    const r = report({ fields: { search: held(text, 3) }, submits: [sent(text)] });
    edit(r);
    return parseReport(r);
  };
  assert.deepEqual(submitted(() => {}).submits, [sent(text)]);
  assert.deepEqual(submitted((r) => { r.submits = [sent(text, "maple")]; }).submits, [sent(text, "maple")]);
  // Raw text, a bare pair or a missing part is refused.
  assert.equal(submitted((r) => { r.submits = [text]; }), null);
  assert.equal(submitted((r) => { r.submits = [expectedFor(text)]; }), null);
  assert.equal(submitted((r) => { r.submits[0].sent = text; }), null);
  assert.equal(submitted((r) => { r.submits[0].heard = text; }), null);
  assert.equal(submitted((r) => { delete r.submits[0].heard; }), null);
  assert.equal(submitted((r) => { r.submits[0].query = text; }), null);
  // A field that fired no event cannot have been heard from by the time of a submit.
  assert.equal(submitted((r) => { r.fields.search = held(text, 0); }), null);
  assert.ok(submitted((r) => { r.fields.search = held(text, 0); r.submits = [sent(text, null)]; }));
});

test("a length and a hash that cannot both be true are refused", () => {
  assert.deepEqual(parseHeld({ len: 0, hash: EMPTY }), { len: 0, hash: EMPTY });
  assert.equal(parseHeld({ len: 0, hash: sha256("x") }), null, "nothing, with the hash of something");
  assert.equal(parseHeld({ len: 3, hash: EMPTY }), null, "something, with the hash of nothing");
  assert.equal(parseHeld({ len: 1.5, hash: sha256("x") }), null);
  assert.equal(parseHeld({ len: 1, hash: sha256("x").toUpperCase() }), null);
  assert.equal(parseHeld({ len: 1, hash: sha256("x"), text: "x" }), null);
});

// -- the page's bookkeeping ---------------------------------------------------

const A = "a".repeat(32);
const B = "b".repeat(32);
/** What the fields hold when a report is taken; a test changes the part it is about. */
const shows = (over = {}) => ({ values: { native: "", react: "", search: "", ...over.values }, state: over.state ?? "", focus: over.focus ?? null });
const reported = async (page, over) => digest(page.snapshot(shows(over)));

test("the page hashes text the same way the scoring does", async () => {
  for (const text of ["", "maple-river-204", "Deck-3f9a-1-sample-🌍é"]) {
    assert.deepEqual(await hashedInPage(text), expectedFor(text), JSON.stringify(text));
  }
});

test("a field that heard part of the text and was then written to silently fails", async () => {
  // The same false pass, through the page's own reporting and the real scoring: one input
  // event while the field held 16 units, then the rest of the text with no event.
  const text = "Deck-3f9a-1-sample-🌍é";
  const part = text.slice(0, 16);
  const reasons = { native: ["input_value_mismatch"], react: ["input_value_mismatch", "react_state_stale"], search: ["input_value_mismatch", "submit_before_input"] };
  for (const field of FIELDS) {
    const page = createTrial();
    page.arm(A);
    page.input(field, part);
    if (field === "search") page.submit(text);
    // The report is taken afterwards, when the field shows everything.
    const state = parseReport(await reported(page, { values: { [field]: text }, state: field === "react" ? part : "" }));
    assert.deepEqual(state.fields[field].lastInput, expectedFor(part), `${field}: the value is the one the event carried`);
    assert.deepEqual({ len: state.fields[field].len, hash: state.fields[field].hash }, expectedFor(text), `${field}: the field shows all of it`);
    assert.deepEqual(evaluate(field, state, expectedFor(text)), { pass: false, reasons: reasons[field] }, field);
  }
});

test("the page notes what the search field had heard at the moment of each submit", async () => {
  const text = "pocket-grain-330";
  const page = createTrial();
  page.arm(A);
  // Written with no event and sent; the event carrying the text only comes afterwards.
  page.submit(text);
  page.input("search", text);
  const state = parseReport(await reported(page, { values: { search: text } }));
  assert.deepEqual(state.submits, [{ sent: expectedFor(text), heard: null }]);
  assert.deepEqual(evaluate("search", state, expectedFor(text)), { pass: false, reasons: ["submit_before_input"] });

  // Typed, then sent: the field had heard all of it.
  page.arm(B);
  page.input("search", "pocket");
  page.input("search", text);
  page.submit(text);
  const typed = parseReport(await reported(page, { values: { search: text } }));
  assert.deepEqual(typed.submits, [{ sent: expectedFor(text), heard: expectedFor(text) }]);
  assert.deepEqual(evaluate("search", typed, expectedFor(text)), { pass: true, reasons: [] });
});

test("typing that the page hears in full passes through its own reporting", async () => {
  const text = "Deck-3f9a-1-sample-🌍é";
  for (const field of FIELDS) {
    const page = createTrial();
    page.arm(A);
    // One event per unit, each carrying the text so far, as typing does.
    for (let end = 1; end <= text.length; end += 1) page.input(field, text.slice(0, end));
    if (field === "search") page.submit(text);
    const state = parseReport(await reported(page, { values: { [field]: text }, state: field === "react" ? text : "", focus: field }));
    assert.equal(state.fields[field].inputs, text.length);
    assert.deepEqual(evaluate(field, state, expectedFor(text)), { pass: true, reasons: [] }, field);
  }
});

test("each field keeps its own last input", async () => {
  const page = createTrial();
  page.arm(A);
  page.input("native", "maple");
  page.input("search", "river");
  page.input("native", "maple-river");
  const state = parseReport(await reported(page, { values: { native: "maple-river", search: "river" } }));
  assert.deepEqual(state.fields.native.lastInput, expectedFor("maple-river"));
  assert.deepEqual(state.fields.search.lastInput, expectedFor("river"));
  assert.equal(state.fields.react.lastInput, null);
  assert.deepEqual([state.fields.native.inputs, state.fields.react.inputs, state.fields.search.inputs], [2, 0, 1]);
  // An event that carried nothing (the field was emptied) is still an event.
  page.input("search", "");
  const emptied = parseReport(await reported(page, { values: { native: "maple-river" } }));
  assert.deepEqual(emptied.fields.search.lastInput, { len: 0, hash: EMPTY });
  assert.equal(emptied.fields.search.inputs, 2);
});

test("a new trial starts with nothing heard, counted or submitted", async () => {
  const page = createTrial();
  assert.equal(page.id, null);
  page.arm(A);
  for (const field of FIELDS) page.input(field, "maple-river-204");
  page.submit("maple-river-204");
  assert.equal(page.probe({ trial: A, probe: 2 }), true);
  const before = parseReport(await reported(page, { values: { native: "maple-river-204" } }));
  assert.equal(cleared(before), false);
  assert.equal(before.probe, 2);

  page.arm(B);
  assert.equal(page.id, B);
  const after = parseReport(await reported(page));
  assert.equal(after.trial, B);
  assert.equal(after.seq, 1, "reports are numbered from the start of their own trial");
  assert.equal(after.probe, 0);
  assert.equal(cleared(after), true);
  for (const field of FIELDS) assert.equal(after.fields[field].lastInput, null, field);
});

test("a probe for another trial is not answered", () => {
  const page = createTrial();
  page.arm(A);
  assert.equal(page.probe({ trial: B, probe: 5 }), false);
  assert.equal(page.probe({ trial: A, probe: 3 }), true);
  // A probe arriving late cannot wind the number back.
  assert.equal(page.probe({ trial: A, probe: 1 }), true);
  assert.equal(page.snapshot(shows()).probe, 3);
});

test("only lengths, hashes and counts leave the page", async () => {
  const text = "maple-river-204";
  const page = createTrial();
  page.arm(A);
  page.input("react", text);
  page.input("search", text);
  for (let n = 0; n < SUBMITS_KEPT + 3; n += 1) page.submit(text);
  const body = await reported(page, { values: { react: text, search: text }, state: text, focus: "search" });
  const state = parseReport(body);
  assert.ok(state, "the page's own report is one the server accepts");
  assert.equal(JSON.stringify(body).includes("maple"), false, "the text itself is nowhere in it");
  // The count is exact; only the first few submitted values are kept.
  assert.equal(state.submitCount, SUBMITS_KEPT + 3);
  assert.equal(state.submits.length, SUBMITS_KEPT);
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

test("a page cannot answer a grading probe before it is sent", async (t) => {
  const { page, arm, score } = await fixture(t, { settleMs: 200 });
  const { trial } = await arm("native", "sample");
  page.answers = false;
  const early = await page.send({ probe: 1, fields: report({ fields: { native: held("sample", 1) } }).fields });
  assert.equal(early.status, 409);
  assert.equal((await score(trial)).error, "page_not_answering");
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
  // Nor has one that emptied its fields but still carries what the last trial's events said.
  page.held = { fields: { native: held("", 2, "left-over") } };
  assert.equal((await arm("native", "maple-river-204")).status, 503);
  page.held = { fields: { search: { ...held(), lastInput: expectedFor("left-over") } } };
  assert.equal((await arm("native", "maple-river-204")).status, 503);
  // Cleared properly, the same page is accepted.
  page.clears = true;
  assert.equal((await arm("native", "maple-river-204")).status, 200);
});

test("the server fails a field that heard only part of the text", async (t) => {
  const { page, arm, score } = await fixture(t);
  const text = "Deck-3f9a-1-sample-🌍é";
  const part = text.slice(0, 16);
  const trial = (await arm("native", text)).trial;
  // The event is reported as it happens: 16 units heard, 16 showing.
  await page.hold({ fields: { native: held(part, 1) } });
  // Then the rest is written with no event, so the page says nothing until it is asked.
  page.held = { fields: { native: held(text, 1, part) } };
  const graded = await score(trial);
  assert.equal(graded.pass, false);
  assert.deepEqual(graded.reasons, ["input_value_mismatch"]);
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

// -- adding a cell up ---------------------------------------------------------

/** One trial as the driver reports it: typed, and the page agreed, unless a test says otherwise. */
const ran = (over = {}) => ({ trial: 1, declined: null, pass: true, reasons: [], cautions: [], front: [], toolMs: 20, readMs: 10, readRetries: {}, ...over });
const failed = (reasons, over = {}) => ran({ pass: false, reasons, ...over });

test("every trial ends exactly one way: passed, failed or refused", () => {
  const cell = tally([
    ran(),
    ran(),
    failed(["no_submit"]),
    ran({ declined: "human_input_detected", toolMs: null }),
    // Refused, though the text went in all the same.
    ran({ declined: "stale_snapshot", toolMs: null }),
    failed(["dom_value_mismatch"], { declined: "stale_snapshot", toolMs: null }),
  ]);
  assert.equal(cell.trials, 6);
  assert.equal(cell.passed, 2);
  assert.deepEqual(cell.reasons, { no_submit: 1 });
  assert.deepEqual(cell.refused, { human_input_detected: 1, stale_snapshot: 2 });
  // A refusal is never a pass, whatever the page holds; the text going in anyway is counted apart.
  assert.equal(cell.refusedLanded, 2);
  assert.equal(cell.failed, 1);
  assert.equal(cell.passed + cell.failed + Object.values(cell.refused).reduce((a, b) => a + b, 0), cell.trials);
});

test("a refusal after full input still records delivery when Return never arrives", () => {
  const text = "sample-search";
  const refused = (search, submits = []) => ran({
    ...evaluate("search", report({ fields: { search }, submits }), expectedFor(text)),
    declined: "field_focus_changed", toolMs: null,
  });
  const delivered = held(text, 2);
  const cell = tally([
    refused(delivered),
    refused(delivered, [sent(text), sent(text)]),
    refused(held(text, 1, "sample")),
    refused(held(text, 0)),
    refused(held("sample", 1)),
  ]);
  assert.equal(cell.refusedLanded, 2);
  assert.deepEqual(cell.refused, { field_focus_changed: 5 });
  assert.equal(cell.passed, 0);
  assert.equal(cell.failed, 0);
});

test("a failure says whether the helper gave any sign of it", () => {
  const cell = tally([
    failed(["no_submit"], { cautions: ["no_visible_change"] }),
    failed(["no_submit"], { cautions: ["no_visible_change"] }),
    failed(["no_submit", "input_value_mismatch"]),
    ran({ cautions: ["no_visible_change"] }),
  ]);
  assert.deepEqual(cell.reasons, { no_submit: 3, input_value_mismatch: 1 });
  assert.deepEqual(cell.flagged.failed, { no_visible_change: 2 });
  // The worst kind: the helper said nothing was wrong.
  assert.equal(cell.failedSilently, 1);
  assert.equal(cell.failed, 3);
  // A caution on a trial that worked is a false alarm.
  assert.deepEqual(cell.flagged.passed, { no_visible_change: 1 });
  assert.equal(cell.passed, 1);
});

test("times are medians over the calls that returned, and readings over every trial", () => {
  const cell = tally([
    ran({ toolMs: 30, readMs: 5 }),
    ran({ toolMs: 10, readMs: 7 }),
    ran({ toolMs: 20, readMs: 9 }),
    ran({ declined: "stale_snapshot", toolMs: null, readMs: 100 }),
  ]);
  assert.equal(cell.toolP50Ms, 20);
  assert.equal(cell.toolMaxMs, 30);
  assert.equal(cell.readP50Ms, 8);
  const pair = tally([ran({ toolMs: 10 }), ran({ toolMs: 13 })]);
  assert.equal(pair.toolP50Ms, 11.5);
  // With no call that returned there is no tool time to give.
  const refused = tally([ran({ declined: "stale_snapshot", toolMs: null })]);
  assert.equal(refused.toolP50Ms, undefined);
  assert.equal(refused.toolMaxMs, undefined);
  assert.equal(refused.readP50Ms, 10);
});

test("notes about the front app and repeated readings are counted on every trial", () => {
  const cell = tally([
    ran({ front: ["another_app_came_forward", "front_app_restored"], readRetries: { field_not_in_reading: 2 } }),
    failed(["no_submit"], { front: ["bench_window_came_forward"], readRetries: { field_not_in_reading: 1, stale_snapshot: 1 } }),
    ran({ declined: "stale_snapshot", toolMs: null, front: ["another_app_came_forward"] }),
  ]);
  assert.deepEqual(cell.front, { another_app_came_forward: 2, front_app_restored: 1, bench_window_came_forward: 1 });
  assert.deepEqual(cell.readRetries, { field_not_in_reading: 3, stale_snapshot: 1 });
});

test("a cell with no trials is not a result", () => {
  assert.throws(() => tally([]), /no trials/);
});

test("a trial row is names, counts and times, and nothing else", () => {
  assert.deepEqual(parseTrial(ran()), ran());
  assert.deepEqual(parseTrial(failed(["no_submit"], { cautions: ["no_visible_change"] })), failed(["no_submit"], { cautions: ["no_visible_change"] }));
  const refused = ran({ declined: "screenshot_requires_macOS_14_2", toolMs: null });
  assert.deepEqual(parseTrial(refused), refused);
  const tamper = (edit) => { const row = ran(); edit(row); return parseTrial(row); };
  // Free text has no place to ride: a reply's words, or what was typed, is refused.
  assert.equal(tamper((r) => { r.declined = "the person used Notes during this action"; r.toolMs = null; }), null);
  assert.equal(tamper((r) => { r.cautions = ["no_visible_change: the window looked the same"]; }), null);
  assert.equal(tamper((r) => { r.front = ["Notes came to the front"]; }), null);
  assert.equal(tamper((r) => { r.readRetries = { "maple river": 1 }; }), null);
  assert.equal(tamper((r) => { r.text = "maple-river-204"; }), null);
  // The parts have to agree with each other.
  assert.equal(tamper((r) => { r.pass = false; }), null, "a failure gives its reasons");
  assert.equal(tamper((r) => { r.reasons = ["no_submit"]; }), null, "a pass has none");
  assert.equal(tamper((r) => { r.declined = "stale_snapshot"; }), null, "a refused call has no time");
  assert.equal(tamper((r) => { r.toolMs = null; }), null, "a call that returned has one");
  assert.equal(tamper((r) => { r.trial = 0; }), null);
  assert.equal(tamper((r) => { r.readMs = -1; }), null);
  assert.equal(tamper((r) => { r.readRetries = { stale_snapshot: 0 }; }), null);
  assert.equal(tamper((r) => { delete r.front; }), null);
  assert.equal(parseTrial(null), null);
  assert.equal(parseTrial("no_submit"), null);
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
