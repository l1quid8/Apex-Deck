import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { subThreadAnchor } from "../src/subThreads.ts";

// Desktop: an action under an agent's reply starts a sub-thread from it, highlighted text goes to a
// sub-thread as a quote, and quotes sent from the parent land in the message box once. Nothing is sent.

const { transform } = createRequire(import.meta.url)("sucrase");
const source = readFileSync(new URL("../src/ChatPane.tsx", import.meta.url), "utf8").replace(/\r\n/g, "\n");
const compile = (code) => transform(code, { transforms: ["typescript", "jsx"], jsxRuntime: "classic" }).code;
const between = (start, end) => {
  const from = source.indexOf(start);
  const to = source.indexOf(end, from);
  assert.ok(from >= 0 && to > from, `found ${start}`);
  return source.slice(from, to);
};
const bot = { seq: 7, originSeq: 3, speaker: { kind: "bot", id: "a" }, text: "Reply" };
const mine = { seq: 8, speaker: { kind: "human" }, text: "Mine" };
const quote = { id: "a", name: "A", text: "part", full: false };

/** The reply's button, drawn from the source for one message and set of props. */
function action(message, props = {}) {
  const jsx = between('onSubThread && subThreadAnchors && message.speaker.kind === "bot"', "\n    ];");
  const scope = {
    React: { createElement: (type, attrs, ...children) => ({ type, props: attrs ?? {}, children }) },
    DeckIcon: "DeckIcon", SUB_THREAD_FROM_REPLY: "Start sub-thread from this reply", subThreadAnchor,
    onSubThread: () => {}, subThreadAnchors: true, subThreadBlocked: undefined, chatReadOnly: false,
    asked: [], message, ...props,
  };
  scope.askSubThread = async (request) => { scope.asked.push(request); };
  const names = Object.keys(scope);
  const element = new Function(...names, compile(`return [${jsx}][0];`))(...names.map((n) => scope[n]));
  return { element, asked: scope.asked };
}

test("the action sits right after fork, on agent replies only", () => {
  const extra = between("    const extra = [", "\n    ];");
  assert.ok(extra.indexOf('key="goback"') < extra.indexOf('key="fork"'));
  assert.match(extra, /onClick=\{fork\}>\{forkIcon\}<\/button>,\n      onSubThread && subThreadAnchors && message\.speaker\.kind === "bot" && <button key="sub-thread"/);
  const { element, asked } = action(bot);
  assert.equal(element.props.className, "msg-action sub-thread");
  assert.equal(element.props["aria-label"], "Start sub-thread from this reply");
  assert.equal(element.props.title, "Start sub-thread from this reply");
  assert.equal(element.props.disabled, false);
  assert.equal(element.children[0].props.name, "sub-thread");
  element.props.onClick();
  assert.deepEqual(asked, [{ anchor: { fromSeq: 7, fromOriginSeq: 3 } }]);
  assert.equal(action(mine).element, false);
});

test("hidden without sub-threads or anchor support; off, with the reason, when blocked or read-only", () => {
  assert.ok(!action(bot, { onSubThread: undefined }).element);
  assert.ok(!action(bot, { subThreadAnchors: false }).element);
  const blocked = action(bot, { subThreadBlocked: "1-level max" }).element;
  assert.equal(blocked.props.disabled, true);
  assert.equal(blocked.props.title, "1-level max");
  assert.equal(blocked.props["aria-label"], "Start sub-thread from this reply (1-level max)");
  assert.equal(action(bot, { chatReadOnly: true }).element.props.disabled, true);
});

test("one request at a time, and a failure is told", async () => {
  const code = compile(between("const subThreadInFlight", "  /** Highlighted text waiting"));
  const calls = [], notices = [];
  let fail;
  const onSubThread = (request) => { calls.push(request); return new Promise((_, reject) => { fail = reject; }); };
  const ask = new Function("useRef", "onSubThread", "notify", `${code}; return askSubThread;`)((current) => ({ current }), onSubThread, (...args) => notices.push(args));
  const first = ask({ into: "one" });
  await ask({ into: "two" });
  assert.equal(calls.length, 1);
  fail(new Error("No room"));
  await first;
  assert.deepEqual(notices, [["No room", "error"]]);
  void ask({ into: "three" });
  assert.equal(calls.length, 2);
});

