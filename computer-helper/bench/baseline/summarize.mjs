#!/usr/bin/env node
// Turns PR 0 baseline result lines (SCHEMA.md section 3) into the tables the results
// document needs, and joins the signed tier's raw logs (sections 1, 2 and 5) into the
// same result lines first. Pure functions, so the tests run them; the CLI at the bottom
// only reads files and prints.
//
//   node summarize.mjs <results-file>... [--json] [--arm NAME]
//   node summarize.mjs --signed --trace <action-trace.jsonl> --fixture <events.jsonl>
//                      [--provider <log.jsonl>] [--arm NAME] [--delay-ms N] [--json]
//
// Every string that reaches the output comes from a fixed list below or is a number.
// Anything else in an input line is either replaced by "other" or makes the line bad.

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

export const PREFIX = "BASELINE ";
export const METHOD = "nearest-rank";
export const MIN_P95 = 20;
// The helper marks `pointer_down` (t8) after the post call returns, so the fixture can log
// the click (t9) slightly before it. Only that pair gets this slack.
export const T8_T9_SLACK_MS = 2;
// Mouse events the fixture should see outside every row: the background left click's
// off-screen primer down and up, and nothing in foreground.
export const EXPECTED_OUTSIDE = { background: 2, foreground: 0 };

const TIERS = ["inproc", "signed"];
export const ARMS = ["b02", "b03_delay", "b03_nochange", "b03_blink"];
export const OUTCOMES = ["correct", "wrong_target", "wrong_window", "missed", "refused", "error", "blocked"];
const MODES = ["background", "foreground"];
const CHANGES = ["changed", "unchanged", "unchecked"];
const NOTES = ["none", "no_visible_change", "change_not_checked", "front_app_changed"];
export const TIMES = ["t0", "t1", "t1_cb", "t2", "t3", "t5", "t6", "t7", "t1r", "t8", "t8_up", "t8_last", "t9", "t10", "t11"];
export const SPANS = ["ax_read", "capture", "validate", "input_prepare", "primer", "click_hold", "observe_baseline",
  "observe_after", "fixed_wait", "poll_wait", "restore", "call_observe", "call_click"];
// Signed tier only: how long each call waited for the action slot and then for the queue.
export const QUEUES = ["observe_admitted", "observe_queue", "click_admitted", "click_queue"];
// The parts of a click call, in the order they happen. What is left over is "unexplained".
export const CLICK_PARTS = ["input_prepare", "primer", "click_hold", "observe_baseline", "fixed_wait", "poll_wait",
  "observe_after", "restore"];
const CODE = /^[a-z0-9_]{1,48}$/;

/** Derived figures: [name, from, to, plain caption]. Each is `to - from` in milliseconds. */
export const FIGURES = [
  ["dispatch", "t0", "t8", "target shown to first click posted"],
  ["target_to_click", "t0", "t9", "target shown to the app receiving the click"],
  ["obs_age_model", "t1", "t8", "age of the model's view when the click went out"],
  ["obs_age_reval", "t1r", "t8", "age of the last local recheck when the click went out"],
  ["delivery", "t8", "t9", "click posted to the app receiving it"],
  ["app_latency", "t9", "t10", "app receiving the click to its state changing"],
  ["verify_delay", "t10", "t11", "state changing to the helper calling it verified"],
  ["verified_cycle", "t0", "t11", "target shown to verified reply"],
  ["decision", "t3", "t5", "decider (or stand-in model) request to answer"],
  ["pre_input", "t6", "t8", "click call start to first click posted (local overhead)"],
  ["post_input", "t8_last", "t11", "last input event to verified reply (verification tail)"],
];

// Marks that must not run backwards. Missing (null) marks are skipped, so the check is
// between each present mark and the nearest present one before it.
const ORDER_CHAINS = [
  ["t0", "t1", "t2", "t3", "t5", "t6", "t7", "t8", "t8_up", "t8_last"],
  ["t8", "t9", "t10"],
];

const finite = (x) => typeof x === "number" && Number.isFinite(x);
const isInt = (x) => Number.isSafeInteger(x);
const plainObject = (x) => !!x && typeof x === "object" && !Array.isArray(x);
const pick = (value, list) => (list.includes(value) ? value : "other");
const round1 = (x) => (x === null ? null : Math.round(x * 10) / 10 || 0); // no "-0.0"

// ---------------------------------------------------------------- parsing

/**
 * One result line as the runner wrote it, checked; null if it is not a result.
 * Enumerated fields that decide grouping (tier, arm, outcome) must be known. Free-ish
 * fields (code, mode, change_seen, note) are mapped onto their fixed lists or "other".
 * Times are numbers or null; anything else makes the line bad. Unknown keys are dropped.
 */
