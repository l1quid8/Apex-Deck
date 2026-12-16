// Summarizer tests. Synthetic lines only: no helper, no fixture, no files outside memory.

import test from "node:test";
import assert from "node:assert/strict";
import {
  OUTCOMES, cell, derive, joinSigned, main, parse, parseResult, percentile, stats, summarize, toMarkdown,
} from "./summarize.mjs";

/** A clean correct b02 trial; times in seconds on uptime. `t` and the rest override. */
function line(over = {}) {
  const base = 1000 + (over.trial ?? 1);
  const t = {
    t0: base, t1: base + 0.010, t1_cb: base + 0.040, t2: base + 0.050, t3: base + 0.060, t5: base + 0.160,
    t6: base + 0.170, t7: base + 0.230, t1r: base + 0.180, t8: base + 0.300, t8_up: base + 0.330, t8_last: base + 0.340,
    t9: base + 0.302, t10: base + 0.310, t11: base + 0.700,
  };
  return {
    v: 1, tier: "inproc", arm: "b02", trial: 1, seed: 1, target: 3, delay_ms: 0, change: true, blink: false,
    mode: "background", outcome: "correct", code: null, polls: 0, change_seen: "changed", note: "none",
    spans_ms: { call_click: 500, input_prepare: 60, primer: 100, click_hold: 40, observe_baseline: 30, fixed_wait: 250,
      poll_wait: 0, observe_after: 10, restore: 5 },
    ...over, t: { ...t, ...over.t },
  };
}
const result = (over) => parseResult(line(over));
const kinds = (r) => derive(r).defects.map((d) => d.kind + (d.pair ? `:${d.pair}` : ""));

test("percentile: empty, one sample, nearest rank", () => {
  assert.equal(percentile([], 50), null);
  assert.equal(percentile([7], 50), 7);
  assert.equal(percentile([7], 95), 7);
  assert.equal(percentile([1, 2, 3, 4], 50), 2);
  assert.equal(percentile(Array.from({ length: 20 }, (_, i) => i + 1), 95), 19);
  assert.equal(percentile(Array.from({ length: 100 }, (_, i) => i + 1), 95), 95);
});

test("stats: p95 withheld below 20 samples, nulls skipped, one decimal", () => {
  assert.deepEqual(stats([]), { n: 0, p50: null, p95: null, max: null });
  assert.deepEqual(stats([null, 3.14159]), { n: 1, p50: 3.1, p95: null, p95_note: "n<20", max: 3.1 });
  const nineteen = stats(Array.from({ length: 19 }, (_, i) => i));
  assert.equal(nineteen.p95, null);
  assert.equal(nineteen.n, 19);
  const twenty = stats(Array.from({ length: 20 }, (_, i) => i));
  assert.equal(twenty.p95, 18);
  assert.equal(twenty.p95_note, undefined);
});

test("markdown prints n/a for p95 under 20 samples", () => {
  const md = toMarkdown(summarize([result()]));
  assert.match(md, /n\/a \(n<20\)/);
  assert.match(md, /nearest-rank/);
});

test("parse: raw and BASELINE lines, other lines ignored, bad prefixed lines counted", () => {
  const text = [
    "Test Case '-[SpikeAppTests.Baseline testB02]' started.",
    `BASELINE ${JSON.stringify(line({ trial: 1 }))}`,
    `   BASELINE ${JSON.stringify(line({ trial: 2 }))}`,
    JSON.stringify(line({ trial: 3 })),
    "BASELINE {not json",
    `BASELINE ${JSON.stringify({ ...line(), arm: "b99" })}`,
    `BASELINE ${JSON.stringify({ ...line(), t: { ...line().t, t8: "soon" } })}`,
    "{broken raw",
    JSON.stringify({ v: 1, seq: 4, tool: "click", outcome: "ok", marks: [] }),
    "BASELINEX {}",
    "",
  ].join("\n");
  const out = parse(text);
  assert.deepEqual(out.results.map((r) => r.trial), [1, 2, 3]);
  assert.equal(out.bad_prefixed, 3);
  assert.equal(out.bad_json, 1);
  assert.match(toMarkdown(summarize(out.results, out)), /3 starting `BASELINE`, 1 other/);
});

