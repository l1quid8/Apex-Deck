import test from "node:test";
import assert from "node:assert/strict";
import { ACCESS_NOTE_MS, accessNoteExpiry, heldAccess, holdAccess, readHeldAccess, rejoinHeldAccess, replyMark, saveHeldAccess } from "../src/accessChange.ts";

test("Access changed notes go away on their own, oldest first", () => {
  assert.equal(accessNoteExpiry([], 1000), null);
  // A fresh note waits the full time.
  assert.deepEqual(accessNoteExpiry([{ key: 1000 }], 1000), { key: 1000, delay: ACCESS_NOTE_MS });
  // The oldest note goes first, with only its remaining time.
  assert.deepEqual(accessNoteExpiry([{ key: 1000 }, { key: 5000 }], 4000), { key: 1000, delay: ACCESS_NOTE_MS - 3000 });
  // A note already past its time (e.g. the pane was asleep) goes right away.
  assert.deepEqual(accessNoteExpiry([{ key: 1000 }], 1000 + ACCESS_NOTE_MS * 3), { key: 1000, delay: 0 });
});

const bot = (seq, id = "opus") => ({ seq, speaker: { kind: "bot", id } });
const human = (seq) => ({ seq, speaker: { kind: "human" } });

test("a waiting Access change is still named after the thread loads again, and after a restart", () => {
  const during = { cursors: { opus: 2 }, transcript: [human(0), bot(1), human(2)] };
  const held = new Map();
  holdAccess(held, "mac:t:opus", 100, "ask");
  held.get("mac:t:opus").mark = replyMark(during, "opus");
  // Loading again gives the same reply a new start time.
  rejoinHeldAccess(held, "mac:t:", { ...during, transcript: [...during.transcript, bot(3, "null")] }, { opus: { startedAt: 500 } });
  assert.equal(heldAccess(held, "mac:t:opus", 500), "ask", "another agent's reply changes nothing");
  const restarted = readHeldAccess(saveHeldAccess(held));
  assert.equal(heldAccess(restarted, "mac:t:opus", undefined), null, "nothing shows before the thread loads");
  rejoinHeldAccess(restarted, "mac:t:", during, { opus: { startedAt: 900 } });
  assert.equal(heldAccess(restarted, "mac:t:opus", 900), "ask");
  // A second change during the same reply keeps the mark.
  holdAccess(restarted, "mac:t:opus", 900, "full");
  assert.equal(restarted.get("mac:t:opus").mark, replyMark(during, "opus"));
});

test("a reply that ended while the thread was closed takes its Access note with it", () => {
  const during = { cursors: { opus: 0 }, transcript: [human(0)] };
  const start = () => {
    const held = new Map([["mac:t:opus", { from: "ask", turn: 100, mark: replyMark(during, "opus") }], ["mac:other:opus", { from: "read", turn: 1, mark: "0:-1" }]]);
    return held;
  };
  for (const [what, snapshot, turns] of [
    ["ended", { cursors: { opus: 1 }, transcript: [human(0), bot(1)] }, {}],
    ["the next one runs", { cursors: { opus: 1 }, transcript: [human(0), bot(1), human(2)] }, { opus: { startedAt: 300 } }],
    ["failed, and the next one runs", { cursors: { opus: 1 }, transcript: [human(0), human(1)] }, { opus: { startedAt: 300 } }],
  ]) {
    const held = start();
    rejoinHeldAccess(held, "mac:t:", snapshot, turns);
    assert.deepEqual([...held.keys()], ["mac:other:opus"], what);
  }
});

test("notes with nothing to tell their reply by, or that don't read, are not kept", () => {
  assert.equal(saveHeldAccess(new Map([["a", { from: "ask", turn: 1 }]])), "[]");
  for (const raw of [null, "", "{", "{}", '[["a","root","0:1"]]', '[["a","ask"]]', "[null]", "[1]"]) assert.equal(readHeldAccess(raw).size, 0, String(raw));
});
