// The order to end a closed pane's program survives a dropped connection.
import test from "node:test";
import assert from "node:assert/strict";
import { hostConnectionStore } from "../src/hostConnections.ts";
import { endPaneProgram, endProgram, leaveRunning, programStarting } from "../src/terminalEnd.ts";

const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
const online = { kind: "connected", hostId: "pc" };
const offline = { kind: "reconnecting", attempt: 1, reason: "lost", retryAt: 0 };

function machine(id) {
  const connection = hostConnectionStore(id, id);
  connection.setStatus(online);
  const ended = [];
  let drop = false;
  return {
    connection, ended,
    /** The next order is lost with the connection. */
    dropNext() { drop = true; },
    backend: {
      host: { id, name: id, connection },
      ptyKill: async (pty) => {
        if (drop) { drop = false; connection.setStatus(offline); }
        if (connection.get().status.kind !== "connected") throw new Error("lost");
        ended.push(pty);
      },
    },
  };
}

test("a program is ended once when its machine answers", async () => {
  const pc = machine("a");
  await settle();
  endProgram(pc.backend, "p:1");
  await settle();
  pc.connection.setStatus(offline); pc.connection.setStatus(online);
  await settle();
  assert.deepEqual(pc.ended, ["p:1"]);
});

test("an order lost with the connection is sent again when the machine is back", async () => {
  const pc = machine("b");
  await settle();
  pc.dropNext();
  endProgram(pc.backend, "p:1");
  await settle();
  assert.deepEqual(pc.ended, []);
  pc.connection.setStatus(online);
  await settle();
  assert.deepEqual(pc.ended, ["p:1"]);
  pc.connection.setStatus(offline); pc.connection.setStatus(online);
  await settle();
  assert.deepEqual(pc.ended, ["p:1"], "it is sent only until it is answered");
});

test("a program started again under the same id is not ended by the older order", async () => {
  const pc = machine("c");
  await settle();
  pc.dropNext();
  endProgram(pc.backend, "p:1");
  await settle();
  programStarting(pc.backend, "p:1");
  pc.connection.setStatus(online);
  await settle();
  assert.deepEqual(pc.ended, []);
});

test("Close anyway leaves the program running after the machine is back", async () => {
  const pc = machine("d");
  await settle();
  pc.connection.setStatus(offline);
  leaveRunning("pane");
  endPaneProgram(pc.backend, "pane", "pane:1");
  pc.connection.setStatus(online);
  await settle();
  assert.deepEqual(pc.ended, []);
  endPaneProgram(pc.backend, "pane", "pane:1");
  await settle();
  assert.deepEqual(pc.ended, ["pane:1"], "only that close was excused");
});

test("a program with a reused id starts only after the order on its way is answered", async () => {
  const pc = machine("e");
  await settle();
  let answer;
  pc.backend.ptyKill = () => new Promise((resolve) => { answer = resolve; });
  assert.equal(programStarting(pc.backend, "side:1"), null, "nothing to wait for");
  endProgram(pc.backend, "side:1");
  let started = null;
  void programStarting(pc.backend, "side:1").then((wanted) => { started = wanted; });
  await settle();
  assert.equal(started, null, "the order could still arrive second");
  answer();
  await settle();
  assert.equal(started, true);
  assert.equal(programStarting(pc.backend, "side:1"), null);
  // Closed again while it waits: it must not start after that.
  endProgram(pc.backend, "side:1");
  const first = answer;
  const again = programStarting(pc.backend, "side:1");
  endProgram(pc.backend, "side:1");
  first(); answer();
  assert.equal(await again, false);
});

test("a program starts even when the older order is never answered", async () => {
  const pc = machine("f");
  await settle();
  pc.backend.ptyKill = () => new Promise(() => {});
  endProgram(pc.backend, "side:1");
  assert.equal(await programStarting(pc.backend, "side:1", 20), true);
  assert.equal(programStarting(pc.backend, "side:1", 20), null, "it is waited for only once");
  // Closed again during such a wait: still not started.
  endProgram(pc.backend, "side:1");
  const waiting = programStarting(pc.backend, "side:1", 20);
  endProgram(pc.backend, "side:1");
  assert.equal(await waiting, false);
});