test("null times are never read as 0", () => {
  const r = result({ t: { t9: null, t10: null, t1: null } });
  assert.equal(r.t.t9, null);
  const { figures, defects } = derive(r);
  assert.equal(figures.target_to_click, null);
  assert.equal(figures.app_latency, null);
  assert.equal(figures.obs_age_model, null);
  assert.equal(defects.length, 0, "a missing mark is not out of order");
  const report = summarize([r, result({ trial: 2 })]);
  assert.equal(report.groups[0].figures.target_to_click.n, 1);
  assert.equal(report.groups[0].figures.dispatch.n, 2);
});

test("derived figures are the right mark differences", () => {
  const { figures } = derive(result());
  assert.equal(Math.round(figures.dispatch), 300);
  assert.equal(Math.round(figures.target_to_click), 302);
  assert.equal(Math.round(figures.obs_age_model), 290);
  assert.equal(Math.round(figures.obs_age_reval), 120);
  assert.equal(Math.round(figures.delivery), 2);
  assert.equal(Math.round(figures.app_latency), 8);
  assert.equal(Math.round(figures.verify_delay), 390);
  assert.equal(Math.round(figures.verified_cycle), 700);
  assert.equal(Math.round(figures.decision), 100);
  assert.equal(Math.round(figures.pre_input), 130);
  assert.equal(Math.round(figures.post_input), 360);
});

test("defect: premature verification", () => {
  assert.deepEqual(kinds(result({ t: { t11: 1001.305 } })), ["premature_verification:t10>t11"]);
});

test("defect: every out-of-order pair is named, skipping missing marks", () => {
  assert.deepEqual(kinds(result({ t: { t1: 1000.9 } })).filter((k) => k.startsWith("out")), ["out_of_order:t0>t1"]);
  assert.deepEqual(kinds(result({ t: { t1: 1001.055 } })), ["out_of_order:t1>t2"]);
  assert.deepEqual(kinds(result({ t: { t3: null, t5: null, t6: 1001.040 } })), ["out_of_order:t2>t6"]);
  assert.deepEqual(kinds(result({ t: { t8_up: 1001.290 } })), ["out_of_order:t8>t8_up"]);
  assert.deepEqual(kinds(result({ t: { t8_last: 1001.320 } })), ["out_of_order:t8_up>t8_last"]);
  assert.deepEqual(kinds(result({ t: { t9: 1001.297 } })), ["out_of_order:t8>t9"]);
  assert.deepEqual(kinds(result({ t: { t10: 1001.301 } })), ["out_of_order:t9>t10"]);
  assert.deepEqual(kinds(result({ t: { t7: 1001.301 } })), ["out_of_order:t7>t8"]);
});

test("t9 up to 2 ms before t8 is in order and kept; more than 2 ms is a defect", () => {
  const near = result({ t: { t9: 1001.300 - 0.00003 } });
  assert.deepEqual(kinds(near), []);
  assert.deepEqual(kinds(result({ t: { t9: 1001.300 - 0.0019 } })), []);
  assert.deepEqual(kinds(result({ t: { t9: 1001.300 - 0.0021 } })), ["out_of_order:t8>t9"]);
  // The slack is for that pair only.
  assert.deepEqual(kinds(result({ t: { t8_up: 1001.2995 } })), ["out_of_order:t8>t8_up"]);
  const report = summarize([near, result({ trial: 2 })]);
  assert.equal(report.groups[0].excluded_timing, 0);
  assert.equal(report.groups[0].figures.delivery.n, 2);
  assert.equal(report.groups[0].figures.delivery.p50, 0);
  assert.match(toMarkdown(report), /t9 up to 2 ms before t8 counts as in order/);
});