export function parseResult(input) {
  if (!plainObject(input) || input.v !== 1) return null;
  if (!TIERS.includes(input.tier) || !ARMS.includes(input.arm) || !OUTCOMES.includes(input.outcome)) return null;
  if (!isInt(input.trial) || input.trial < 1) return null;
  if (input.delay_ms !== null && input.delay_ms !== undefined && !(isInt(input.delay_ms) && input.delay_ms >= 0)) return null;
  for (const key of ["change", "blink"]) {
    if (input[key] !== undefined && input[key] !== null && typeof input[key] !== "boolean") return null;
  }
  if (input.polls !== undefined && input.polls !== null && !(isInt(input.polls) && input.polls >= 0)) return null;
  if (!plainObject(input.t)) return null;
  const t = {};
  for (const key of TIMES) {
    const value = input.t[key];
    if (value === undefined || value === null) t[key] = null;
    else if (finite(value)) t[key] = value;
    else return null;
  }
  const spans = {};
  const rawSpans = input.spans_ms ?? {};
  if (!plainObject(rawSpans)) return null;
  for (const key of SPANS) {
    const value = rawSpans[key];
    if (value === undefined || value === null) spans[key] = null;
    else if (finite(value)) spans[key] = value;
    else return null;
  }
  const queue = {};
  if (input.queue_ms !== undefined) {
    if (!plainObject(input.queue_ms)) return null;
    for (const key of QUEUES) {
      const value = input.queue_ms[key];
      if (value === undefined || value === null) queue[key] = null;
      else if (finite(value)) queue[key] = value;
      else return null;
    }
  }
  const focus = input.focus_moved;
  if (input.outside_events !== undefined && input.outside_events !== null && !(isInt(input.outside_events) && input.outside_events >= 0)) return null;
  return {
    tier: input.tier, arm: input.arm, trial: input.trial,
    seed: isInt(input.seed) || (typeof input.seed === "string" && /^[0-9]{1,20}$/.test(input.seed)) ? input.seed : null,
    target: isInt(input.target) && input.target >= 0 && input.target <= 11 ? input.target : null,
    delay_ms: input.delay_ms ?? null, change: input.change ?? null, blink: input.blink ?? null,
    mode: input.mode == null ? null : pick(input.mode, MODES), outcome: input.outcome,
    code: input.code == null ? null : (typeof input.code === "string" && CODE.test(input.code) ? input.code : "other"),
    polls: input.polls ?? null,
    change_seen: input.change_seen == null ? null : pick(input.change_seen, CHANGES),
    note: input.note == null ? null : pick(input.note, NOTES),
    // Not in section 3 yet: the runner may add it from the fixture's `focus` events.
    focus_moved: focus === true || (isInt(focus) && focus > 0),
    outside_events: input.outside_events ?? null,
    cross_clock: Array.isArray(input.cross_clock) ? TIMES.filter((key) => input.cross_clock.includes(key)) : [],
    t, spans_ms: spans, queue_ms: queue,
  };
}

/**
 * Reads one or more result files' text. A line is either raw JSON or `BASELINE ` + JSON;
 * every other line is ignored. Counts lines that look like results but do not parse:
 * `bad_prefixed` for prefixed lines, `bad_json` for raw lines starting `{` that are not JSON.
 * Raw JSON that parses but is not a result (a trace line, a fixture event) is ignored.
 */
export function parse(text) {
  const out = { results: [], bad_prefixed: 0, bad_json: 0 };
  for (const raw of String(text).split(/\r?\n/)) {
    const line = raw.trim();
    if (raw.trimStart().startsWith(PREFIX)) {
      let value = null;
      try { value = JSON.parse(line.slice(PREFIX.length)); } catch { value = null; }
      const result = parseResult(value);
      if (result) out.results.push(result); else out.bad_prefixed += 1;
    } else if (line.startsWith("{")) {
      let value;
      try { value = JSON.parse(line); } catch { out.bad_json += 1; continue; }
      const result = parseResult(value);
      if (result) out.results.push(result);
    }
  }
  return out;
}

// ---------------------------------------------------------------- figures and defects

/** Nearest-rank percentile of an ascending array; null when empty. */
export function percentile(sorted, p) {
  if (!sorted.length) return null;
  const rank = Math.max(1, Math.ceil((p / 100) * sorted.length));
  return sorted[Math.min(rank, sorted.length) - 1];
}

/** n, p50, p95 and max of the numbers given (nulls skipped, never read as 0), one decimal. */
export function stats(values) {
  const sorted = values.filter(finite).sort((a, b) => a - b);
  const n = sorted.length;
  const out = { n, p50: round1(percentile(sorted, 50)), p95: null, max: n ? round1(sorted[n - 1]) : null };
  if (n >= MIN_P95) out.p95 = round1(percentile(sorted, 95));
  else if (n) out.p95_note = `n<${MIN_P95}`;
  return out;
}

