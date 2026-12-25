import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { noteStartedHere, ONE_LEVEL_MAX, startedAtPlace, SUB_THREADS_ANCHOR_CAPABILITY, SUB_THREADS_CAPABILITY, subThreadAnchor, subThreadKey, subThreadTargets } from "../src/subThreads.ts";
import { threadKey } from "../src/phone/chatRoutes.ts";
import { withQuote } from "../src/phone/messageTools.ts";

// The phone's own functions are cut out of PhoneApp.tsx and run against stand-ins, so what is checked here
// is what a tap does: what goes to the host, where the quote lands and what opens.
const source = fs.readFileSync(new URL("../src/phone/PhoneApp.tsx", import.meta.url), "utf8").replace(/\r\n/g, "\n");
const from = source.indexOf("  async function subThreadFrom(");
const to = source.indexOf("  /** Fork from one message", from);
assert.ok(from >= 0 && to > from, "sub-thread functions not found");
const code = stripTypeScriptTypes(source.slice(from, to));

const bot = { seq: 7, originSeq: 3, speaker: { kind: "bot", id: "b1" }, text: "reply" };
const mine = { seq: 6, speaker: { kind: "user" }, text: "ask" };

function phone({ kind = "mac", caps = [SUB_THREADS_CAPABILITY, SUB_THREADS_ANCHOR_CAPABILITY], panes, rooms = [], post = true, listed } = {}) {
  const log = { calls: [], opened: [], notices: [], quotes: {}, picked: null, saved: [] };
  const hostId = kind === "server" ? "vps" : "local";
  const host = {
    machine: { kind, id: hostId },
    connection: { get: () => ({ status: "online" }) },
    supports: () => true,
    backend: {
      supports: (name) => caps.includes(name),
      call: async (name, args) => { log.calls.push([name, args]); },
      roomDelete: async () => {},
    },
  };
  const saved = panes ?? [{ id: "p1", workspaceId: "w1", title: "Parent" }];
  const deps = {
    subThreadBusy: { current: false }, startedHere: { current: new Map() }, noteStartedHere, startedAtPlace, panes: saved, chatView: { hosts: { [hostId]: { rooms } } },
    sessionHost: (pane) => pane.hostId ?? hostId,
    findRoom: (view, h, id) => view.hosts[h]?.rooms.find((row) => row.id === id) ?? null,
    phoneHost: () => host, toLink: (status) => status, setNotice: (text) => log.notices.push(text),
    rightsOf: () => ({ post, postWhy: "No posting." }), mac: { status: "online" }, downLine: () => "down",
    saveSession: async (change) => { log.saved.push(...change({ panes: [] }).panes); },
    refreshChats: async () => listed === undefined ? log.calls.map(([, args]) => ({ id: args.id })) : listed,
    setQuotes: (change) => { log.quotes = change(log.quotes); }, withQuote, threadKey,
    setFolded: () => {}, subThreadKey, words: String,
    openThread: (id) => log.opened.push(["thread", id]), openChatRow: (row) => log.opened.push(["row", row.hostId, row.id]),
    stillUpdating: () => false, subThreadAnchor, subThreadTargets, nameIn: (id) => id,
    partQuote: (message, part) => ({ id: message.speaker.id ?? "user", name: "Bot", text: part }),
    setSubThreadPick: (pick) => { log.picked = pick; },
    SUB_THREADS_CAPABILITY, SUB_THREADS_ANCHOR_CAPABILITY,
    crypto: { randomUUID: () => `new-${log.calls.length + 1}` },
  };
  const run = new Function(...Object.keys(deps), `${code}\nreturn { subThreadFrom, subThreadFromMessage, addToSubThread };`)(...Object.values(deps));
  return { ...run, log, hostId, parent: saved[0] };
}
const settle = () => new Promise((resolve) => setImmediate(resolve));

test("the reply icon sends both halves of the anchor, a plain sub-thread neither", async () => {
  const anchored = phone();
  anchored.subThreadFromMessage(anchored.parent, bot);
  await settle();
  assert.deepEqual(anchored.log.calls, [["sub_thread_create", { parentId: "p1", id: "new-1", fromSeq: 7, fromOriginSeq: 3 }]]);
  assert.deepEqual(anchored.log.opened, [["thread", "new-1"]]);
  assert.deepEqual(anchored.log.quotes, {});
  const plain = phone();
  await plain.subThreadFrom(plain.parent);
  assert.deepEqual(Object.keys(plain.log.calls[0][1]), ["parentId", "id"]);
});

