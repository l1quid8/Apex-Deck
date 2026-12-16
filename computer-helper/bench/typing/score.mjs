// Pure scoring for the Unified Computer Use typing benchmark.
// No I/O: the fixture server and its tests share exactly this code.
//
// Text is never handled here, only what the page reports about it: a length in
// UTF-16 units and a SHA-256 hash, per field and per trial.

import { createHash } from "node:crypto";
import { FIELDS, SUBMITS_KEPT } from "./pages/trial.mjs";

export { FIELDS, SUBMITS_KEPT };

const HASH = /^[0-9a-f]{64}$/;
const TRIAL = /^[0-9a-f]{32}$/;

export function sha256(text) {
  return createHash("sha256").update(text, "utf8").digest("hex");
}
const EMPTY = sha256("");

/** What a field holds after a correct run: the same shape the page reports. */
export function expectedFor(text) {
  return { len: text.length, hash: sha256(text) };
}

const count = (n) => Number.isSafeInteger(n) && n >= 0;
const only = (object, keys) =>
  !!object && typeof object === "object" && !Array.isArray(object)
  && Object.keys(object).length === keys.length && keys.every((key) => Object.hasOwn(object, key));

/**
 * A {len, hash} pair, or null. Anything else, raw text included, is refused, and so is
 * a pair that cannot be true: only the empty text has no length, and it has one hash.
 */
export function parseHeld(input) {
  if (!only(input, ["len", "hash"]) || !count(input.len) || typeof input.hash !== "string" || !HASH.test(input.hash)) return null;
  if ((input.len === 0) !== (input.hash === EMPTY)) return null;
  return { len: input.len, hash: input.hash };
}

export const isTrial = (id) => typeof id === "string" && TRIAL.test(id);

/**
 * One page report, checked key by key. Returns a clean copy, or null if it holds
 * anything but lengths, hashes, counts and a field name. This is what keeps typed
 * text out of the server: there is no place in a report where a string could ride.
 * `probe` is the number of the last probe the page had seen when it took this
 * report, so the server can tell a fresh answer from one already on its way.
 *
 * Each field says what it shows (len, hash), how many input events it fired in this
 * trial (inputs), and what it held when the last of them fired (lastInput). No events
 * means no last input, and the two have to agree.
 *
 * Each submit says what the form sent, and what the search field's last input event
 * had carried by then (heard), which is nothing if it had fired none.
 */
export function parseReport(input) {
  if (!only(input, ["trial", "seq", "fields", "submits", "submitCount", "focus", "probe"])) return null;
  if (!isTrial(input.trial) || !count(input.seq) || !count(input.submitCount) || !count(input.probe)) return null;
  if (input.focus !== null && !FIELDS.includes(input.focus)) return null;
  if (!only(input.fields, FIELDS)) return null;
  const fields = {};
  for (const name of FIELDS) {
    const field = input.fields[name];
    const keys = name === "react" ? ["len", "hash", "inputs", "lastInput", "state"] : ["len", "hash", "inputs", "lastInput"];
    if (!only(field, keys) || !count(field.inputs)) return null;
    const value = parseHeld({ len: field.len, hash: field.hash });
    if (!value) return null;
    const lastInput = field.inputs === 0 ? null : parseHeld(field.lastInput);
    if (field.inputs === 0 ? field.lastInput !== null : !lastInput) return null;
    fields[name] = { ...value, inputs: field.inputs, lastInput };
    if (name === "react") {
      const state = parseHeld(field.state);
      if (!state) return null;
      fields[name].state = state;
    }
  }
  if (!Array.isArray(input.submits) || input.submits.length !== Math.min(input.submitCount, SUBMITS_KEPT)) return null;
  const submits = [];
  for (const one of input.submits) {
    if (!only(one, ["sent", "heard"])) return null;
    const sent = parseHeld(one.sent);
    const heard = one.heard === null ? null : parseHeld(one.heard);
    if (!sent || (one.heard !== null && !heard)) return null;
    // A field that has fired no event cannot have been heard from.
    if (heard && fields.search.inputs === 0) return null;
    submits.push({ sent, heard });
  }
  return { trial: input.trial, seq: input.seq, fields, submits, submitCount: input.submitCount, focus: input.focus, probe: input.probe };
}

/** True for the report a page sends right after clearing itself for a new trial. */
export function cleared(state) {
  return state.submitCount === 0 && state.focus === null
    && FIELDS.every((name) => untouched(state.fields[name]));
}

const untouched = (field) => field.len === 0 && field.inputs === 0 && field.lastInput === null && (!field.state || field.state.len === 0);
const matches = (expected, held) => !!held && held.len === expected.len && held.hash === expected.hash;

/**
 * Grade one trial on one field. `state` is a parsed report, `expected` a {len, hash}.
 * Returns {pass, reasons}; reasons is empty on a pass.
 *
 * Every check is about the target field in this trial. The other fields have to
 * stay as the page cleared them: text or events there mean the typing went
 * somewhere else, and can never count towards the target.
 */
export function evaluate(field, state, expected) {
  if (!FIELDS.includes(field)) return { pass: false, reasons: ["unknown_field"] };
  if (!expected) return { pass: false, reasons: ["no_expectation"] };
  if (!state) return { pass: false, reasons: ["no_state"] };
  const reasons = [];
  const target = state.fields[field];

  // The app only learns of a change through the field's own input event, and what it
  // has is what the last one carried. An event that carried part of the text does not
  // cover for the rest turning up later with no event.
  if (target.inputs < 1) reasons.push("no_input_events");
  else if (!matches(expected, target.lastInput)) reasons.push("input_value_mismatch");
  // The displayed value is the visible half, never proof on its own.
  if (!matches(expected, target)) reasons.push("dom_value_mismatch");
  // React keeps its own copy. A write that skips its events leaves that copy stale.
  if (field === "react" && !matches(expected, target.state)) reasons.push("react_state_stale");

  if (field === "search") {
    if (state.submitCount === 0) reasons.push("no_submit");
    else {
      if (state.submitCount > 1) reasons.push("submit_repeated");
      if (state.submits.some((one) => !matches(expected, one.sent))) reasons.push("submitted_value_mismatch");
      // What the form sent is half of it. An app that keeps its own copy of the query sends
      // that, so by the time of the submit the field's events must have carried the text too.
      if (state.submits.some((one) => !matches(expected, one.heard))) reasons.push("submit_before_input");
    }
  } else if (state.submitCount > 0) reasons.push("unexpected_submit");

  if (FIELDS.some((name) => name !== field && !untouched(state.fields[name]))) reasons.push("other_field_changed");
  return { pass: reasons.length === 0, reasons };
}