const diffMs = (t, from, to) => (finite(t[from]) && finite(t[to]) ? (t[to] - t[from]) * 1000 : null);

/** True for a trial that was set up so the action changes nothing the checker may see. */
const noChangeTrial = (r) => r.arm === "b03_nochange" || r.change === false;

/**
 * One trial's figures (ms, null when a mark is missing) and its defects. A defect is
 * `{kind, pair?}`; `timing` is true when the defect makes the trial's times unusable.
 */
export function derive(result) {
  const figures = {};
  for (const [name, from, to] of FIGURES) figures[name] = diffMs(result.t, from, to);
  const defects = [];
  const { t } = result;
  if (finite(t.t10) && finite(t.t11) && t.t11 < t.t10) {
    defects.push({ kind: "premature_verification", pair: "t10>t11", timing: true });
  }
  for (const chain of ORDER_CHAINS) {
    let prev = null;
    for (const key of chain) {
      if (!finite(t[key])) continue;
      const slack = prev === "t8" && key === "t9" ? T8_T9_SLACK_MS / 1000 : 0;
      if (prev !== null && t[key] < t[prev] - slack) {
        const cross = result.cross_clock.includes(key) || result.cross_clock.includes(prev);
        defects.push({ kind: "out_of_order", pair: `${prev}>${key}`, timing: true, ...(cross ? { cross_clock: true } : {}) });
      }
      prev = key;
    }
  }
  if (result.outcome === "wrong_window") defects.push({ kind: "wrong_window", timing: false });
  if (result.outcome === "wrong_target") defects.push({ kind: "wrong_target", timing: false });
  if (result.focus_moved) defects.push({ kind: "focus_moved", timing: false });
  if (noChangeTrial(result) && result.change_seen === "changed") defects.push({ kind: "false_positive", timing: false });
  if (result.change === true && result.change_seen === "unchanged") defects.push({ kind: "false_negative", timing: false });
  return { figures, defects, timingDefect: defects.some((d) => d.timing) };
}

/** Wilson 95% interval for x successes in n, as fractions; null when n is 0. */
export function wilson(x, n) {
  if (!n) return null;
  const z = 1.959964, p = x / n, z2 = z * z;
  const mid = (p + z2 / (2 * n)) / (1 + z2 / n);
  const half = (z / (1 + z2 / n)) * Math.sqrt((p * (1 - p)) / n + z2 / (4 * n * n));
  return { low: Math.max(0, Math.round((mid - half) * 1000) / 1000), high: Math.min(1, Math.round((mid + half) * 1000) / 1000) };
}

const groupKey = (r) => [r.tier, r.arm, r.arm === "b03_delay" ? r.delay_ms : null, r.mode];

function compareKeys(a, b) {
  const order = [TIERS.indexOf(a[0]) - TIERS.indexOf(b[0]), ARMS.indexOf(a[1]) - ARMS.indexOf(b[1]),
    (a[2] ?? -1) - (b[2] ?? -1), String(a[3]).localeCompare(String(b[3]))];
  return order.find((x) => x !== 0) ?? 0;
}

/**
 * The whole report as data. `extra` may carry parse counts (`bad_prefixed`, `bad_json`)
 * and the signed join's `signed` section; both are copied through.
 */