test("outside events: counted per group, odd values listed as worth a look, never defects", () => {
  const rows = [
    result({ trial: 1, outside_events: 2 }),
    result({ trial: 2, outside_events: 2 }),
    result({ trial: 3, outside_events: 3 }),
    result({ trial: 4 }),
    result({ trial: 5, mode: "foreground", outside_events: 0 }),
    result({ trial: 6, mode: "foreground", outside_events: 2 }),
  ];
  assert.equal(parseResult({ ...line(), outside_events: -1 }), null);
  assert.equal(parseResult({ ...line(), outside_events: "2" }), null);
  const report = summarize(rows);
  const [bg, fg] = report.groups;
  assert.deepEqual(bg.outside_events, { 2: 2, 3: 1 });
  assert.equal(bg.outside_unknown, 1);
  assert.deepEqual(fg.outside_events, { 0: 1, 2: 1 });
  assert.deepEqual(report.worth_a_look.map((w) => [w.trial, w.mode, w.value, w.expected]),
    [[3, "background", 3, 2], [6, "foreground", 2, 0]]);
  assert.equal(report.defects.length, 0);
  const md = toMarkdown(report);
  assert.match(md, /\| inproc b02 background \| 2: 2, 3: 1, unknown: 1 \|/);
  assert.match(md, /Worth a look, not defects: .* \(2\)/);
  assert.match(md, /\| inproc \| b02 \| 0 \| foreground \| 6 \| 1 \| 2 \| 0 \|/);
});

test("defect: wrong window, wrong target, focus moved", () => {
  assert.deepEqual(kinds(result({ outcome: "wrong_window", t: { t9: null, t10: null } })), ["wrong_window"]);
  assert.deepEqual(kinds(result({ outcome: "wrong_target", t: { t9: null, t10: null } })), ["wrong_target"]);
  assert.deepEqual(kinds(result({ focus_moved: true })), ["focus_moved"]);
});

test("defect: false positive on no-change and blink-only trials, false negative on change trials", () => {
  const still = { change: false, t: { t9: null, t10: null } };
  assert.deepEqual(kinds(result({ arm: "b03_nochange", ...still, change_seen: "changed" })), ["false_positive"]);
  assert.deepEqual(kinds(result({ arm: "b03_blink", blink: true, ...still, change_seen: "changed" })), ["false_positive"]);
  assert.deepEqual(kinds(result({ arm: "b03_nochange", ...still, change_seen: "unchanged" })), []);
  assert.deepEqual(kinds(result({ arm: "b03_delay", change_seen: "unchanged" })), ["false_negative"]);
  assert.deepEqual(kinds(result({ arm: "b03_delay", change_seen: "unchecked" })), []);
});

test("summary: every outcome counted, timing defects left out of percentiles and counted", () => {
  const rows = [
    result({ trial: 1 }),
    result({ trial: 2, t: { t11: 1002.305 } }),
    result({ trial: 3, outcome: "refused", code: "point_outside_window", t: { t8: null, t8_up: null, t8_last: null, t9: null, t10: null } }),
    result({ trial: 4, outcome: "wrong_window", t: { t9: null, t10: null } }),
  ];
  const report = summarize(rows);
  const g = report.groups[0];
  assert.equal(g.trials, 4);
  assert.deepEqual(Object.keys(g.outcomes), OUTCOMES);
  assert.equal(g.outcomes.correct, 2);
  assert.equal(g.outcomes.refused, 1);
  assert.equal(g.outcomes.wrong_window, 1);
  assert.equal(g.correct.n, 4);
  assert.equal(g.excluded_timing, 1);
  assert.equal(g.figures.verified_cycle.n, 3);
  assert.equal(g.figures.target_to_click.n, 1);
  assert.deepEqual(report.defects.map((d) => [d.trial, d.kind]), [[2, "premature_verification"], [4, "wrong_window"]]);
});

