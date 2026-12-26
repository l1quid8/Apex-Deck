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