export function summarize(results, extra = {}) {
  const groups = new Map();
  const defects = [];
  for (const result of results) {
    const key = groupKey(result);
    const id = JSON.stringify(key);
    if (!groups.has(id)) groups.set(id, { key, rows: [] });
    const derived = derive(result);
    groups.get(id).rows.push({ result, derived });
    for (const defect of derived.defects) {
      const { timing, ...rest } = defect;
      defects.push({ tier: result.tier, arm: result.arm, trial: result.trial, seed: result.seed,
        delay_ms: result.delay_ms, mode: result.mode, ...rest });
    }
  }
  const out = [];
  const breakdown = [];
  const look = [];
  for (const { key, rows } of [...groups.values()].sort((a, b) => compareKeys(a.key, b.key))) {
    const [tier, arm, delay_ms, mode] = key;
    const outcomes = Object.fromEntries(OUTCOMES.map((name) => [name, 0]));
    const outside = {};
    let outsideUnknown = 0;
    for (const { result } of rows) {
      outcomes[result.outcome] += 1;
      if (result.outside_events === null) outsideUnknown += 1;
      else outside[result.outside_events] = (outside[result.outside_events] ?? 0) + 1;
      const expected = EXPECTED_OUTSIDE[result.mode];
      if (expected !== undefined && result.outside_events !== null && result.outside_events !== expected) {
        look.push({ tier, arm, trial: result.trial, seed: result.seed, delay_ms: result.delay_ms, mode: result.mode,
          kind: "outside_events", value: result.outside_events, expected });
      }
    }
    const clean = rows.filter((row) => !row.derived.timingDefect);
    const figures = {};
    for (const [name] of FIGURES) figures[name] = stats(clean.map((row) => row.derived.figures[name]));
    const spans = {};
    for (const name of SPANS) spans[name] = stats(clean.map((row) => row.result.spans_ms[name]));
    const group = {
      tier, arm, delay_ms, mode, trials: rows.length, outcomes,
      correct: { x: outcomes.correct, n: rows.length, ci95: wilson(outcomes.correct, rows.length) },
      excluded_timing: rows.length - clean.length, figures, spans_ms: spans,
      outside_events: outside, outside_unknown: outsideUnknown,
    };
    if (clean.some((row) => Object.keys(row.result.queue_ms).length)) {
      group.queue_ms = Object.fromEntries(QUEUES.map((name) => [name, stats(clean.map((row) => row.result.queue_ms[name]))]));
    }
    if (tier === "signed") group.cross_clock = ["decision"];
    out.push(group);
    if (arm.startsWith("b03")) {
      const parts = {};
      for (const name of ["call_click", ...CLICK_PARTS]) parts[name] = stats(clean.map((row) => row.result.spans_ms[name]));
      // Only trials with every part known: a missing part would land in the remainder.
      parts.unexplained = stats(clean.map(({ result: { spans_ms: s } }) =>
        finite(s.call_click) && CLICK_PARTS.every((name) => finite(s[name]))
          ? s.call_click - CLICK_PARTS.reduce((sum, name) => sum + s[name], 0) : null));
      const polls = {};
      let pollsUnknown = 0;
      for (const { result } of rows) {
        if (result.polls === null) pollsUnknown += 1; else polls[result.polls] = (polls[result.polls] ?? 0) + 1;
      }
      breakdown.push({ tier, arm, delay_ms, mode, trials: rows.length, excluded_timing: group.excluded_timing,
        parts, polls, polls_unknown: pollsUnknown, overshoot: figures.verify_delay });
    }
  }
  return {
    method: METHOD, units: "ms", p95_min_n: MIN_P95, trials: results.length,
    bad_prefixed: extra.bad_prefixed ?? 0, bad_json: extra.bad_json ?? 0,
    t8_t9_slack_ms: T8_T9_SLACK_MS, groups: out, defects, worth_a_look: look, breakdown, ...(extra.signed ? { signed: extra.signed } : {}),
  };
}

// ---------------------------------------------------------------- markdown

// Fixed text of this file's own making, printed as is (the p95 placeholder).
const RAW = Symbol("raw");
const raw = (text) => ({ [RAW]: text });

/**
 * Escapes a table cell. Every caller already passes fixed words or numbers; this is the
 * backstop. Underscores inside words need no escape in GitHub tables, so names stay readable.
 */
