import test from "node:test";
import assert from "node:assert/strict";
import { ACCESS_NOTE_MS, accessNoteExpiry, followHeldAccess, heldAccess, holdAccess, readHeldAccess, rejoinHeldAccess, replyMark, saveHeldAccess } from "../src/accessChange.ts";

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
const during = { cursors: { opus: 2 }, transcript: [human(0), bot(1), human(2)] };
const KEY = "mac:t:opus", ROOM = "mac:t:";

test("a waiting Access change is still named after the thread loads again, and after a restart", () => {
  const held = new Map();
  holdAccess(held, KEY, 100, "ask", replyMark(during.transcript, "opus"));
  // Leaving before the machine has said how far the agent has read is fine: its own messages tell.
  const quick = readHeldAccess(saveHeldAccess(held));
  rejoinHeldAccess(quick, ROOM, during, { opus: { startedAt: 300 } });
  assert.equal(heldAccess(quick, KEY, 300), "ask");
  // Loading again gives the same reply a new start time.
  rejoinHeldAccess(held, ROOM, { ...during, transcript: [...during.transcript, bot(3, "null")] }, { opus: { startedAt: 500 } });
  assert.equal(heldAccess(held, KEY, 500), "ask", "another agent's reply changes nothing");
  const restarted = readHeldAccess(saveHeldAccess(held));
  assert.equal(heldAccess(restarted, KEY, undefined), null, "nothing shows before the thread loads");
  rejoinHeldAccess(restarted, ROOM, during, { opus: { startedAt: 900 } });
  assert.equal(heldAccess(restarted, KEY, 900), "ask");
  // A second change during the same reply keeps the mark.
  const mark = restarted.get(KEY).mark;
  holdAccess(restarted, KEY, 900, "full", { said: 99, heard: 99 });
  assert.equal(restarted.get(KEY).mark, mark);
});

test("a reply that ended while the thread was closed takes its Access note with it", () => {
  for (const [what, snapshot, turns] of [
    ["ended", { cursors: { opus: 3 }, transcript: [...during.transcript, bot(3)] }, {}],
    ["the next one runs", { cursors: { opus: 3 }, transcript: [...during.transcript, bot(3), human(4)] }, { opus: { startedAt: 300 } }],
    ["failed, and the next one runs", { ...during, cursors: { opus: 3 } }, { opus: { startedAt: 300 } }],
    // A stopped reply says nothing and leaves what the agent has read as it was.
    ["stopped, and the next one runs", { cursors: { opus: 2 }, transcript: [...during.transcript, human(3)] }, { opus: { startedAt: 300 } }],
  ]) {
    const held = new Map([[KEY, { from: "ask", turn: 100, mark: replyMark(during.transcript, "opus", during.cursors) }], ["mac:other:opus", { from: "read", turn: 1 }]]);
    rejoinHeldAccess(held, ROOM, snapshot, turns);
    assert.deepEqual([...held.keys()], ["mac:other:opus"], what);
  }
});

test("with the thread open, a reply's note goes when it ends, and stays when you write during it", () => {
  const start = () => new Map([[KEY, { from: "ask", turn: 100, mark: { said: 1, heard: 2 } }], ["mac:t:null", { from: "read", turn: 1, mark: { said: -1, heard: 2 } }], ["mac:other:opus", { from: "read", turn: 1, mark: { said: 0, heard: 0 } }]]);
  for (const [event, left] of [
    [{ type: "stopped" }, ["mac:other:opus"]], [{ type: "idle" }, ["mac:other:opus"]],
    [{ type: "participant_idle", id: "opus" }, ["mac:t:null", "mac:other:opus"]], [{ type: "turn_started", id: "opus" }, ["mac:t:null", "mac:other:opus"]],
    [{ type: "message_added", message: bot(3) }, ["mac:t:null", "mac:other:opus"]], [{ type: "delta", id: "opus", text: "x" }, [KEY, "mac:t:null", "mac:other:opus"]],
  ]) {
    const held = start();
    followHeldAccess(held, ROOM, event);
    assert.deepEqual([...held.keys()], left, event.type);
  }
  const held = start();
  followHeldAccess(held, ROOM, { type: "message_added", message: human(3) });
  assert.deepEqual([held.get(KEY).mark, held.get("mac:other:opus").mark], [{ said: 1, heard: 3 }, { said: 0, heard: 0 }]);
});

test("notes with nothing to tell their reply by, or that don't read, are not kept", () => {
  assert.equal(saveHeldAccess(new Map([["a", { from: "ask", turn: 1 }]])), "[]");
  for (const raw of [null, "", "{", "{}", '[["a","root",0,1]]', '[["a","ask"]]', "[null]", "[1]"]) assert.equal(readHeldAccess(raw).size, 0, String(raw));
});
