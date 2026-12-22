import test from "node:test";
import assert from "node:assert/strict";
import {
  canNavigateThreadCitation,
  cleanParentId,
  formatDeleteFamilyTitle,
  formatSubThreadCitation,
  isSubThread,
  isThreadCitationUrl,
  parseThreadCitationLink,
  projectSubThreads,
  subThreadAnchor,
  subThreadTargets,
  topLevelThreadCount,
} from "../src/subThreads.ts";
import { paneMenuItems } from "../src/paneMenu.ts";
import { readFolds } from "../src/phone/threadListRules.ts";
import { deleteThreadWords } from "../src/phone/threadDelete.ts";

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

test("readFolds preserves persisted sub-thread fold keys and drops invalid entries", () => {
  const folds = readFolds(JSON.stringify({
    "sub:mac:p1": true,
    "sub:vps:p2": false,
    "project:proj-1": true,
    "unknown:foo": true,
    "sub:bad": "yes",
  }));
  assert.deepEqual(folds, {
    "sub:mac:p1": true,
    "sub:vps:p2": false,
    "project:proj-1": true,
  });
});

test("deleteThreadWords includes sub-thread count for family deletes", () => {
  const single = deleteThreadWords("Auth refactor", 0);
  assert.equal(single.title, "Delete Auth refactor?");
  assert.equal(single.action, "Delete thread");

  const family = deleteThreadWords("Auth refactor", 2);
  assert.equal(family.title, "Delete Auth refactor and 2 sub-threads?");
  assert.equal(family.action, "Delete family");
  assert.match(family.body, /2 sub-threads/);
});

test("parseThreadCitationLink validates internal apex-thread URIs and rejects malformed links", () => {
  assert.equal(isThreadCitationUrl("apex-thread://child-1#m1"), true);
  assert.equal(isThreadCitationUrl("https://example.com"), false);
  assert.deepEqual(parseThreadCitationLink("apex-thread://child-1#msg-1"), {
    roomId: "child-1",
    messageRef: "msg-1",
  });
  assert.deepEqual(parseThreadCitationLink("apex-thread://child-1#seq:4"), {
    roomId: "child-1",
    messageRef: "seq:4",
  });
  assert.deepEqual(parseThreadCitationLink("apex-thread://child-1"), {
    roomId: "child-1",
    messageRef: null,
  });
  assert.equal(parseThreadCitationLink("apex-thread://../escape#m1"), null);
  assert.equal(parseThreadCitationLink("apex-thread://a/b#m1"), null);
  assert.equal(parseThreadCitationLink("https://example.com"), null);
});

test("canNavigateThreadCitation allows only direct same-host live parent <-> child jumps", () => {
  const rows = [
    { id: "p1", hostId: "mac" },
    { id: "c1", hostId: "mac", parentId: "p1" },
    { id: "c2", hostId: "mac", parentId: "p1" },
    { id: "c3", hostId: "mac", parentId: "p1", trashedAt: 12345 },
    { id: "c1", hostId: "vps", parentId: "p1" },
    { id: "p1", hostId: "vps" },
  ];
  assert.equal(canNavigateThreadCitation("mac", "p1", "c1", rows), true);
  assert.equal(canNavigateThreadCitation("mac", "c1", "p1", rows), true);
  assert.equal(canNavigateThreadCitation("mac", "c1", "c2", rows), false); // sibling denied
  assert.equal(canNavigateThreadCitation("mac", "p1", "c3", rows), false); // trashed denied
  assert.equal(canNavigateThreadCitation("mac", "p1", "forged", rows), false); // missing denied
  assert.equal(canNavigateThreadCitation("other", "p1", "c1", rows), false); // cross-host denied
});