export function cell(value) {
  if (value === null || value === undefined) return "-";
  if (typeof value === "object" && RAW in value) return value[RAW];
  return String(value).replace(/[\r\n\t]+/g, " ").replace(/[^\x20-\x7e]/g, "?")
    .replace(/[\\|`*<>[\]&]/g, (ch) => `\\${ch}`);
}

const ms = (x) => (x === null ? "-" : x.toFixed(1));
const p95 = (s) => (s.p95 !== null ? ms(s.p95) : s.n ? raw(`n/a (n<${MIN_P95})`) : "-");
const label = (g) => [g.tier, g.arm, g.delay_ms !== null ? `${g.delay_ms} ms` : null, g.mode ?? "mode?"].filter(Boolean).join(" ");
const row = (cells) => `| ${cells.map(cell).join(" | ")} |`;
const head = (cells) => [row(cells), `|${cells.map(() => "---").join("|")}|`];
const pct = (x) => `${(x * 100).toFixed(1)}%`;

export function toMarkdown(report) {
  const lines = [];
  const add = (...more) => lines.push(...more);
  add(`Percentiles are ${METHOD}, in milliseconds to one decimal; p95 needs at least ${MIN_P95} samples. `
    + `t9 up to ${T8_T9_SLACK_MS} ms before t8 counts as in order (the helper marks t8 just after posting) and stays in the percentiles. `
    + `${report.trials} trials read.`);
  if (report.bad_prefixed || report.bad_json) {
    add("", `Unreadable lines: ${report.bad_prefixed} starting \`BASELINE\`, ${report.bad_json} other JSON-looking lines.`);
  }
  if (report.signed) {
    const s = report.signed;
    add("", `Signed tier join: ${s.joined} trials joined, ${s.rejected.length} rejected, `
      + `${s.unpaired_traces.length} trace lines unpaired, ${s.unmatched_pairs} trace pairs with no fixture trial. `
      + `Figures from the stand-in model log are converted from wall clock and marked cross_clock.`);
    if (s.rejected.length) {
      add("", "Trials the join refused to guess about.", "", ...head(["trial", "reason"]));
      for (const r of s.rejected) add(row([r.trial, r.reason]));
    }
  }

  add("", "Every attempt and how it ended; nothing is dropped from the denominator.", "",
    ...head(["group", "trials", ...OUTCOMES, "correct (95% Wilson)", "timing excluded"]));
  for (const g of report.groups) {
    const ci = g.correct.ci95;
    add(row([label(g), g.trials, ...OUTCOMES.map((o) => g.outcomes[o]),
      ci ? `${g.correct.x}/${g.correct.n} (${pct(ci.low)} to ${pct(ci.high)})` : "-", g.excluded_timing]));
  }

  add("", "Time between the marks of each trial, trials with timing defects left out.", "",
    ...head(["group", "figure", "marks", "n", "p50", "p95", "max"]));
  for (const g of report.groups) {
    for (const [name, from, to] of FIGURES) {
      const s = g.figures[name];
      if (!s.n) continue;
      const cross = g.cross_clock?.includes(name) ? " (cross_clock)" : "";
      add(row([label(g), name + cross, `${to}-${from}`, s.n, ms(s.p50), p95(s), ms(s.max)]));
    }
  }
  add("", "What each figure means: " + FIGURES.map(([name, , , caption]) => `${name} = ${caption}`).join("; ") + ".");

  add("", "Time spent in each helper step, as the helper's own trace measured it.", "",
    ...head(["group", "step", "n", "p50", "p95", "max"]));
  for (const g of report.groups) {
    for (const name of SPANS) {
      const s = g.spans_ms[name];
      if (s.n) add(row([label(g), name, s.n, ms(s.p50), p95(s), ms(s.max)]));
    }
  }

  if (report.groups.some((g) => Object.keys(g.outside_events).length || g.outside_unknown)) {
    add("", "Mouse events the app saw outside every row (background clicks send an off-screen primer pair, so 2 is expected there and 0 in foreground).", "",
      ...head(["group", "outside events (count: trials)"]));
    for (const g of report.groups) {
      const counts = Object.keys(g.outside_events).map(Number).sort((x, y) => x - y).map((k) => `${k}: ${g.outside_events[k]}`);
      if (g.outside_unknown) counts.push(`unknown: ${g.outside_unknown}`);
      add(row([label(g), counts.join(", ") || "-"]));
    }
  }

  const queued = report.groups.filter((g) => g.queue_ms);
  if (queued.length) {
    add("", "How long each call waited: admitted minus request (action slot), queue minus admitted (action queue).", "",
      ...head(["group", "wait", "n", "p50", "p95", "max"]));
    for (const g of queued) {
      for (const name of QUEUES) {
        const s = g.queue_ms[name];
        if (s.n) add(row([label(g), name, s.n, ms(s.p50), p95(s), ms(s.max)]));
      }
    }
  }

  if (report.breakdown.length) {
    add("", "Where a click call's time goes (p50 of each part; unexplained = call minus every part, "
      + "only for trials with all parts known).", "",
      ...head(["group", "n", "call_click", ...CLICK_PARTS, "unexplained"]));
    for (const b of report.breakdown) {
      add(row([label(b), b.parts.call_click.n, ms(b.parts.call_click.p50),
        ...CLICK_PARTS.map((name) => ms(b.parts[name].p50)), ms(b.parts.unexplained.p50)]));
    }
    add("", "How many 200 ms polls each click needed, and how long the helper took to call it verified after the app changed.", "",
      ...head(["group", "polls (count: trials)", "overshoot n", "p50", "p95", "max"]));
    for (const b of report.breakdown) {
      const polls = Object.keys(b.polls).map(Number).sort((x, y) => x - y).map((k) => `${k}: ${b.polls[k]}`);
      if (b.polls_unknown) polls.push(`unknown: ${b.polls_unknown}`);
      add(row([label(b), polls.join(", ") || "-", b.overshoot.n, ms(b.overshoot.p50), p95(b.overshoot), ms(b.overshoot.max)]));
    }
  }

  add("", `Defects, listed one by one and never averaged (${report.defects.length}).`);
  if (report.defects.length) {
    add("", ...head(["tier", "arm", "delay", "mode", "trial", "seed", "defect", "detail"]));
    for (const d of report.defects) {
      // `pair` is built only from TIMES names, so its ">" can stay readable.
      add(row([d.tier, d.arm, d.delay_ms, d.mode, d.trial, d.seed, d.kind,
        raw([d.pair, d.cross_clock ? "cross_clock" : null].filter(Boolean).join(" ") || "-")]));
    }
  }

  add("", `Worth a look, not defects: trials whose outside-event count is not what their mode expects (${report.worth_a_look.length}).`);
  if (report.worth_a_look.length) {
    add("", ...head(["tier", "arm", "delay", "mode", "trial", "seed", "outside events", "expected"]));
    for (const w of report.worth_a_look) add(row([w.tier, w.arm, w.delay_ms, w.mode, w.trial, w.seed, w.value, w.expected]));
  }
  return lines.join("\n") + "\n";
}

