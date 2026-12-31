import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { parseChatEntry } from "../src/chatCatalog.ts";
import { visibleReply } from "../src/replyDecision.ts";
import { pickOpenPane } from "../src/phone/chatRoutes.ts";
import { canNavigateThreadCitation, cleanParentId, messageAtOrigin, noteStartedHere, originRef, parentThread, parseOriginRef, placeSubThreads, resolveThreadCitationSeq, startedAtPlace, subThreadKey, subThreadTargets } from "../src/subThreads.ts";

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
  const made = new Function("React", "useState", "visibleReply", "splitTldr", `${code}\nreturn { ParentThreadLink, SubThreadLinks };`)(React, () => [open, (next) => toggled.push(next)], visibleReply, (text) => ({ text }));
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

test("opening the quote stops following the end first, on both screens, and folding it goes by where you are", () => {
  const props = { parent: { id: "p", title: "Auth", open: true }, seed, onOpen() {} };
  for (const open of [false, true]) {
    const heard = [], { ParentThreadLink, toggled } = links(open);
    ParentThreadLink({ ...props, onQuote: (next) => heard.push([next, toggled.length]) }).children[1].props.onClick();
    assert.deepEqual(heard, [[!open, 0]], "before its height changes");
  }
  for (const source of [chat, phone]) assert.match(source, /<ParentThreadLink [^\n]*onQuote=\{onStartedFrom\}/);
  const cut = (source, end, scope) => new Function(...Object.keys(scope), `${transform(between(source, "  const onStartedFrom = (", end), { transforms: ["typescript"] }).code}\nreturn onStartedFrom;`)(...Object.values(scope));
  const frames = [], requestAnimationFrame = (run) => frames.push(run);
  const manualUp = { current: false }, stuck = { current: true };
  const desk = cut(chat, "  const jumpToLatest = ", { manualUp, stuck, requestAnimationFrame, onTranscriptScroll: () => { stuck.current = !manualUp.current; } });
  desk(true);
  assert.deepEqual([stuck.current, frames.length], [false, 0]);
  desk(false); frames.pop()();
  assert.equal(stuck.current, true);
  const near = [], box = { scrollTop: 0, scrollHeight: 500, clientHeight: 500 };
  const small = cut(phone, "  const resizedRef = ", { props: { onScrolled: (at) => near.push(at) }, chatRef: { current: box }, requestAnimationFrame, isAtBottom: (top, height, view) => height - top - view < 40 });
  small(true); small(false); frames.pop()();
  box.scrollHeight = 2000;
  small(false); frames.pop()();
  assert.deepEqual(near, [false, true, false]);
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
  assert.match(chat, /onCitationRevealed\?\.\(citationReveal\.id, !isOrigin\)/, "a reverted reply still opens the parent quietly");
  assert.match(app, /const rows = [^\n]*assistantTaskId \? \[\] : threadRows\(hostId\);/, "a task's thread belongs to its assistant");
  assert.match(app, /subThreads: subThreadTargets\(rows, hostId, pane\.id\),\n\s*parentThread: parentThread\(rows, hostId, pane\.id, pane\.parentId\),/);
  assert.match(talk, /parentThread=\{parentThread\(rooms, row\.hostId, row\.id, row\.parentId\)\}/);
  const head = between(chat, "const headBots", "const status: ThreadStatus");
  assert.doesNotMatch(head, /parentThread|SubThreadLinks/, "the title area stays title only");
});

