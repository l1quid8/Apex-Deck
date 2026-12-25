import test from "node:test";
import assert from "node:assert/strict";
import { postFromPhone } from "../src/phone/phonePost.ts";
test("voice posts preserve correlation and prevent bot hops", async () => {
  const calls = [];
  await postFromPhone(
    { roomPostTo: async (...a) => calls.push(a) },
    "room",
    "hi",
    ["null"],
    { requestId: "v1" },
  );
  assert.deepEqual(calls, [
    [
      "room",
      "hi",
      ["null"],
      false,
      { client_turn_id: "v1", max_bot_hops: 0 },
    ],
  ]);
});
test("voice posts forward selected skills alongside correlation", async () => {
  const calls = [];
  await postFromPhone(
    { roomPostTo: async (...a) => calls.push(a) },
    "room",
    "hi",
    ["null"],
    { requestId: "v2" },
    false,
    ["ui-101"],
  );
  assert.deepEqual(calls, [
    [
      "room",
      "hi",
      ["null"],
      false,
      { client_turn_id: "v2", max_bot_hops: 0 },
      undefined,
      undefined,
      ["ui-101"],
    ],
  ]);
});
test("typed posts go to the chosen bots", async () => {
  const calls = [];
  await postFromPhone(
    { roomPostTo: async (...a) => calls.push(a) },
    "room",
    "hi",
    ["null"],
  );
  assert.deepEqual(calls, [["room", "hi", ["null"]]]);
});

test("capable multi-recipient sends ask the Host to enforce any concurrent pause", async () => {
  const calls = [];
  await postFromPhone({ roomPostTo: async (...args) => calls.push(args) }, "room", "hello", ["maya", "sam"], undefined, true);
  assert.deepEqual(calls, [["room", "hello", ["maya", "sam"], undefined, undefined, false, true]]);
});

test("words picked for one agent leave who the next message goes to as it was", async () => {
  const calls = [];
  const backend = { roomPostTo: async (...args) => calls.push(args) };
  await postFromPhone(backend, "room", "stop here and summarize", ["maya"], undefined, false, undefined, undefined, true);
  await postFromPhone(backend, "room", "stop here and summarize", ["maya"], undefined, false, ["ui-101"], undefined, true);
  assert.deepEqual(calls, [
    ["room", "stop here and summarize", ["maya"], undefined, undefined, true, false],
    ["room", "stop here and summarize", ["maya"], undefined, undefined, true, false, ["ui-101"]],
  ]);
});

test("a recovered interrupted held reply is tied to the original human message and participant", async () => {
  const { interruptedWorkReplies } = await import("../src/workParticipantHolds.ts");
  const snapshot = {
    participantHolds: {
      participants: { maya: { pauseId: "fresh", queue: [{ id: "still-held", text: "next" }] } },
      receipts: { original: ["first", "completed"] }, requests: { first: { participant: "maya" }, completed: { participant: "sam" } },
    },
    clientMessages: { first: { state: "interrupted", humanSeq: 0 }, completed: { state: "done", humanSeq: 2 }, unrelated: { state: "interrupted", humanSeq: 4 } },
  };
  assert.deepEqual(interruptedWorkReplies(snapshot), { 0: { participant: "maya" } });
  assert.deepEqual(interruptedWorkReplies({}), {});
});

test('a message that reopens a job says after how many attempts', async () => {
  const calls = [];
  const backend = { roomPostTo: async (...a) => calls.push(a) };
  await postFromPhone(backend, 'room', 'again', ['null'], undefined, false, undefined, 2);
  await postFromPhone(backend, 'room', 'hi', ['null'], undefined, false, undefined, undefined);
  assert.deepEqual(calls, [['room', 'again', ['null'], undefined, undefined, false, false, undefined, 2], ['room', 'hi', ['null']]]);
});