// ---------------------------------------------------------------- signed tier join

const PHASES = new Set(["request", "admitted", "queue", "call", "reply", "ax_read", "capture", "validate", "focus", "prepare",
  "observe", "act", "wait", "restore", "input_prepare", "move", "primer_down", "primer_up", "pointer_down", "pointer_up"]);
const OBSERVE_TOOLS = new Set(["get_app_state", "read_screen"]);

function jsonLines(text) {
  const out = [];
  for (const raw of String(text ?? "").split(/\r?\n/)) {
    const line = raw.trim();
    if (!line.startsWith("{")) continue;
    try { out.push(JSON.parse(line)); } catch { /* not ours */ }
  }
  return out;
}

/** A helper trace line (section 1), checked; null otherwise. */
export function parseTrace(input) {
  if (!plainObject(input) || input.v !== 1 || !isInt(input.seq) || typeof input.tool !== "string") return null;
  if (!["ok", "refused", "error", "busy"].includes(input.outcome) || !Array.isArray(input.marks)) return null;
  const marks = [];
  for (const m of input.marks) {
    if (!plainObject(m) || !PHASES.has(m.p) || !["s", "e", "p"].includes(m.e) || !finite(m.t)) return null;
    marks.push({ p: m.p, e: m.e, t: m.t, n: isInt(m.n) ? m.n : null, ms: isInt(m.ms) ? m.ms : null });
  }
  const notes = plainObject(input.notes) ? input.notes : {};
  return {
    seq: input.seq, tool: OBSERVE_TOOLS.has(input.tool) || input.tool === "click" ? input.tool : "other",
    outcome: input.outcome, code: typeof input.code === "string" && CODE.test(input.code) ? input.code : (input.code == null ? null : "other"),
    mode: notes.mode == null ? null : pick(notes.mode, MODES), change: notes.change == null ? null : pick(notes.change, CHANGES),
    marks,
  };
}

const first = (marks, p, e, test = () => true) => marks.find((m) => m.p === p && m.e === e && test(m))?.t ?? null;
const last = (marks, p, e, test = () => true) => marks.filter((m) => m.p === p && m.e === e && test(m)).at(-1)?.t ?? null;

/** Sum of the durations of every start/end pair of phase `p` whose `n` passes `test`; null if none. */
function spanSum(marks, p, test = () => true) {
  let total = null;
  const open = [];
  for (const m of marks) {
    if (m.p !== p || !test(m)) continue;
    if (m.e === "s") open.push(m.t);
    else if (m.e === "e" && open.length) total = (total ?? 0) + (m.t - open.pop()) * 1000;
  }
  return total;
}

const between = (a, b) => (finite(a) && finite(b) ? (b - a) * 1000 : null);

function signedOutcome(click, events, target) {
  const got = events.filter((e) => e.ev === "received");
  if (got.some((e) => e.window === "decoy")) return "wrong_window";
  // Row -1 is the window outside every row: the background primer lands there by design.
  if (got.some((e) => e.window === "main" && e.row >= 0 && e.row !== target)) return "wrong_target";
  if (click.outcome === "refused") return "refused";
  if (click.outcome === "error") return "error";
  if (click.outcome === "busy") return "blocked";
  if (got.some((e) => e.kind === "down" && e.window === "main" && e.row === target)) return "correct";
  return "missed";
}

/**
 * Joins the signed tier's raw logs into section 3 result lines.
 *
 * Pairing is by order: trace lines sorted by `seq`, each trial is one observation
 * (`get_app_state` or `read_screen`) immediately followed by one `click`. Pair i goes to
 * the i-th presented trial. A pairing is kept only if the click's first `pointer_down`
 * (or, when the click posted nothing, its `call` start) lies at or after that trial's
 * `presented` and before the next trial's. Anything else is rejected and reported.
 *
 * Provider times (wall ms) become uptime through the fixture `ready` event's t/wall pair
 * and are marked cross_clock. A provider request is used only if exactly one falls
 * between the observation's `call` end and the click's `call` start (1 ms slack each side
 * for the conversion).
 */