/** The phone's own functions, cut from its source. What decides a jump is the real code; only the screen is a stand-in. */
function phoneLinks({ panes, rooms = [], open, openHostId = "mac", started = new Map() }) {
  const js = transform(`${between(phone, "  function threadRows(", "  /** Add the quote to an existing")}\n${between(phone, "  function openLinkedThread(", "  /** Fork from one message")}`, { transforms: ["typescript"] }).code;
  const places = between(phone, "const chatPlaces = useMemo(() => {", "  }, [chatView]);").replace("const chatPlaces = useMemo(() => {", "");
  const log = { at: { openHost: "before", openId: "before" }, notices: [] }, replyJump = { current: null };
  const chatView = { hosts: { mac: { rooms: rooms.map((row) => ({ hostId: "mac", kind: "work", cwd: "/w", folderName: "w", ...row })) } } };
  const chatPlaces = new Function("chatView", "chatSpace", "workSpace", "folderName", transform(places, { transforms: ["typescript"] }).code)(chatView, (host) => `chats:${host}`, (host, cwd) => `work:${host}:${cwd}`, String);
  const go = (openHost, openId) => Object.assign(log.at, { openHost, openId });
  const scope = {
    panes, chatView, chatPlaces, openHostId, openPane: open, openChat: null, replyJump, startedAtPlace, startedHere: { current: started },
    pickOpenPane, canNavigateThreadCitation, sessionHost: (pane) => pane.hostId ?? "mac",
    findRoom: (view, host, id) => view.hosts[host]?.rooms.find((row) => row.id === id) ?? null,
    setNotice: (words) => log.notices.push(words), openThread: (id) => go(null, id), openChatRow: (row) => go(row.hostId, row.id), setOpenHost: (host) => { log.at.openHost = host; },
  };
  return { log, replyJump, ...new Function(...Object.keys(scope), `${js}\nreturn { threadRows, openLinkedThread };`)(...Object.values(scope)) };
}

test("the phone overlays its saved threads with what the machine says of each", () => {
  const started = new Map();
  noteStartedHere(started, "mac", "new", { fromSeq: 5, fromOriginSeq: 9 });
  const { threadRows } = phoneLinks({ open: { id: "p" }, started,
    panes: [{ id: "p", title: "Parent" }, { id: "c", title: "Mine", activeAt: 5 }, { id: "new", title: "New sub-thread", parentId: "p", activeAt: 71 }, { id: "far", hostId: "vps", title: "Far" }],
    rooms: [{ id: "c", title: "Listed", parentId: "p", branchOriginSeq: 4, subThreadStartedAt: 60 }, { id: "only", title: "Only listed", parentId: "p" }, { id: "moved", title: "Moved", movedTo: { host: "x", room: "y" } }] });
  assert.deepEqual(threadRows("mac").map((row) => row.id), ["p", "c", "new", "only"]);
  assert.deepEqual(subThreadTargets(threadRows("mac"), "mac", "p").map(({ id, title, branchOriginSeq, startedAt }) => [id, title, branchOriginSeq, startedAt]),
    [["new", "New sub-thread", 9, undefined], ["c", "Mine", 4, 60], ["only", "Only listed", undefined, undefined]]);
});

/** The desktop's rows for one machine, from App's own code. */
function deskRows({ panes, rooms, started = new Map() }) {
  const js = transform(between(app, "  const threadRows = (hostId: string)", "  /** Delete a thread once"), { transforms: ["typescript"] }).code;
  const scope = { chats: { catalog: { hosts: rooms ? { mac: { rooms } } : {} } }, viewPanes: panes.map((pane) => ({ kind: "chat", ...pane })), hostOfPane: () => ({ hostId: "mac" }), deleting: new Set(), startedAtPlace, startedHere: { current: started } };
  return new Function(...Object.keys(scope), `${js}\nreturn threadRows("mac");`)(...Object.values(scope));
}

test("after a restart an older sub-thread has no link until its machine lists it, never one under the wrong reply", () => {
  const messages = [human(0, 10, 0), bot(1, 20, 1), human(2, 50, 2), bot(3, 60, 3)];
  // Started from the first reply, last used long after the last one.
  const panes = [{ id: "p", title: "Parent" }, { id: "old", title: "Old", parentId: "p", activeAt: 900 }];
  const listed = [{ id: "old", hostId: "mac", title: "Old", parentId: "p", branchOriginSeq: 1, subThreadStartedAt: 30 }];
  const screens = { desktop: (rooms, started) => deskRows({ panes, rooms, started }), phone: (rooms, started) => phoneLinks({ open: panes[0], panes, rooms, started }).threadRows("mac") };
  for (const [name, rows] of Object.entries(screens)) {
    const waiting = subThreadTargets(rows(undefined), "mac", "p");
    assert.deepEqual(ids(waiting), ["old"], `${name}: still offered when adding a quote`);
    const none = placeSubThreads(messages, waiting);
    assert.deepEqual([none.first, [...none.after]], [[], []], `${name}: no link yet`);
    assert.deepEqual(ids(placeSubThreads(messages, subThreadTargets(rows(listed), "mac", "p")).after.get(1)), ["old"], `${name}: under its reply once listed`);
    const started = new Map();
    noteStartedHere(started, "mac", "old", { fromSeq: 1, fromOriginSeq: 1 });
    assert.deepEqual(ids(placeSubThreads(messages, subThreadTargets(rows(undefined, started), "mac", "p")).after.get(1)), ["old"], `${name}: at once when it was just started here`);
  }
});

