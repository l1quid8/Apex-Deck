// Pure scoring for the Unified Computer Use typing benchmark.
// No I/O, no dependencies: the fixture server and its tests share exactly this code.
// Raw typed text is never stored; every value is reduced to a length and a hash.

import { createHash } from "node:crypto";

export const FIELDS = ["native", "react", "search"];

export function sha256(text) {
  return createHash("sha256").update(text, "utf8").digest("hex").slice(0, 32);
}

/** What the fixture expects a field to hold after a correct typing run. */
export function expectedFor(text) {
  return { len: [...text].length, hash: sha256(text) };
}

const matches = (expected, actual) =>
  !!expected && !!actual && actual.len === expected.len && actual.hash === expected.hash;

export function blankState() {
  return {
    values: Object.fromEntries(FIELDS.map((f) => [f, { len: 0, hash: sha256("") }])),
    reactState: sha256(""),
    inputEvents: 0,
    submits: [],
    submitCount: 0,
    focus: null,
    at: Date.now(),
  };
}

/**
 * Grade one field from the page's reported model state.
 * `state` is {values:{field:{len,hash}}, reactState, inputEvents, submits:[{len,hash}], submitCount}.
 * Returns {pass, reasons}; reasons is empty on a pass.
 *
 * The two failure modes this exists to catch:
 *  - a silent accessibility write, which changes what the field displays but not
 *    what the app has stored (react_state_stale), and
 *  - a submit that never fires, or fires repeatedly (no_submit / submit_repeated).
 */
export function evaluate(field, state, expected) {
  const reasons = [];
  if (!state) return { pass: false, reasons: ["no_state"] };
  if (!expected) return { pass: false, reasons: ["no_expectation"] };
  if (!FIELDS.includes(field)) return { pass: false, reasons: ["unknown_field"] };

  if (Number(state.inputEvents ?? 0) < 1) reasons.push("no_input_events");

  if (field === "search") {
    const count = Number(state.submitCount ?? 0);
    if (count === 0) reasons.push("no_submit");
    else if (count > 1) reasons.push("submit_repeated");
    const last = Array.isArray(state.submits) ? state.submits.at(-1) : undefined;
    if (!matches(expected, last)) reasons.push("submitted_value_mismatch");
    return { pass: reasons.length === 0, reasons };
  }

  // The displayed value is not proof on its own; it is only the visible half.
  if (!matches(expected, state.values?.[field])) reasons.push("dom_value_mismatch");

  // React keeps its own copy of the text. A write that skips the event system
  // leaves that copy stale while the field still looks correct.
  if (field === "react" && state.reactState !== expected.hash) reasons.push("react_state_stale");

  return { pass: reasons.length === 0, reasons };
}
