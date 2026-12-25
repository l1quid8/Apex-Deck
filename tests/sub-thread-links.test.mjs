import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { parseChatEntry } from "../src/chatCatalog.ts";
import { visibleReply } from "../src/replyDecision.ts";
import { messageAtOrigin, originRef, parentThread, parseOriginRef, placeSubThreads, subThreadTargets } from "../src/subThreads.ts";

// A sub-thread and its parent link to each other inside the conversation: ↰ at the top of the sub-thread,
// ↳ under the parent's reply it was started from. Here: where each row goes, what it says and what a press opens.

const { transform } = createRequire(import.meta.url)("sucrase");
const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8").replace(/\r\n/g, "\n");
const chat = read("../src/ChatPane.tsx"), app = read("../src/App.tsx"), talk = read("../src/TalkOnlyChat.tsx"), phone = read("../src/phone/PhoneApp.tsx");
const between = (source, start, end) => {
  const from = source.indexOf(start), to = source.indexOf(end, from);
  assert.ok(from >= 0 && to > from, `found ${start}`);
  return source.slice(from, to);
};

const human = (seq, at, originSeq) => ({ seq, at, originSeq, speaker: { kind: "human" }, text: "" });
const bot = (seq, at, originSeq) => ({ seq, at, originSeq, speaker: { kind: "bot", id: "b" }, text: "" });
const ids = (list) => (list ?? []).map((target) => target.id);
const child = (id, more = {}) => ({ id, title: id, ...more });

test("a sub-thread sits under the reply it was started from, by its stable place", () => {
  // The transcript was cut back and grew again, so seq and originSeq differ.
  const messages = [human(0, 10, 0), bot(1, 20, 1), human(2, 50, 6), bot(3, 60, 7)];
  const placed = placeSubThreads(messages, [child("late", { branchOriginSeq: 7, startedAt: 70 }), child("early", { branchOriginSeq: 1, startedAt: 90 })]);
  assert.deepEqual(ids(placed.after.get(3)), ["late"]);
  assert.deepEqual(ids(placed.after.get(1)), ["early"]);
  assert.deepEqual(placed.first, []);
  assert.equal(messageAtOrigin([bot(4)], 4).seq, 4, "a message saved before originSeq was kept goes by its position");
});

test("one from the menu, or whose reply was reverted away, goes where the thread was when it was started", () => {
  const messages = [human(0, 10, 0), bot(1, 20, 1), human(2, 50, 6)];
  const placed = placeSubThreads(messages, [
    child("menu", { startedAt: 30 }), child("reverted", { branchOriginSeq: 3, startedAt: 40 }), child("newest", { startedAt: 99 }),
    child("mine", { branchOriginSeq: 6, startedAt: 15 }), child("before", { startedAt: 5 }), child("old"),
  ]);
  assert.deepEqual(ids(placed.after.get(1)), ["menu", "reverted"]);
  assert.deepEqual(ids(placed.after.get(2)), ["newest"]);
  assert.deepEqual(ids(placed.after.get(0)), ["mine"], "your own message is never an anchor");
  assert.deepEqual(ids(placed.first), ["old", "before"], "no time, or before the first message: above them all");
});

test("several on one reply are oldest first, and using one doesn't move it", () => {
  const messages = [bot(0, 10, 0)];
  const rows = (used) => [
    { id: "b", hostId: "mac", parentId: "p", title: "B", branchOriginSeq: 0, subThreadStartedAt: 30, updatedAt: used },
    { id: "a", hostId: "mac", parentId: "p", title: "A", branchOriginSeq: 0, subThreadStartedAt: 20, updatedAt: 50 },
    { id: "put-away", hostId: "mac", parentId: "p", title: "C", branchOriginSeq: 0, archived: true },
    { id: "trashed", hostId: "mac", parentId: "p", title: "D", branchOriginSeq: 0, trashedAt: 9 },
    { id: "elsewhere", hostId: "vps", parentId: "p", title: "E", branchOriginSeq: 0 },
  ];
  for (const used of [40, 60]) assert.deepEqual(ids(placeSubThreads(messages, subThreadTargets(rows(used), "mac", "p")).after.get(0)), ["a", "b"]);
});

test("the parent is named by its title now, and can't be opened from Trash or once it is gone", () => {
  const rows = [{ id: "p", hostId: "mac", title: "Auth" }, { id: "t", hostId: "mac", title: "Old", trashedAt: 5 }, { id: "gone", hostId: "vps", title: "Other machine" }];
  assert.deepEqual(parentThread(rows, "mac", "c", "p"), { id: "p", title: "Auth", open: true });
  assert.deepEqual(parentThread(rows, "mac", "c", "t"), { id: "t", title: "Old", open: false });
  assert.deepEqual(parentThread(rows, "mac", "c", "gone"), { id: "gone", open: false });
  assert.equal(parentThread(rows, "mac", "p", undefined), undefined);
});