test("a new sub-thread is placed by its reply, never by this screen's clock", () => {
  const messages = [human(0, 10, 0), bot(1, 20, 1), human(2, 50, 2), bot(3, 60, 3)];
  const panes = [{ id: "p", title: "Parent" }, { id: "first", title: "First", parentId: "p" }, { id: "new", title: "New", parentId: "p", activeAt: 1 }];
  const rooms = [{ id: "p", hostId: "mac", title: "Parent" }, { id: "first", hostId: "mac", title: "First", parentId: "p", branchOriginSeq: 1, subThreadStartedAt: 55 }];
  const place = (anchor) => {
    const started = new Map();
    noteStartedHere(started, "mac", "new", anchor);
    return [deskRows({ panes, rooms, started }), phoneLinks({ open: panes[0], panes, rooms, started }).threadRows("mac")].map((rows) => {
      const placed = placeSubThreads(messages, subThreadTargets(rows, "mac", "p"));
      return [ids(placed.first), [...placed.after].map(([seq, targets]) => [seq, ids(targets)])];
    });
  };
  const under = [[], [[1, ["first", "new"]]]], waits = [[], [[1, ["first"]]]];
  assert.deepEqual(place({ fromSeq: 1, fromOriginSeq: 1 }), [under, under], "last on its reply, as the newest");
  assert.deepEqual(place(undefined), [waits, waits], "from the menu: waits the moment until its machine says when");
  assert.deepEqual(place({ fromSeq: 9, fromOriginSeq: 9 }), [waits, waits], "its reply isn't here");
});

test("the phone places no ↳ link until the thread is there, also when its machine is off and no copy was kept", () => {
  const js = transform(between(phone, "  const linksReady = ", "  const subThreadLinks = (key"), { transforms: ["typescript"] }).code;
  const run = (props) => new Function("props", "useMemo", "placeSubThreads", `${js}\nreturn placedSubThreads;`)({ load: null, messages: [], subThreads: [child("a", { branchOriginSeq: 1, startedAt: 30 })], ...props }, (make) => make(), placeSubThreads);
  assert.equal(run({ loaded: false }), null);
  assert.deepEqual(ids(run({ loaded: true, messages: [human(0, 10, 0), bot(1, 20, 1)] }).after.get(1)), ["a"]);
  assert.deepEqual(ids(run({ loaded: true }).first), ["a"], "an empty thread that did load");
  assert.match(phone, /loaded=\{openRoom !== null\}/);
});

test("a tap on the phone opens the other thread on its own machine, and ↰ asks for the reply", () => {
  // Another machine has a thread with the parent's id, first in the saved list.
  const family = { panes: [{ id: "p", hostId: "vps", title: "Other" }, { id: "p", title: "Parent" }, { id: "c", title: "Child", parentId: "p" }], rooms: [{ id: "talk", kind: "chat", title: "Chat", parentId: "p" }] };
  const up = phoneLinks({ ...family, open: { id: "c" } });
  up.openLinkedThread({ roomId: "p", messageRef: originRef(4) });
  assert.deepEqual(up.log, { at: { openHost: "mac", openId: "p" }, notices: [] });
  assert.deepEqual(up.replyJump.current, { hostId: "mac", room: "p", messageRef: "origin:4" });
  const down = phoneLinks({ ...family, open: { id: "p" } });
  down.openLinkedThread({ roomId: "talk", messageRef: "m1" });
  assert.deepEqual(down.log, { at: { openHost: "mac", openId: "talk" }, notices: [] });
  assert.deepEqual(down.replyJump.current, { hostId: "mac", room: "talk", messageRef: "m1" });
  const plain = phoneLinks({ ...family, open: { id: "p" } });
  plain.openLinkedThread({ roomId: "talk", messageRef: null });
  assert.deepEqual(plain.log, { at: { openHost: "mac", openId: "talk" }, notices: [] });
  assert.equal(plain.replyJump.current, null);
});

