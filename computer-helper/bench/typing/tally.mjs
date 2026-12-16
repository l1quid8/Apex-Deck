// Adds one cell's trials up. Pure, so the tests run it: the driver only says what
// happened in each trial, in names, counts and times.

// A refusal's code, a helper note's name, a grading reason. Never a sentence.
const NAME = /^[A-Za-z][A-Za-z0-9_]{0,79}$/;
const count = (n) => Number.isSafeInteger(n) && n >= 0;
const names = (list) => Array.isArray(list) && list.every((name) => typeof name === "string" && NAME.test(name)) && new Set(list).size === list.length;
const KEYS = ["trial", "declined", "pass", "reasons", "cautions", "front", "toolMs", "readMs", "readRetries"];

/**
 * One trial as the driver reports it, checked key by key; null if it is anything else.
 *
 *   trial        its number within the cell, from 1
 *   declined     the helper's refusal code if it said no to the action, else null
 *   pass,reasons the page's grade (score.mjs evaluate)
 *   cautions     the helper's own warnings on its reply: the action may not have worked
 *   front        the helper's notes about the app in front changing
 *   toolMs       time inside the helper's calls for the action; null when it refused
 *   readMs       time for the reading before it
 *   readRetries  readings that had to be taken again, by why
 */
export function parseTrial(input) {
  if (!input || typeof input !== "object" || Array.isArray(input)) return null;
  if (Object.keys(input).length !== KEYS.length || !KEYS.every((key) => Object.hasOwn(input, key))) return null;
  if (!count(input.trial) || input.trial < 1 || !count(input.readMs)) return null;
  if (input.declined !== null && (typeof input.declined !== "string" || !NAME.test(input.declined))) return null;
  // A call that returned took some time; a refused one has none to give.
  if (input.declined === null ? !count(input.toolMs) : input.toolMs !== null) return null;
  if (typeof input.pass !== "boolean" || !names(input.reasons) || input.pass !== (input.reasons.length === 0)) return null;
  if (!names(input.cautions) || !names(input.front)) return null;
  const retries = input.readRetries;
  if (!retries || typeof retries !== "object" || Array.isArray(retries)) return null;
  if (!Object.entries(retries).every(([name, n]) => NAME.test(name) && count(n) && n >= 1)) return null;
  return {
    trial: input.trial, declined: input.declined, pass: input.pass, reasons: [...input.reasons], cautions: [...input.cautions],
    front: [...input.front], toolMs: input.toolMs, readMs: input.readMs, readRetries: { ...retries },
  };
}

// A refusal can arrive after the field accepted the full text but before Return.
// Only submission errors leave the target's input and displayed value verified.
// Unknown reasons must not count as proof of delivery.
const submissionErrors = new Set([
  "no_submit", "submit_repeated", "submitted_value_mismatch", "submit_before_input", "unexpected_submit",
]);

/**
 * What one cell's trials added up to. Every trial ends exactly one way:
 *
 *   refused  the helper said no. Never a pass, whatever the page holds, because an agent
 *            told no tries again. `refusedLanded` counts the ones where the text went in
 *            anyway: trying again then types it twice.
 *   passed   the call returned and the page's grade is right.
 *   failed   the call returned and the page's grade is wrong. `failedSilently` counts the
 *            ones where the helper gave no caution: the agent is told it typed, with no
 *            hint that the app does not hold the text.
 */
export function tally(trials) {
  if (!trials.length) throw new Error("no trials to add up");
  const cell = {
    trials: trials.length, passed: 0, failed: 0, failedSilently: 0, reasons: {}, flagged: { passed: {}, failed: {} },
    refused: {}, refusedLanded: 0, front: {}, readRetries: {},
  };
  const add = (counts, name, n = 1) => { counts[name] = (counts[name] ?? 0) + n; };
  for (const trial of trials) {
    for (const note of trial.front) add(cell.front, note);
    for (const [why, n] of Object.entries(trial.readRetries)) add(cell.readRetries, why, n);
    if (trial.declined !== null) {
      add(cell.refused, trial.declined);
      if (trial.pass || (trial.reasons.length > 0 && trial.reasons.every((reason) => submissionErrors.has(reason)))) {
        cell.refusedLanded += 1;
      }
    } else if (trial.pass) {
      cell.passed += 1;
      // A caution on a call that worked is a false alarm.
      for (const note of trial.cautions) add(cell.flagged.passed, note);
    } else {
      cell.failed += 1;
      for (const reason of trial.reasons) add(cell.reasons, reason);
      if (!trial.cautions.length) cell.failedSilently += 1;
      for (const note of trial.cautions) add(cell.flagged.failed, note);
    }
  }
  const sorted = (times) => times.slice().sort((a, b) => a - b);
  const middle = (times) => {
    const mid = Math.floor(times.length / 2);
    return times.length % 2 ? times[mid] : (times[mid - 1] + times[mid]) / 2;
  };
  const read = sorted(trials.map((trial) => trial.readMs));
  cell.readP50Ms = middle(read);
  // Only the calls that returned: a refusal's time says nothing about typing.
  const tool = sorted(trials.filter((trial) => trial.toolMs !== null).map((trial) => trial.toolMs));
  if (tool.length) {
    cell.toolP50Ms = middle(tool);
    cell.toolMaxMs = tool.at(-1);
  }
  return cell;
}
