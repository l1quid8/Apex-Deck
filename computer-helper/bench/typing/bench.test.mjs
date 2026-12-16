// Scoring tests. These run in the normal suite: no browser, no permission needed.
// They pin the two failures the bench exists to measure, so a green run can't lie.

import test from "node:test";
import assert from "node:assert/strict";
import { blankState, evaluate, expectedFor, sha256 } from "./score.mjs";

const typed = (state, field, text) => {
  state.values[field] = { len: [...text].length, hash: sha256(text) };
  state.inputEvents += 1;
  return state;
};

test("a correct keystroke run passes on both fields", () => {
  const text = "maple-river-204";
  const expected = expectedFor(text);
  assert.equal(evaluate("native", typed(blankState(), "native", text), expected).pass, true);

  const react = typed(blankState(), "react", text);
  react.reactState = sha256(text);
  assert.equal(evaluate("react", react, expected).pass, true);
});

test("a silent accessibility write passes the plain field", () => {
  // This is the trap: the field shows the text and nothing else moved.
  const text = "copper-lantern-118";
  const state = typed(blankState(), "native", text);
  assert.equal(evaluate("native", state, expectedFor(text)).pass, true);
});

test("the same silent write fails the React field", () => {
  const text = "copper-lantern-118";
  const state = typed(blankState(), "react", text);
  const result = evaluate("react", state, expectedFor(text));
  assert.equal(result.pass, false);
  assert.ok(result.reasons.includes("react_state_stale"), result.reasons.join());
});

test("a submit is required once, with the right value", () => {
  const text = "pocket-grain-330";
  const expected = expectedFor(text);
  const none = typed(blankState(), "search", text);
  assert.ok(evaluate("search", none, expected).reasons.includes("no_submit"));

  const once = { ...none, submitCount: 1, submits: [expected] };
  assert.equal(evaluate("search", once, expected).pass, true);

  const twice = { ...once, submitCount: 2 };
  assert.ok(evaluate("search", twice, expected).reasons.includes("submit_repeated"));

  const wrong = { ...none, submitCount: 1, submits: [expectedFor("hollow-saddle-902")] };
  assert.ok(evaluate("search", wrong, expected).reasons.includes("submitted_value_mismatch"));
});

test("typing with no input events is not a pass", () => {
  const text = "meadow-gravel-441";
  const state = blankState();
  state.values.native = { len: [...text].length, hash: sha256(text) };
  assert.ok(evaluate("native", state, expectedFor(text)).reasons.includes("no_input_events"));
});

test("missing state or expectation fails rather than passing", () => {
  assert.equal(evaluate("native", null, expectedFor("x")).pass, false);
  assert.equal(evaluate("native", blankState(), null).pass, false);
});