test("a tap that can't open leaves you where you are and says why", () => {
  const from = (rooms, roomId, panes = []) => {
    const it = phoneLinks({ open: { id: "c" }, panes, rooms: [{ id: "c", title: "Child", parentId: "p" }, ...rooms] });
    it.openLinkedThread({ roomId, messageRef: originRef(4) });
    assert.deepEqual(it.log.at, { openHost: "before", openId: "before" });
    assert.equal(it.replyJump.current, null);
    return it.log.notices;
  };
  assert.deepEqual(from([{ id: "p", title: "Put away", archived: true }], "p"), ["That thread is archived. Unarchive it to open it."]);
  assert.deepEqual(from([{ id: "p", title: "Bin", trashedAt: 1 }], "p"), ["Source unavailable."]);
  assert.deepEqual(from([{ id: "p", title: "Parent" }, { id: "s", title: "Sibling", parentId: "p" }], "s"), ["Source unavailable."], "only a direct parent or sub-thread");
  assert.deepEqual(from([], "p"), ["Source unavailable."]);
});

/** Run the phone's landing: its own effects and landOn over a small stand-in page. */
function landing({ jump, openHostId = "mac", openId = "p", room, status = "online" }) {
  const land = between(phone, "  const landOn = (", "  useEffect(() => {\n    const jump = searchJump.current;");
  const effects = between(phone, "  // A sub-thread's ↰ or a linked-thread citation lands on the cited reply", "  const openParentId = openPane &&");
  const log = { asked: [], landed: [], notices: [] }, replyJump = { current: jump };
  const page = (seq) => ({
    classList: { add() {}, remove() {} }, querySelector: () => null,
    scrollIntoView: () => log.landed.push(seq),
  });
  const scope = {
    useEffect: (run) => { run(); }, stick() {}, tab: "threads", openId, openHostId, openLink: { status }, replyJump, resolveThreadCitationSeq,
    setNotice: (words) => log.notices.push(words),
    openRoom: room, searchHighlightTimer: { current: null }, searchHighlightNode: { current: null }, window: { setTimeout: () => 1, clearTimeout() {} },
    document: { querySelector: (selector) => { const seq = Number(/data-seq="(\d+)"/.exec(selector)[1]); log.asked.push(seq); return page(seq); } },
  };
  new Function(...Object.keys(scope), transform(`${land}\n${effects}`, { transforms: ["typescript"] }).code)(...Object.values(scope));
  return { ...log, jump: replyJump.current };
}
const jump = { hostId: "mac", room: "p", messageRef: "origin:7" };
const loaded = { messages: [human(0, 10, 0), { ...bot(3, 60, 7), clientMessageId: "m1" }] };

test("↰ lands on the reply once the parent has loaded, by its stable place", () => {
  assert.deepEqual(landing({ jump, room: null }), { asked: [], landed: [], notices: [], jump }, "waits for the thread");
  assert.deepEqual(landing({ jump, room: { ...loaded, stale: true } }).jump, jump, "and for the fresh copy");
  const there = landing({ jump, room: loaded });
  assert.deepEqual([there.landed, there.notices, there.jump], [[3], [], null]);
  assert.deepEqual(landing({ jump: { ...jump, messageRef: "origin:5" }, room: loaded }).landed, [], "a reverted reply just opens the parent");
  assert.deepEqual(landing({ jump: { ...jump, messageRef: "origin:5" }, room: loaded }).notices, [], "without a source error");
});

