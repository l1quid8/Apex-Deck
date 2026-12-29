import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { machineThreadKey } from "../src/phone/chatRoutes.ts";
import { machineNote, threadState } from "../src/phone/threadListRules.ts";
import { workspaceHost } from "../src/hostSession.ts";

// Exercise exactly the row's current production state function and the callback
// that PhoneApp passes it, on synthetic rosters. No rendering, transport or actions.
const list = readFileSync(new URL("../src/phone/ThreadList.tsx", import.meta.url), "utf8");
const app = readFileSync(new URL("../src/phone/PhoneApp.tsx", import.meta.url), "utf8");
const from = list.indexOf("  const stateOf =");
const to = list.indexOf("\n  // Inside its project", from);
assert.ok(from >= 0 && to > from);
const row = stripTypeScriptTypes(list.slice(from, to));
const panel = app.slice(app.indexOf("<ThreadList"), app.indexOf("loaded={session !== null}", app.indexOf("<ThreadList")));
const callback = panel.match(/nameOf=\{([^\n]+)\}/)?.[1];
assert.ok(callback);

function fixture(openHostId) {
  const workspaces = [{ id: "proj-a", hostId: "a" }, { id: "proj-b", hostId: "b" }];
  const links = [{ id: "a", status: "online" }, { id: "b", status: "online" }];
  const profiles = {
    a: { profiles: [{ id: "same", display_name: "Alice" }, { id: "only-a", display_name: "A only" }] },
    b: { profiles: [{ id: "same", display_name: "Bob" }] },
  };
  const calls = [];
  const rosterFor = (id) => { calls.push(id); return profiles[id]; };
  const working = { [machineThreadKey("a","same-room")]: ["same"], [machineThreadKey("b","same-room")]: ["same"], [machineThreadKey("b","unknown")]: ["only-a"] };
  const waits = { [machineThreadKey("a","wait")]: ["question"] };
  const nameOf = new Function("rosterFor", "openHostId", "return (" + callback + ");")(rosterFor, openHostId);
  const stateOf = new Function("workspaceOf", "workspaceHost", "machineThreadKey", "machineNote", "linkOf", "waiting", "busy", "nameOf", "threadState", row + "\nreturn stateOf;")(
    pane => workspaces.find(w => w.id === pane.workspaceId), workspaceHost, machineThreadKey, machineNote,
    id => links.find(l => l.id === id) ?? null, waits, working, nameOf, threadState
  );
  return { calls, stateOf };
}

test("a namesake worker is labelled by the row's host, not the currently open host", () => {
  for (const openHostId of ["a", "b"]) {
    const { calls, stateOf } = fixture(openHostId);
    assert.equal(stateOf({ id: "same-room", workspaceId: "proj-a" }).words, "Alice is working");
    assert.equal(stateOf({ id: "same-room", workspaceId: "proj-b" }).words, "Bob is working");
    assert.deepEqual(calls, ["a", "b"]);
  }
});

test("a missing worker on the row's host falls back to its own ID, never another roster", () => {
  const { calls, stateOf } = fixture("a");
  assert.equal(stateOf({ id: "unknown", workspaceId: "proj-b" }).words, "only-a is working");
  assert.deepEqual(calls, ["b"]);
});

test("explicit row host overrides its workspace; missing host and pending questions remain unchanged", () => {
  const { calls, stateOf } = fixture("b");
  assert.equal(stateOf({ id: "same-room", workspaceId: "proj-a", hostId: "b" }).words, "Bob is working");
  assert.equal(stateOf({ id: "same-room", workspaceId: "missing" }).words, "Paused");
  assert.deepEqual(calls, ["b"]);
  assert.equal(stateOf({ id: "wait", workspaceId: "proj-a" }).words, "Waiting for you");
});