export function joinSigned({ trace = "", fixture = "", provider = "", arm = "b02", delay_ms = null } = {}) {
  if (!ARMS.includes(arm)) throw new Error("unknown arm");
  const traces = jsonLines(trace).map(parseTrace).filter(Boolean).sort((a, b) => a.seq - b.seq);
  const events = jsonLines(fixture).filter((e) => plainObject(e) && typeof e.ev === "string" && finite(e.t));
  const ready = events.find((e) => e.ev === "ready" && finite(e.wall)) ?? null;
  const presented = events.filter((e) => e.ev === "presented" && isInt(e.trial) && e.trial >= 1 && isInt(e.target))
    .sort((a, b) => a.trial - b.trial || a.t - b.t);

  const pairs = [];
  const unpaired = [];
  const relevant = traces.filter((tr) => tr.tool !== "other");
  for (let i = 0; i < relevant.length; i++) {
    const a = relevant[i], b = relevant[i + 1];
    if (OBSERVE_TOOLS.has(a.tool) && b?.tool === "click") { pairs.push([a, b]); i++; } else unpaired.push(a.seq);
  }

  const requests = [];
  if (ready) {
    const toUptime = (wallMs) => ready.t + (wallMs / 1000 - ready.wall);
    const log = jsonLines(provider).filter((e) => plainObject(e) && isInt(e.n) && finite(e.wall_ms));
    for (const req of log.filter((e) => e.ev === "request")) {
      const done = log.find((e) => e.ev === "done" && e.n === req.n);
      requests.push({ t3: toUptime(req.wall_ms), t5: done ? toUptime(done.wall_ms) : null });
    }
  }

  const results = [], rejected = [];
  const SLACK = 0.001;
  presented.forEach((trial, i) => {
    const pair = pairs[i];
    if (!pair) { rejected.push({ trial: trial.trial, reason: "no_trace_pair" }); return; }
    const [obs, click] = pair;
    const down = first(click.marks, "pointer_down", "p", (m) => m.n === 1 || m.n === null);
    const bracket = down ?? first(click.marks, "call", "s");
    const next = presented[i + 1]?.t ?? Infinity;
    if (!finite(bracket)) { rejected.push({ trial: trial.trial, reason: "no_bracket_mark" }); return; }
    if (bracket < trial.t || bracket >= next) {
      rejected.push({ trial: trial.trial, reason: down !== null ? "pointer_down_outside_trial" : "call_start_outside_trial" });
      return;
    }
    const own = events.filter((e) => e.trial === trial.trial && e.ev !== "presented");
    const t9 = own.find((e) => e.ev === "received" && e.kind === "down" && e.window === "main" && e.row === trial.target)?.t ?? null;
    const t10 = own.find((e) => e.ev === "state" && e.row === trial.target)?.t ?? null;
    const t2 = last(obs.marks, "call", "e"), t6 = first(click.marks, "call", "s");
    const match = requests.filter((r) => finite(t2) && finite(t6) && r.t3 >= t2 - SLACK && r.t3 <= t6 + SLACK);
    const decided = match.length === 1 ? match[0] : null;
    const primerDown = first(click.marks, "primer_down", "p"), primerUp = first(click.marks, "primer_up", "p");
    const up1 = first(click.marks, "pointer_up", "p", (m) => m.n === 1 || m.n === null);
    const actEnd = last(click.marks, "act", "e");
    const t = {
      t0: trial.t,
      t1: first(obs.marks, "ax_read", "s"), t1_cb: last(obs.marks, "capture", "e"), t2,
      t3: decided?.t3 ?? null, t5: decided?.t5 ?? null,
      t6, t7: last(click.marks, "input_prepare", "e"),
      t1r: first(click.marks, "observe", "s", (m) => m.n === 0),
      t8: down, t8_up: last(click.marks, "pointer_up", "p"), t8_last: actEnd,
      t9, t10, t11: last(click.marks, "reply", "e"),
    };
    results.push({
      v: 1, tier: "signed", arm, trial: trial.trial, seed: null, target: trial.target, delay_ms,
      change: arm === "b03_nochange" ? false : null, blink: arm === "b03_blink" ? true : null,
      mode: click.mode, outcome: signedOutcome(click, own, trial.target), code: click.code ?? obs.code ?? null,
      polls: click.marks.filter((m) => m.p === "wait" && m.e === "s" && m.n !== null && m.n >= 1).length,
      change_seen: click.change, note: null,
      focus_moved: own.some((e) => e.ev === "focus"),
      outside_events: own.filter((e) => e.ev === "received" && e.row === -1).length,
      provider: decided ? "matched" : match.length ? "ambiguous" : "none",
      cross_clock: decided ? ["t3", "t5"] : [],
      t,
      spans_ms: {
        ax_read: spanSum(obs.marks, "ax_read"), capture: spanSum(obs.marks, "capture"),
        validate: spanSum(click.marks, "validate"), input_prepare: spanSum(click.marks, "input_prepare"),
        primer: between(primerDown, primerUp),
        click_hold: between(down, up1),
        observe_baseline: spanSum(click.marks, "observe", (m) => m.n === 0),
        observe_after: spanSum(click.marks, "observe", (m) => m.n !== null && m.n >= 1),
        fixed_wait: spanSum(click.marks, "wait", (m) => m.n === 0),
        poll_wait: spanSum(click.marks, "wait", (m) => m.n !== null && m.n >= 1),
        restore: spanSum(click.marks, "restore"),
        call_observe: spanSum(obs.marks, "call"), call_click: spanSum(click.marks, "call"),
      },
      queue_ms: {
        observe_admitted: between(first(obs.marks, "request", "p"), first(obs.marks, "admitted", "p")),
        observe_queue: between(first(obs.marks, "admitted", "p"), first(obs.marks, "queue", "p")),
        click_admitted: between(first(click.marks, "request", "p"), first(click.marks, "admitted", "p")),
        click_queue: between(first(click.marks, "admitted", "p"), first(click.marks, "queue", "p")),
      },
    });
  });
  return {
    results,
    signed: {
      joined: results.length, rejected, unpaired_traces: unpaired,
      unmatched_pairs: Math.max(0, pairs.length - presented.length),
      clock: ready ? "uptime; provider converted via fixture ready (cross_clock)" : "uptime; no ready event, provider unused",
      provider_unmatched: results.filter((r) => r.provider !== "matched").map((r) => r.trial),
    },
  };
}