test("summary: b03_delay split by delay, breakdown with remainder and polls", () => {
  const rows = [250, 250, 1000].map((delay, i) => result({
    arm: "b03_delay", trial: i + 1, delay_ms: delay, polls: delay === 1000 ? 4 : 1,
    spans_ms: { ...line().spans_ms, poll_wait: delay === 1000 ? 800 : 0, call_click: delay === 1000 ? 1400 : 500 },
  }));
  rows.push(result({ arm: "b03_delay", trial: 4, delay_ms: 250, polls: null, spans_ms: { call_click: 500 } }));
  const report = summarize(rows);
  assert.deepEqual(report.groups.map((g) => g.delay_ms), [250, 1000]);
  const [short, long] = report.breakdown;
  assert.equal(short.trials, 3);
  assert.equal(short.parts.unexplained.n, 2, "a trial with unknown parts stays out of the remainder");
  assert.equal(short.parts.unexplained.p50, 5);
  assert.deepEqual(short.polls, { 1: 2 });
  assert.equal(short.polls_unknown, 1);
  assert.equal(long.parts.unexplained.p50, 105);
  const md = toMarkdown(report);
  assert.match(md, /\| inproc b03_delay 1000 ms background \| 1 \| 1400\.0 \|/);
  assert.match(md, /1: 2, unknown: 1/);
});

test("--arm filters, --json gives data", () => {
  const files = { a: [line({ trial: 1 }), line({ trial: 2, arm: "b03_blink", blink: true })].map((x) => `BASELINE ${JSON.stringify(x)}`).join("\n") };
  const json = JSON.parse(main(["a", "--json", "--arm", "b03_blink"], (f) => files[f]));
  assert.equal(json.trials, 1);
  assert.equal(json.groups[0].arm, "b03_blink");
  assert.equal(json.method, "nearest-rank");
  assert.throws(() => main(["a", "--arm", "<script>"], (f) => files[f]), /--arm must be one of/);
});

test("hostile strings never reach the output", () => {
  const evil = "<img src=x onerror=alert(1)>|`rm -rf`|\n# heading";
  const rows = [
    `BASELINE ${JSON.stringify(line({ code: evil, mode: evil, note: evil, change_seen: evil, seed: evil, trial: 1 }))}`,
    `BASELINE ${JSON.stringify({ ...line({ trial: 2 }), extra: evil, [evil]: 1, spans_ms: { [evil]: 5, call_click: 4 } })}`,
    `BASELINE ${JSON.stringify({ ...line({ trial: 3 }), arm: evil })}`,
    `BASELINE ${evil}`,
  ].join("\n");
  const parsed = parse(rows);
  assert.equal(parsed.results.length, 2);
  for (const out of [toMarkdown(summarize(parsed.results, parsed)), JSON.stringify(summarize(parsed.results, parsed))]) {
    for (const piece of ["<img", "onerror", "rm -rf", "# heading", "alert"]) assert.ok(!out.includes(piece), piece);
  }
  const r = parsed.results[0];
  assert.equal(r.code, "other");
  assert.equal(r.mode, "other");
  assert.equal(r.note, "other");
  assert.equal(r.seed, null);
  assert.equal(cell("a|b<c>`d`\n[e](f)"), "a\\|b\\<c\\>\\`d\\` \\[e\\](f)");
  // The signed join treats its logs the same way.
  const signed = joinSigned({
    trace: JSON.stringify({ v: 1, seq: 1, tool: evil, outcome: "ok", code: evil, notes: { mode: evil }, marks: [] }),
    fixture: JSON.stringify({ ev: "presented", t: 1, trial: 1, target: 1, proxy: evil }),
  });
  const s = summarize(signed.results.map(parseResult).filter(Boolean), { signed: signed.signed });
  for (const out of [toMarkdown(s), JSON.stringify(s)]) assert.ok(!out.includes("onerror"));
});

// ---------------------------------------------------------------- signed join