test("the reference back to the reply survives a round trip and is no other kind", () => {
  assert.equal(parseOriginRef(originRef(0)), 0);
  assert.equal(originRef(undefined), null);
  assert.equal(originRef(null), null);
  for (const ref of [null, "seq:4", "origin:", "origin:-1", "msg-1"]) assert.equal(parseOriginRef(ref), null);
});

test("the thread list keeps where a sub-thread was started, and only for a sub-thread", () => {
  const row = (more) => parseChatEntry("mac", { id: "c", kind: "work", title: "T", ...more });
  const kept = row({ parentId: "p", branchOriginSeq: 0, subThreadStartedAt: 1700000000000 });
  assert.deepEqual([kept.branchOriginSeq, kept.subThreadStartedAt], [0, 1700000000000]);
  assert.deepEqual(parseChatEntry("mac", kept), kept, "the phone's saved copy reads back the same");
  for (const odd of [{ branchOriginSeq: 3, subThreadStartedAt: 5 }, { parentId: "p" }, { parentId: "p", branchOriginSeq: -1, subThreadStartedAt: "x" }]) {
    assert.equal("branchOriginSeq" in row(odd), false);
    assert.equal("subThreadStartedAt" in row(odd), false);
  }
});

/** The rows' own components, drawn to plain objects. `open` is whether the quote is expanded. */
function links(open = false) {
  const code = transform(read("../src/SubThreadLinks.tsx").replace(/^import .*$/gm, "").replace(/^export /gm, ""), { transforms: ["typescript", "jsx"], jsxRuntime: "classic" }).code;
  const React = { createElement: (type, props, ...children) => typeof type === "function" ? type({ ...props }) : { type, props: props ?? {}, children: children.flat(9).filter((c) => c !== false && c != null) } };
  const toggled = [];
  const made = new Function("React", "useState", "visibleReply", "splitTldr", `${code}\nreturn { ParentThreadLink, SubThreadLinks };`)(React, () => [open, (change) => toggled.push(change(open))], visibleReply, (text) => ({ text }));
  return { ...made, toggled };
}
const text = (node) => typeof node === "string" ? node : (node.children ?? []).map(text).join("");
const seed = { parentId: "p", parentTitle: "Auth when it started", branchOriginSeq: 3, createdAt: 1,
  prompt: { human: true, originSeq: 2, speakerLabel: "You", text: "seq or origin_seq?" },
  reply: { human: false, originSeq: 3, speakerLabel: "Opussy", text: "origin_seq.", truncated: true } };

test("the ↰ row names the parent and opens it, with the reply it was started from under it", () => {
  const { ParentThreadLink, toggled } = links();
  let opened = 0;
  const [row, quote] = ParentThreadLink({ parent: { id: "p", title: "Auth", open: true }, seed, onOpen: () => { opened += 1; } }).children;
  assert.equal(text(row), "Auth", "the title alone: no words about parents or sub-threads");
  assert.equal(row.props["aria-label"], "Back to Auth");
  row.props.onClick();
  assert.equal(opened, 1);
  assert.deepEqual(quote.children.map(text), ["Youseq or origin_seq?", "Opussyorigin_seq.…"]);
  assert.equal(quote.props["aria-expanded"], false);
  quote.props.onClick();
  assert.deepEqual(toggled, [true]);
});

test("without a saved copy there's only the row, and a parent that can't open says why", () => {
  const { ParentThreadLink } = links();
  const menu = ParentThreadLink({ parent: { id: "p", title: "Auth", open: true }, seed: { ...seed, prompt: null, reply: null }, onOpen() {} });
  assert.equal(menu.children.length, 1);
  const other = ParentThreadLink({ parent: { id: "p2", title: "Other", open: true }, seed, onOpen() {} });
  assert.equal(other.children.length, 1, "a copy that names another parent is not shown");
  const [gone] = ParentThreadLink({ parent: { id: "p", open: false }, seed, onOpen() {} }).children;
  assert.equal(text(gone), "Auth when it started");
  assert.equal(gone.props.disabled, true);
  assert.match(gone.props.title, /Trash or was deleted/);
});

test("each ↳ row names its sub-thread and opens that one", () => {
  const opened = [];
  const rows = links().SubThreadLinks({ targets: [child("a"), child("b")], onOpen: (id) => opened.push(id) }).children;
  assert.deepEqual(rows.map(text), ["a", "b"]);
  assert.deepEqual(rows.map((row) => row.props["aria-label"]), ["Open sub-thread a", "Open sub-thread b"]);
  rows[1].props.onClick();
  assert.deepEqual(opened, ["b"]);
});