test("citation links (#m1 and #seq:<n>) land on the cited message on the phone, or report missing", () => {
  assert.deepEqual(resolveThreadCitationSeq(loaded.messages, "origin:7"), { seq: 3, isOrigin: true });
  assert.deepEqual(resolveThreadCitationSeq(loaded.messages, "seq:3"), { seq: 3, isOrigin: false });
  assert.deepEqual(resolveThreadCitationSeq(loaded.messages, "m1"), { seq: 3, isOrigin: false });
  assert.deepEqual(resolveThreadCitationSeq(loaded.messages, "seq:9"), { seq: null, isOrigin: false });
  assert.deepEqual(resolveThreadCitationSeq(loaded.messages, "missing"), { seq: null, isOrigin: false });
  assert.deepEqual(resolveThreadCitationSeq(loaded.messages, null), { seq: null, isOrigin: false });

  const byId = landing({ jump: { ...jump, messageRef: "m1" }, room: loaded });
  assert.deepEqual([byId.landed, byId.notices, byId.jump], [[3], [], null]);
  const bySeq = landing({ jump: { ...jump, messageRef: "seq:0" }, room: loaded });
  assert.deepEqual([bySeq.landed, bySeq.notices, bySeq.jump], [[0], [], null]);
  const missing = landing({ jump: { ...jump, messageRef: "m9" }, room: loaded });
  assert.deepEqual([missing.landed, missing.notices, missing.jump], [[], ["Source unavailable."], null]);
  const offlineMissing = landing({ jump: { ...jump, messageRef: "m9" }, status: "offline", room: { ...loaded, stale: true } });
  assert.deepEqual([offlineMissing.landed, offlineMissing.notices, offlineMissing.jump], [[], [], { ...jump, messageRef: "m9" }]);
});

test("with the machine offline, ↰ lands in the copy the phone kept", () => {
  assert.deepEqual(landing({ jump, status: "offline", room: { ...loaded, stale: true } }).landed, [3]);
  assert.deepEqual(landing({ jump, status: "connecting", room: { ...loaded, stale: true } }).landed, [], "one still connecting may bring a newer copy");
  assert.deepEqual(landing({ jump: { ...jump, messageRef: "origin:5" }, status: "offline", room: { ...loaded, stale: true } }).jump, { ...jump, messageRef: "origin:5" }, "a reply the copy lacks waits for the machine");
  assert.match(phone, /startedFrom: snap\.subThreadSeed \?\? null, stale: true \}\);/, "an offline cached chat copy stays marked stale until reconnect");
});

test("in a chat that took in another computer's history, a link means the reply said here", () => {
  const moved = { ...bot(1, 20, 7), origin: { machine: "old", room: "chat", seq: 7 } };
  assert.equal(messageAtOrigin([moved, bot(3, 60, 7)], 7).seq, 3);
  assert.equal(messageAtOrigin([moved], 7).seq, 1);
  assert.equal(messageAtOrigin([human(0, 10, 7), moved], 7).seq, 1, "a sub-thread starts from a reply, never from your message");
  assert.equal(messageAtOrigin([human(0, 10, 7)], 7).seq, 0);
  assert.equal(messageAtOrigin([moved], 8), undefined);
});

test("swiping to a same-id thread on another machine before the parent loads drops the jump", () => {
  assert.deepEqual(landing({ jump, openHostId: "vps", room: loaded }), { asked: [], landed: [], notices: [], jump: null });
  assert.deepEqual(landing({ jump, openId: "other", room: loaded }), { asked: [], landed: [], notices: [], jump: null });
});