/** Trace lines for one trial whose target appears at `t0` (seconds). */
function traceTrial(seqBase, t0, { downAt = t0 + 0.4, tool = "get_app_state" } = {}) {
  const obs = { v: 1, seq: seqBase, tool, outcome: "ok", marks: [
    { p: "request", e: "p", t: t0 + 0.010 }, { p: "admitted", e: "p", t: t0 + 0.011 }, { p: "queue", e: "p", t: t0 + 0.012 },
    { p: "call", e: "s", t: t0 + 0.013 }, { p: "ax_read", e: "s", t: t0 + 0.020 }, { p: "ax_read", e: "e", t: t0 + 0.050 },
    { p: "capture", e: "s", t: t0 + 0.050 }, { p: "capture", e: "e", t: t0 + 0.090 }, { p: "call", e: "e", t: t0 + 0.100 },
    { p: "reply", e: "s", t: t0 + 0.100 }, { p: "reply", e: "e", t: t0 + 0.105 },
  ] };
  const s = downAt - 0.2;
  const click = { v: 1, seq: seqBase + 1, tool: "click", outcome: "ok", notes: { mode: "background", change: "changed", stray: "no" }, marks: [
    { p: "request", e: "p", t: s - 0.004 }, { p: "admitted", e: "p", t: s - 0.003 }, { p: "queue", e: "p", t: s - 0.001 },
    { p: "call", e: "s", t: s }, { p: "observe", e: "s", t: s + 0.010, n: 0 }, { p: "observe", e: "e", t: s + 0.030, n: 0 },
    { p: "act", e: "s", t: s + 0.030 }, { p: "input_prepare", e: "s", t: s + 0.030 }, { p: "input_prepare", e: "e", t: s + 0.090 },
    { p: "move", e: "p", t: s + 0.095 }, { p: "primer_down", e: "p", t: s + 0.100 }, { p: "primer_up", e: "p", t: s + 0.150 },
    { p: "pointer_down", e: "p", t: downAt, n: 1 }, { p: "pointer_up", e: "p", t: downAt + 0.030, n: 1 },
    { p: "act", e: "e", t: downAt + 0.040 },
    { p: "wait", e: "s", t: downAt + 0.040, n: 0, ms: 250 }, { p: "wait", e: "e", t: downAt + 0.290, n: 0, ms: 250 },
    { p: "wait", e: "s", t: downAt + 0.300, n: 1, ms: 200 }, { p: "wait", e: "e", t: downAt + 0.500, n: 1, ms: 200 },
    { p: "call", e: "e", t: downAt + 0.520 }, { p: "reply", e: "s", t: downAt + 0.520 }, { p: "reply", e: "e", t: downAt + 0.530 },
  ] };
  return [obs, click];
}

function signedSet() {
  const ready = { ev: "ready", t: 100, wall: 1797400000, main: 1, decoy: 2, blink_area: 0.02 };
  const fixture = [ready];
  const traces = [{ v: 1, seq: 1, tool: "list_windows", outcome: "ok", marks: [] }];
  const provider = [];
  // Trial 1 correct, trial 2's click lands after trial 3 is presented (must be rejected),
  // trial 3 hits the decoy window, trial 4 correct.
  const starts = [110, 120, 130, 140];
  starts.forEach((t0, i) => {
    const trial = i + 1, target = 3 + (i % 2);
    fixture.push({ ev: "presented", t: t0, trial, target, proxy: "app_display_pass" });
    const downAt = trial === 2 ? 131 : t0 + 0.4;
    traces.push(...traceTrial(10 + i * 2, t0, { downAt }));
    // The background primer pair lands outside every row of main.
    for (const kind of ["down", "up"]) fixture.push({ ev: "received", t: downAt - 0.1, event_t: downAt - 0.1, trial, window: "main", row: -1, kind });
    if (trial === 3) fixture.push({ ev: "received", t: downAt + 0.002, event_t: downAt, trial, window: "decoy", row: target, kind: "down" });
    else if (trial !== 2) {
      fixture.push({ ev: "received", t: downAt + 0.002, event_t: downAt, trial, window: "main", row: target, kind: "down" });
      fixture.push({ ev: "state", t: downAt + 0.250, trial, row: target });
    }
    // Model request between observation end (t0 + 0.1) and click start (downAt - 0.2), in wall ms.
    const wall = (u) => Math.round((ready.wall + (u - ready.t)) * 1000);
    provider.push({ ev: "request", wall_ms: wall(t0 + 0.11), n: trial, bytes: 100 });
    provider.push({ ev: "done", wall_ms: wall(t0 + 0.15), n: trial, tool: "click" });
  });
  const lines = (xs) => xs.map((x) => JSON.stringify(x)).join("\n");
  return { trace: lines(traces), fixture: "fixture started\n" + lines(fixture), provider: lines(provider) };
}