test("the desktop shows the rows in the conversation, in deck threads and chats, only where they can open", () => {
  assert.match(chat, /parentThread && roomReady && onOpenThreadCitation && <ParentThreadLink/);
  assert.match(chat, /targets\?\.length && onOpenThreadCitation\n/);
  assert.match(chat, /setStartedFrom\(saved\.subThreadSeed \?\? null\)/);
  assert.match(chat, /onCitationRevealed\?\.\(citationReveal\.id, origin === null\)/, "a reverted reply still opens the parent quietly");
  assert.match(app, /const rows = [^\n]*assistantTaskId \? \[\] : threadRows\(hostId\);/, "a task's thread belongs to its assistant");
  assert.match(app, /subThreads: subThreadTargets\(rows, hostId, pane\.id\),\n\s*parentThread: parentThread\(rows, hostId, pane\.id, pane\.parentId\),/);
  assert.match(talk, /parentThread=\{parentThread\(rooms, row\.hostId, row\.id, row\.parentId\)\}/);
  const head = between(chat, "const headBots", "const status: ThreadStatus");
  assert.doesNotMatch(head, /parentThread|SubThreadLinks/, "the title area stays title only");
});

/** The phone's own functions, cut from its source and run against stand-ins. */
function phoneLinks({ panes, rooms, open, openHostId = "mac" }) {
  const js = transform(`${between(phone, "  function threadRows(", "  /** Add the quote to an existing")}\n${between(phone, "  function openLinkedThread(", "  /** Fork from one message")}`, { transforms: ["typescript"] }).code;
  const log = { opened: [], notices: [] }, replyJump = { current: "old" };
  const scope = {
    panes, chatView: { hosts: { mac: { rooms } } }, openHostId, openPane: open, openChat: null, replyJump, parseOriginRef,
    sessionHost: (pane) => pane.hostId ?? "mac", findRoom: (view, host, id) => view.hosts[host]?.rooms.find((row) => row.id === id) ?? null,
    canNavigateThreadCitation: (host, source, target, rows) => rows.some((row) => row.id === target && !row.trashedAt),
    setNotice: (words) => log.notices.push(words), openThread: (id) => log.opened.push(["thread", id]), openChatRow: (row) => log.opened.push(["row", row.hostId, row.id]),
  };
  return { log, replyJump, ...new Function(...Object.keys(scope), `${js}\nreturn { threadRows, openLinkedThread };`)(...Object.values(scope)) };
}

test("the phone overlays its saved threads with what the machine says of each", () => {
  const { threadRows } = phoneLinks({ open: { id: "p" },
    panes: [{ id: "p", title: "Parent" }, { id: "c", title: "Mine", activeAt: 5 }, { id: "new", title: "New sub-thread", parentId: "p", activeAt: 70 }, { id: "far", hostId: "vps", title: "Far" }],
    rooms: [{ id: "c", hostId: "mac", title: "Listed", parentId: "p", branchOriginSeq: 4, subThreadStartedAt: 60 }, { id: "only", hostId: "mac", title: "Only listed", parentId: "p" }, { id: "moved", hostId: "mac", title: "Moved", movedTo: { host: "x", room: "y" } }] });
  assert.deepEqual(threadRows("mac").map((row) => row.id), ["p", "c", "new", "only"]);
  assert.deepEqual(subThreadTargets(threadRows("mac"), "mac", "p").map(({ id, title, branchOriginSeq, startedAt }) => [id, title, branchOriginSeq, startedAt]),
    [["new", "New sub-thread", undefined, 70], ["c", "Mine", 4, 60], ["only", "Only listed", undefined, undefined]]);
});

test("a tap on the phone opens the other thread, and ↰ lands on the reply", () => {
  const places = { open: { id: "c" }, panes: [{ id: "p", title: "Parent" }, { id: "c", title: "Child", parentId: "p" }], rooms: [{ id: "talk", hostId: "mac", kind: "chat", title: "Chat" }, { id: "bin", hostId: "mac", title: "Bin", trashedAt: 1 }] };
  const up = phoneLinks(places);
  up.openLinkedThread({ roomId: "p", messageRef: originRef(4) });
  assert.deepEqual(up.log.opened, [["thread", "p"]]);
  assert.deepEqual(up.replyJump.current, { room: "p", originSeq: 4 });
  const plain = phoneLinks(places);
  plain.openLinkedThread({ roomId: "talk", messageRef: null });
  assert.deepEqual(plain.log.opened, [["row", "mac", "talk"]]);
  assert.equal(plain.replyJump.current, null);
  const gone = phoneLinks(places);
  gone.openLinkedThread({ roomId: "bin", messageRef: null });
  assert.deepEqual([gone.log.opened, gone.log.notices], [[], ["Source unavailable."]]);
});

test("the phone draws the rows in the conversation, and after a folded run of goal replies", () => {
  assert.match(phone, /className="ph-chat-content">\n\s*\{props\.parentThread && linksReady && <ParentThreadLink/);
  assert.match(phone, /renderMessage\(message\),\.\.\.linksAfter\(message\)\]/);
  assert.match(phone, /<\/RunnerWork>,\.\.\.group\.flatMap\(linksAfter\)\]/);
  assert.match(phone, /if \(!openPane \|\| openPane\.assistantTaskId \|\| viewingPending\) return null;/);
});