/** Press Add to sub-thread over text highlighted in one message. */
function highlight(message, { subThreads, subThreadAnchors = true } = {}) {
  const code = compile(between("const subThreadPicked = () => {", "  const retryIcon"));
  const asked = [], menus = [], picked = [];
  const scope = {
    picked: { message, text: "part", x: 4, y: 9 }, pickedQuote: () => quote, subThreadAnchors, subThreadAnchor, subThreads,
    setPicked: (value) => picked.push(value), window: { getSelection: () => ({ removeAllRanges: () => picked.push("cleared") }) },
    askSubThread: async (request) => { asked.push(request); }, setSubThreadPick: (value) => menus.push(value),
  };
  new Function(...Object.keys(scope), `${code}; subThreadPicked();`)(...Object.values(scope));
  assert.deepEqual(picked, [null, "cleared"], "the selection is cleared, as Add to chat does");
  return { asked, menus };
}

test("highlighted text starts a sub-thread straight away when there is none", () => {
  for (const subThreads of [undefined, []]) {
    const { asked, menus } = highlight(bot, { subThreads });
    assert.deepEqual(asked, [{ anchor: { fromSeq: 7, fromOriginSeq: 3 }, quote }]);
    assert.deepEqual(menus, []);
  }
});

test("the anchor is whole or absent: not for your own message or an older host", () => {
  assert.equal(highlight(mine).asked[0].anchor, undefined);
  assert.equal(highlight(bot, { subThreadAnchors: false }).asked[0].anchor, undefined);
  assert.deepEqual(subThreadAnchor({ seq: 5, speaker: bot.speaker }), { fromSeq: 5, fromOriginSeq: 5 });
});

test("with sub-threads already there, a menu offers a new one first and then each by title", () => {
  const { asked, menus } = highlight(bot, { subThreads: [{ id: "s1", title: "First" }] });
  assert.deepEqual(asked, []);
  assert.deepEqual(menus, [{ x: 4, y: 9, quote, anchor: { fromSeq: 7, fromOriginSeq: 3 } }]);
  const menu = between("{subThreadPick && onSubThread", "{landing && (");
  assert.ok(menu.indexOf('label: START_NEW_SUB_THREAD') >= 0 && menu.indexOf('label: START_NEW_SUB_THREAD') < menu.indexOf('target.title'));
  assert.match(menu, /askSubThread\(\{ quote: subThreadPick\.quote, into: target\.id \}\)/, "adding to one sends no anchor");
  assert.match(source, /useEffect\(\(\) => \{ setSubThreadPick\(null\); \}, \[pane\.id, backend, visible\]\);/);
  assert.match(source, /onSubThread=\{onSubThread && !chatReadOnly \? subThreadPicked : undefined\} subThreadBlocked=\{subThreadBlocked\}/);
});

/** The incoming-quotes effect, run as React would with the same refs across runs. */
function incoming() {
  const code = compile(between("const takenQuotes", "  const composer = useRef<HTMLDivElement>(null);"));
  const ref = { current: null };
  const state = { replies: [], taken: [], focused: 0 };
  const run = (props) => {
    const scope = {
      useRef: (initial) => { ref.current ??= initial; return ref; }, useEffect: (effect) => { effect(); effect(); },
      profileMode: false, visible: true, roomReady: true, onWantComposer: undefined,
      showComposer: () => { state.focused += 1; return true; },
      setReplies: (update) => { state.replies = update(state.replies); },
      onIncomingQuotesTaken: (id) => state.taken.push(id), ...props,
    };
    new Function(...Object.keys(scope), code)(...Object.values(scope));
  };
  return { run, state };
}

test("quotes from the parent are added once per id, without repeating one already there", () => {
  const { run, state } = incoming();
  const incomingQuotes = { id: "1", quotes: [quote, quote] };
  run({ incomingQuotes });
  run({ incomingQuotes });
  assert.deepEqual(state.replies, [quote]);
  assert.deepEqual(state.taken, ["1"]);
  assert.equal(state.focused, 1);
  run({ incomingQuotes: { id: "2", quotes: [quote, { ...quote, text: "more" }] } });
  assert.deepEqual(state.replies.map((q) => q.text), ["part", "more"]);
  assert.deepEqual(state.taken, ["1", "2"]);
});

test("quotes wait until the pane can show its message box", () => {
  const { run, state } = incoming();
  const incomingQuotes = { id: "1", quotes: [quote] };
  run({ incomingQuotes, roomReady: false });
  run({ incomingQuotes, visible: false });
  run({ incomingQuotes, showComposer: () => false });
  assert.deepEqual(state, { replies: [], taken: [], focused: 0 });
  run({ incomingQuotes });
  assert.deepEqual(state.taken, ["1"]);
  assert.doesNotMatch(between("const takenQuotes", "  const composer = useRef<HTMLDivElement>(null);"), /setText|writeText/, "the typed draft is left alone");
});