test("a highlight's quote waits under the child's own key, for your own message without an anchor", async () => {
  for (const kind of ["mac", "server"]) {
    const p = phone({ kind });
    p.subThreadFromMessage(p.parent, mine, "ask");
    await settle();
    assert.deepEqual(Object.keys(p.log.calls[0][1]), ["parentId", "id"]);
    assert.deepEqual(Object.keys(p.log.quotes), [threadKey({ id: "new-1" }, p.hostId)]);
    assert.equal(p.log.saved.length, kind === "mac" ? 1 : 0);
  }
});

test("a chat is never written to the saved list, and opens from its machine's list", async () => {
  const chat = { id: "c1", hostId: "local", workspaceId: "chat" };
  const p = phone({ panes: [] });
  await p.subThreadFrom(chat, { quote: { id: "b1", name: "Bot", text: "x" } });
  assert.equal(p.log.saved.length, 0);
  assert.deepEqual(p.log.opened, [["row", "local", "new-1"]]);
  assert.deepEqual(Object.keys(p.log.quotes), [threadKey({ id: "new-1", hostId: "local" }, "")]);
  const unlisted = phone({ panes: [], listed: null });
  await unlisted.subThreadFrom(chat);
  assert.deepEqual(unlisted.log.opened, []);
  assert.match(unlisted.log.notices[0], /couldn't load it yet/);
  const denied = phone({ panes: [], post: false });
  await denied.subThreadFrom(chat);
  assert.deepEqual(denied.log.calls, []);
});

test("a second tap while one is being made does nothing", async () => {
  const p = phone();
  await Promise.all([p.subThreadFrom(p.parent), p.subThreadFrom(p.parent)]);
  assert.equal(p.log.calls.length, 1);
  await p.subThreadFrom(p.parent);
  assert.equal(p.log.calls.length, 2);
});

test("an older host gets no anchor, and one without sub-threads gets nothing", async () => {
  const older = phone({ caps: [SUB_THREADS_CAPABILITY] });
  older.subThreadFromMessage(older.parent, bot);
  await settle();
  assert.deepEqual(older.log.calls, []);
  older.subThreadFromMessage(older.parent, bot, "part");
  await settle();
  assert.deepEqual(Object.keys(older.log.calls[0][1]), ["parentId", "id"]);
  const none = phone({ caps: [] });
  await none.subThreadFrom(none.parent);
  assert.deepEqual(none.log.calls, []);
});

test("existing sub-threads are offered, and adding to one only quotes and opens it", async () => {
  const p = phone({ panes: [{ id: "p1", workspaceId: "w1", title: "Parent" }, { id: "s1", workspaceId: "w1", parentId: "p1", title: "Old" }] });
  p.subThreadFromMessage(p.parent, bot, "part");
  await settle();
  assert.deepEqual(p.log.calls, []);
  assert.deepEqual(p.log.picked.targets, [{ id: "s1", title: "Old", placeUnknown: true }]);
  p.addToSubThread("local", "s1", p.log.picked.quote);
  assert.deepEqual(Object.keys(p.log.quotes), [threadKey({ id: "s1" }, "local")]);
  assert.deepEqual(p.log.opened, [["thread", "s1"]]);
});

test("a sub-thread can't have its own, and the screen says so", async () => {
  const p = phone({ panes: [{ id: "s1", workspaceId: "w1", parentId: "p1" }] });
  await p.subThreadFrom(p.parent);
  const inCatalog = phone({ rooms: [{ id: "p1", parentId: "root" }] });
  await inCatalog.subThreadFrom(inCatalog.parent);
  assert.deepEqual([...p.log.calls, ...inCatalog.log.calls], []);
  assert.equal(ONE_LEVEL_MAX, "1-level max");
  assert.match(source, /const subThreadBlocked = openPane && \(openPane\.parentId \|\| openChat\?\.parentId \|\| openWork\?\.parentId \|\| findRoom\(chatView, openHostId, openPane\.id\)\?\.parentId\) \? ONE_LEVEL_MAX : undefined;/);
});

test("the icon and the highlight action are gated by owner, capability and sheet", () => {
  assert.match(source, /openPane && !openPane\.assistantTaskId \? phoneHost\(openHostId\)\?\.backend : undefined/);
  assert.match(source, /onSubThread: canSubThread \? /);
  assert.match(source, /actions\.onSubThread && actions\.subThreadAnchors && message\.speaker\.kind === "bot"/);
  assert.match(source, /worktreesOpen \|\| subThreadPick !== null;/);
  assert.match(source, /setSubThreadPick\(null\); \}, \[openKey, tab\]\)/);
});