test("signed join: pairs by order, rejects a trial that fails its time bracket", () => {
  const joined = joinSigned(signedSet());
  assert.deepEqual(joined.results.map((r) => r.trial), [1, 3, 4]);
  assert.deepEqual(joined.signed.rejected, [{ trial: 2, reason: "pointer_down_outside_trial" }]);
  assert.deepEqual(joined.signed.unpaired_traces, []);
  const [one, three] = joined.results;
  assert.equal(one.outcome, "correct");
  assert.equal(three.outcome, "wrong_window");
  assert.equal(one.t.t0, 110);
  assert.equal(one.t.t2, 110.1);
  assert.equal(one.t.t6, 110.2);
  assert.equal(one.t.t8, 110.4);
  assert.ok(Math.abs(one.t.t11 - 110.93) < 1e-9, "t11 is the reply end in the signed tier");
  assert.ok(Math.abs(one.t.t3 - 110.11) < 0.001);
  assert.deepEqual(one.cross_clock, ["t3", "t5"]);
  assert.equal(one.polls, 1);
  assert.ok(Math.abs(one.queue_ms.click_admitted - 1) < 1e-6);
  assert.ok(Math.abs(one.queue_ms.click_queue - 2) < 1e-6);
  assert.ok(Math.abs(one.spans_ms.primer - 50) < 1e-6, "primer_down to primer_up");
  assert.ok(Math.abs(one.spans_ms.click_hold - 30) < 1e-6, "pointer_down 1 to pointer_up 1");
  assert.equal(one.outside_events, 2, "primer events are counted, not taken as a wrong row");
});

test("signed join: summary carries queueing, cross_clock labels and the rejection", () => {
  const joined = joinSigned(signedSet());
  const results = joined.results.map(parseResult);
  assert.ok(results.every(Boolean));
  const report = summarize(results, { signed: joined.signed });
  const g = report.groups[0];
  assert.equal(g.trials, 3);
  assert.equal(g.outcomes.wrong_window, 1);
  assert.equal(g.queue_ms.click_queue.n, 3);
  assert.equal(Math.round(g.figures.decision.p50), 40);
  const md = toMarkdown(report);
  assert.match(md, /decision \(cross_clock\)/);
  assert.match(md, /\| 2 \| pointer_down_outside_trial \|/);
  assert.match(md, /3 trials joined, 1 rejected/);
});

test("signed join: no provider match leaves t3 and t5 null, read_screen observations pair too", () => {
  const ready = { ev: "ready", t: 100, wall: 1797400000 };
  const [obs, click] = traceTrial(1, 110, { tool: "read_screen" });
  const joined = joinSigned({
    trace: [obs, click].map((x) => JSON.stringify(x)).join("\n"),
    fixture: [ready, { ev: "presented", t: 110, trial: 1, target: 0 }].map((x) => JSON.stringify(x)).join("\n"),
    provider: JSON.stringify({ ev: "request", wall_ms: 1797400000 * 1000, n: 1, bytes: 1 }),
  });
  assert.equal(joined.results.length, 1);
  assert.equal(joined.results[0].t.t3, null);
  assert.equal(joined.results[0].t.t5, null);
  assert.equal(joined.results[0].outcome, "missed");
  assert.deepEqual(joined.signed.provider_unmatched, [1]);
});

test("signed join: CLI path end to end", () => {
  const set = signedSet();
  const files = { tr: set.trace, fx: set.fixture, pv: set.provider };
  const json = JSON.parse(main(["--signed", "--trace", "tr", "--fixture", "fx", "--provider", "pv", "--json"], (f) => files[f]));
  assert.equal(json.signed.joined, 3);
  assert.equal(json.groups[0].tier, "signed");
  assert.throws(() => main(["--signed", "--trace", "tr"], (f) => files[f]), /usage/);
});