test("phone Work thread menu offers New sub-thread, disabled inside a child", async () => {
  const { readFileSync } = await import("node:fs");
  const source = readFileSync(new URL("../src/phone/PhoneApp.tsx", import.meta.url), "utf8");
  const start = source.indexOf('{menu?.kind === "thread" && menuPane && (() => {');
  assert.ok(start > 0, "phone Work thread menu exists");
  const menu = source.slice(start, source.indexOf('label="Delete thread…"', start));
  assert.match(menu, /label="New sub-thread" detail=\{menuPane\.parentId \? "1-level max"/);
  assert.match(menu, /disabled=\{Boolean\(menuPane\.parentId\)\}/);
  assert.ok(menu.includes("onClick={() => { void subThreadFrom(menuPane); }}"));
  assert.ok(menu.indexOf('label="New sub-thread"') < menu.indexOf('"Unpin" : "Pin"'), "sits above Pin");
  const fn = source.slice(source.indexOf("async function subThreadFrom("), source.indexOf("async function forkFrom("));
  for (const [needle, why] of [
    ['"sub_thread_create", { parentId: parent.id, id, ...', "creates on the host"],
    ["await saveSession(", "Mac-session hosts save the child pane like a new thread"],
    ["parentId: parent.id, activeAt", "the saved pane keeps its parent"],
    ["roomDelete(id)", "rolls back the room when the save fails"],
    ["[`sub:${subThreadKey(hId, parent.id)}`]: false", "unfolds the parent"],
    ["openThread(id)", "opens the new child"],
  ]) assert.ok(fn.includes(needle), why);
});

test("desktop Pinned and Recents show a sub-thread's ↳ between the dot and the title", async () => {
  const { readFileSync } = await import("node:fs");
  const source = readFileSync(new URL("../src/Sidebar.tsx", import.meta.url), "utf8");
  const dot = source.indexOf('<span className={`dot ${sub?.folded');
  const mark = source.indexOf('{flat && !sub && pane.parentId && (', dot);
  const title = source.indexOf("{pane.kind === \"chat\" ? <span className=\"pane-row-clip\">", dot);
  assert.ok(dot > 0 && mark > dot && mark < title, "the inline ↳ renders after the dot and before the title");
  assert.ok(source.slice(mark, title).includes('className="sub-thread-mark inline"'));
});

test("subThreadAnchor names an agent's reply and nothing else", () => {
  const bot = { kind: "bot", id: "b" };
  assert.deepEqual(subThreadAnchor({ seq: 9, originSeq: 4, speaker: bot }), { fromSeq: 9, fromOriginSeq: 4 });
  assert.deepEqual(subThreadAnchor({ seq: 9, speaker: bot }), { fromSeq: 9, fromOriginSeq: 9 });
  assert.deepEqual(subThreadAnchor({ seq: 9, originSeq: 0, speaker: bot }), { fromSeq: 9, fromOriginSeq: 0 });
  assert.equal(subThreadAnchor({ seq: 9, originSeq: 4, speaker: { kind: "human" } }), undefined);
});

test("subThreadTargets lists a thread's live sub-threads on its own machine, newest first", () => {
  const row = (id, over = {}) => ({ id, hostId: "mac", parentId: "p", title: id.toUpperCase(), ...over });
  const rows = [
    row("old", { updatedAt: 10 }),
    row("active", { activeAt: 30, updatedAt: 1 }),
    row("updated", { updatedAt: 20 }),
    row("never"),
    row("updated", { updatedAt: 99 }),
    row("elsewhere", { hostId: "vps" }),
    row("archived", { archived: true }),
    row("trashed", { trashedAt: 5 }),
    row("cousin", { parentId: "q" }),
    row("p", { parentId: undefined }),
  ];
  assert.deepEqual(subThreadTargets(rows, "mac", "p"), [
    { id: "active", title: "ACTIVE", usedAt: 30 },
    { id: "updated", title: "UPDATED", usedAt: 20 },
    { id: "old", title: "OLD", usedAt: 10 },
    { id: "never", title: "NEVER" },
  ]);
  // A missing host id and "local" are the same machine.
  assert.deepEqual(subThreadTargets([row("a", { hostId: undefined })], "local", "p"), [{ id: "a", title: "A" }]);
  assert.deepEqual(subThreadTargets([row("a", { hostId: "local" })], undefined, "p"), [{ id: "a", title: "A" }]);
});