// ---------------------------------------------------------------- CLI

export function parseArgs(argv) {
  const opts = { files: [], json: false, signed: false, arm: null, trace: null, fixture: null, provider: null, delay_ms: null };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const value = () => { if (i + 1 >= argv.length) throw new Error(`${a} needs a value`); return argv[++i]; };
    if (a === "--json") opts.json = true;
    else if (a === "--signed") opts.signed = true;
    else if (a === "--arm") { opts.arm = value(); if (!ARMS.includes(opts.arm)) throw new Error(`--arm must be one of ${ARMS.join(", ")}`); }
    else if (a === "--trace") opts.trace = value();
    else if (a === "--fixture") opts.fixture = value();
    else if (a === "--provider") opts.provider = value();
    else if (a === "--delay-ms") { opts.delay_ms = Number(value()); if (!isInt(opts.delay_ms) || opts.delay_ms < 0) throw new Error("--delay-ms must be a whole number"); }
    else if (a.startsWith("--")) throw new Error(`unknown option ${a}`);
    else opts.files.push(a);
  }
  if (opts.signed ? !(opts.trace && opts.fixture) : !opts.files.length) {
    throw new Error("usage: summarize.mjs <results-file>... [--json] [--arm NAME]\n"
      + "       summarize.mjs --signed --trace <trace.jsonl> --fixture <events.jsonl> [--provider <log.jsonl>] [--arm NAME] [--delay-ms N] [--json]");
  }
  return opts;
}

export function main(argv, read = (path) => readFileSync(path, "utf8")) {
  const opts = parseArgs(argv);
  let report;
  if (opts.signed) {
    const joined = joinSigned({ trace: read(opts.trace), fixture: read(opts.fixture),
      provider: opts.provider ? read(opts.provider) : "", arm: opts.arm ?? "b02", delay_ms: opts.delay_ms });
    const results = joined.results.map(parseResult).filter(Boolean);
    report = summarize(results, { signed: joined.signed });
  } else {
    const parsed = { results: [], bad_prefixed: 0, bad_json: 0 };
    for (const file of opts.files) {
      const one = parse(read(file));
      parsed.results.push(...one.results);
      parsed.bad_prefixed += one.bad_prefixed;
      parsed.bad_json += one.bad_json;
    }
    const results = opts.arm ? parsed.results.filter((r) => r.arm === opts.arm) : parsed.results;
    report = summarize(results, parsed);
  }
  return opts.json ? JSON.stringify(report, null, 2) + "\n" : toMarkdown(report);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  try { process.stdout.write(main(process.argv.slice(2))); } catch (error) {
    process.stderr.write(`${error.message}\n`);
    process.exit(2);
  }
}