/** The desktop's jump, from App's own code, with the real check of who may link to whom. */
function deskJump({ panes = [], rooms = [], popped = [] }) {
  const js = transform(between(app, "  const openThreadCitation = (", "  const createTaskWorkerThread"), { transforms: ["typescript"] }).code;
  const log = { opened: [], told: [], reveal: null };
  const scope = {
    workspaces: [{ id: "mac" }, { id: "vps" }], workspaceHost: (workspace) => workspace.id, viewPanes: panes.map((pane) => ({ kind: "chat", workspaceId: "mac", ...pane })),
    chats: { catalog: { hosts: { mac: { rooms: rooms.map((row) => ({ hostId: "mac", kind: "work", ...row })) } } } }, findRoom: (catalog, host, id) => catalog.hosts[host]?.rooms.find((row) => row.id === id) ?? null,
    deleting: new Set(), poppedIds: new Set(popped), canNavigateThreadCitation, cleanParentId, subThreadKey, readSubThreadFolds: () => new Set(), writeSubThreadFolds() {},
    toast: (words) => log.told.push(words), setCitationReveal: (value) => { log.reveal = value; }, focusPane: (pane) => log.opened.push(["pane", pane.workspaceId, pane.id]),
    openWorkThread: (row) => log.opened.push(["work", row.hostId, row.id]), setOpenChat: (chat) => { if (chat) log.opened.push(["chat", chat.hostId, chat.room]); }, setMainView() {}, setCreatingAssistant() {},
  };
  new Function(...Object.keys(scope), `${js}\nopenThreadCitation("mac", "c", { roomId: "p", messageRef: "origin:4" });`)(...Object.values(scope));
  return log;
}

test("a press on the desktop opens the parent on its own machine and asks for the reply", () => {
  const child = { id: "c", title: "Child", parentId: "p" };
  const pane = deskJump({ panes: [{ id: "p", workspaceId: "vps" }, { id: "p" }, child] });
  assert.deepEqual(pane.opened, [["pane", "mac", "p"]]);
  assert.deepEqual([pane.reveal.hostId, pane.reveal.room, pane.reveal.messageRef], ["mac", "p", "origin:4"]);
  assert.deepEqual(deskJump({ rooms: [{ id: "p" }, child] }).opened, [["work", "mac", "p"]]);
  assert.deepEqual(deskJump({ rooms: [{ id: "p", kind: "chat" }, child] }).opened, [["chat", "mac", "p"]]);
  // Following a link must not take a Work thread out of the archive.
  const archived = "That thread is archived. Unarchive it to open it.";
  for (const [case_, words] of [[{ panes: [{ id: "p", archived: true }, child] }, archived], [{ rooms: [{ id: "p", archived: true }, child] }, archived], [{ rooms: [{ id: "p", trashedAt: 1 }, child] }, "Source unavailable."], [{ rooms: [{ id: "p" }, { id: "c" }] }, "Source unavailable."], [{ panes: [{ id: "p" }, child], popped: ["p"] }, "Close that thread's external window first."]]) {
    const log = deskJump(case_);
    assert.deepEqual([log.opened, log.told, log.reveal], [[], [words], null]);
  }
});

test("phone goal and loop replies each keep their sub-thread links after the message", () => {
  assert.match(phone, /className="ph-chat-content">\n\s*\{props\.parentThread && linksReady && <ParentThreadLink/);
  const links = between(phone, "  const linksReady = ", "  const paused = props.link.status");
  const row = between(phone, "          const cutIn=props.compaction", "        })}");
  const js = transform(`${links}\nreturn props.messages.flatMap((message, index) => {\n${row}\n});`, { transforms: ["typescript", "jsx"], jsxRuntime: "classic" }).code;
  const draw = new Function("props", "useMemo", "placeSubThreads", "React", "SubThreadLinks", "renderMessage", "compactedLine", js);
  const React = { createElement: (_, props) => ids(props.targets).join(",") };
  for (const kind of ["goal", "loop"]) {
    const props = {
      loaded: true, runner: { kind, replySeqs: [1, 2] }, compaction: { upto: 1 },
      messages: [bot(1, 10, 7), bot(2, 20, 8), human(3, 30, 9)],
      subThreads: [child("first", { branchOriginSeq: 7 }), child("second", { branchOriginSeq: 8 })],
    };
    const rows = draw(props, make => make(), placeSubThreads, React, "links", m => `said ${m.seq}`, () => "cut");
    assert.deepEqual(rows, ["said 1", "first", "cut", "said 2", "second", "said 3"], kind);
  }
  assert.match(phone, /if \(!openPane \|\| openPane\.assistantTaskId \|\| viewingPending\) return null;/);
});
