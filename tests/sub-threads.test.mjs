import test from "node:test";
import assert from "node:assert/strict";
import {
  cleanParentId,
  formatDeleteFamilyTitle,
  formatSubThreadCitation,
  isSubThread,
  projectSubThreads,
  topLevelThreadCount,
} from "../src/subThreads.ts";
import { paneMenuItems } from "../src/paneMenu.ts";

test("projectSubThreads groups direct children by host and keeps top-level count separate", () => {
  const rows = [
    { id: "p1", hostId: "mac", title: "Auth refactor" },
    { id: "c1", hostId: "mac", parentId: "p1", title: "Token reuse test" },
    { id: "c2", hostId: "mac", parentId: "p1", title: "Key rotation cases" },
    { id: "p2", hostId: "mac", title: "Settings save sequence" },
    // Same ID on a different host must stay completely isolated.
    { id: "p1", hostId: "vps", title: "Remote root" },
    { id: "c-orphan", hostId: "vps", parentId: "missing-root", title: "Orphan child" },
    // Self-reference is cleaned away safely.
    { id: "self", hostId: "mac", parentId: "self", title: "Self root" },
  ];

  const projected = projectSubThreads(rows);
  assert.equal(projected.topLevelCount, 4);
  assert.equal(topLevelThreadCount(rows), 4);
  assert.equal(projected.orphans.length, 1);
  assert.equal(projected.orphans[0].id, "c-orphan");

  const macP1 = projected.groups.find((g) => g.root.hostId === "mac" && g.root.id === "p1");
  assert.ok(macP1);
  assert.deepEqual(macP1.children.map((c) => c.id), ["c1", "c2"]);

  const vpsP1 = projected.groups.find((g) => g.root.hostId === "vps" && g.root.id === "p1");
  assert.ok(vpsP1);
  assert.equal(vpsP1.children.length, 0);

  assert.equal(cleanParentId("self", "self"), undefined);
  assert.equal(isSubThread({ id: "c1", parentId: "p1" }), true);
  assert.equal(isSubThread({ id: "p1" }), false);
});

test("formatDeleteFamilyTitle handles 0, 1, and multiple sub-threads", () => {
  assert.equal(formatDeleteFamilyTitle("Auth refactor", 0), "Delete Auth refactor?");
  assert.equal(formatDeleteFamilyTitle("Auth refactor", 1), "Delete Auth refactor and 1 sub-thread?");
  assert.equal(formatDeleteFamilyTitle("Auth refactor", 2), "Delete Auth refactor and 2 sub-threads?");
});

test("formatSubThreadCitation formats source line with count and timestamp", () => {
  const line = formatSubThreadCitation({
    targetId: "c1",
    targetTitle: "Token reuse test",
    citedCount: 2,
    latestCitedAt: Date.UTC(2026, 11, 20, 18, 42, 0),
  });
  assert.match(line, /^Token reuse test · 2 messages · /);
  const single = formatSubThreadCitation({
    targetId: "c1",
    targetTitle: "Token reuse test",
    citedCount: 1,
  });
  assert.equal(single, "Token reuse test · 1 message");
});

test("paneMenuItems places New sub-thread directly above Fork and disables inside a child", () => {
  const terminal = { running: false, installed: true, tool: "Claude", folder: "/tmp" };
  const rootItems = paneMenuItems("chat", terminal, { address: "" }, { isSubThread: false });
  const subIdx = rootItems.findIndex((i) => i.action === "new_sub_thread");
  const forkIdx = rootItems.findIndex((i) => i.action === "fork");
  assert.ok(subIdx >= 0);
  assert.equal(subIdx + 1, forkIdx);
  assert.equal(rootItems[subIdx].label, "New sub-thread");
  assert.equal(rootItems[subIdx].disabled, false);

  const childItems = paneMenuItems("chat", terminal, { address: "" }, { isSubThread: true });
  const childSub = childItems.find((i) => i.action === "new_sub_thread");
  assert.ok(childSub);
  assert.equal(childSub.disabled, true);
  assert.equal(childSub.hint, "1-level max");
  assert.equal(childSub.reason, "1-level max");
});
