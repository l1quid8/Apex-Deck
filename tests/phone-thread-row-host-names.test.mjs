import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { findRoom } from "../src/chatCatalog.ts";
import { speakerLabel } from "../src/copyNames.ts";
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
assert.match(panel, /nameOf=\{workingName\}/);
const callback = app.match(/  const workingName = [\s\S]*?\n  \};/)?.[0];
assert.ok(callback, "PhoneApp's workingName callback");
const makeWorkingName = new Function(
  "rostersRef", "queueKey", "findRoom", "catalogRef", "rosterFor", "speakerLabel", "openHostId",
  stripTypeScriptTypes(callback) + "\nreturn workingName;"
);

function fixture(openHostId, watching = {}) {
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
  const rosters = new Map();
  const catalog = { hosts: {} };
  const nameOf = makeWorkingName({ current: rosters }, machineThreadKey, findRoom, { current: catalog }, rosterFor, speakerLabel, openHostId);
  const stateOf = new Function("workspaceOf", "workspaceHost", "machineThreadKey", "machineNote", "linkOf", "waiting", "busy", "watching", "nameOf", "threadState", row + "\nreturn stateOf;")(
    pane => workspaces.find(w => w.id === pane.workspaceId), workspaceHost, machineThreadKey, machineNote,
    id => links.find(l => l.id === id) ?? null, waits, working, watching, nameOf, threadState
  );
  return { calls, stateOf, rosters, catalog };
}

test("a namesake worker is labelled by the row's host, not the currently open host", () => {
  for (const openHostId of ["a", "b"]) {
    const { calls, stateOf } = fixture(openHostId);
    assert.equal(stateOf({ id: "same-room", workspaceId: "proj-a" }).words, "Alice is working");
    assert.equal(stateOf({ id: "same-room", workspaceId: "proj-b" }).words, "Bob is working");
    assert.deepEqual(calls, ["a", "b"]);
  }
});

test("the row prefers its thread nickname, then its catalog name, before host profiles", () => {
  const { calls, stateOf, rosters, catalog } = fixture("a");
  const pane = { id: "same-room", workspaceId: "proj-b" };
  catalog.hosts.b = { rooms: [{ id: pane.id, bots: [{ id: "same", name: "Nova" }] }] };
  rosters.set(machineThreadKey("a", pane.id), { participants: [{ id: "same", display_name: "Other host" }] });
  assert.equal(stateOf(pane).words, "Nova is working");
  rosters.set(machineThreadKey("b", pane.id), { participants: [{ id: "same", display_name: "Atlas" }] });
  assert.equal(stateOf(pane).words, "Atlas is working");
  assert.deepEqual(calls, []);
});

test("a missing worker on the row's host shows neither its ID nor another host's name", () => {
  const { calls, stateOf } = fixture("a");
  assert.equal(stateOf({ id: "unknown", workspaceId: "proj-b" }).words, "Agent is working");
  assert.deepEqual(calls, ["b"]);
});

test("explicit row host overrides its workspace; missing host and pending questions remain unchanged", () => {
  const { calls, stateOf } = fixture("b");
  assert.equal(stateOf({ id: "same-room", workspaceId: "proj-a", hostId: "b" }).words, "Bob is working");
  assert.equal(stateOf({ id: "same-room", workspaceId: "missing" }).words, "Paused");
  assert.deepEqual(calls, ["b"]);
  assert.equal(stateOf({ id: "wait", workspaceId: "proj-a" }).words, "Waiting for you");
});

test("a watcher uses its own thread and host name and never duplicates a working agent", () => {
  const { calls, stateOf, rosters } = fixture("a", {
    [machineThreadKey("b", "background")]: ["same"],
    [machineThreadKey("b", "same-room")]: ["same"],
  });
  const pane = { id: "background", workspaceId: "proj-b" };
  assert.equal(stateOf(pane).words, "Bob is watching");
  assert.equal(stateOf({ ...pane, workspaceId: "proj-a" }).words, "");
  rosters.set(machineThreadKey("b", pane.id), { participants: [{ id: "same", display_name: "Atlas" }] });
  assert.equal(stateOf(pane).words, "Atlas is watching");
  assert.equal(stateOf({ ...pane, id: "same-room" }).words, "Bob is working");
  assert.deepEqual(calls, ["b", "b"]);
});
