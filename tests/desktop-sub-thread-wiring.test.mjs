import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { cleanParentId, noteStartedHere, SUB_THREADS_ANCHOR_CAPABILITY, SUB_THREADS_CAPABILITY, subThreadKey } from "../src/subThreads.ts";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8").replace(/\r\n/g, "\n");
const app = read("../src/App.tsx");
const chat = read("../src/TalkOnlyChat.tsx");

/** Run a slice of a component's source with its surroundings stubbed. */
function load(source, from, to, scope, name) {
  const start = source.indexOf(from), end = source.indexOf(to, start);
  assert.ok(start >= 0 && end > start, `found ${name}`);
  const js = stripTypeScriptTypes(source.slice(start, end));
  return new Function(...Object.keys(scope), `${js}\nreturn ${name};`)(...Object.values(scope));
}

const quotes = (name) => load(app, "type WaitingQuotes =", "// End of waiting quotes.", { subThreadKey }, name);
const quote = (text) => ({ id: text, name: "Bot", text });

/** The deck's createSubThread against a host with these capabilities. */
function deck({ capabilities = [SUB_THREADS_CAPABILITY, SUB_THREADS_ANCHOR_CAPABILITY], fails } = {}) {
  const seen = { calls: [], toasts: [], queued: [], opened: [] };
  const scope = {
    cleanParentId, noteStartedHere, startedHere: { current: new Map() }, subThreadKey, SUB_THREADS_CAPABILITY, SUB_THREADS_ANCHOR_CAPABILITY,
    hostOfPane: () => ({ hostId: "vps" }), offlineHost: () => false, toast: (text) => seen.toasts.push(text),
    backendFor: () => ({ supports: (name) => capabilities.includes(name), call: async (command, args) => { if (fails) throw new Error(fails); seen.calls.push([command, args]); } }),
    openSubThread: (hostId, id) => seen.opened.push([hostId, id]), queueQuote: (...args) => seen.queued.push(args),
    readSubThreadFolds: () => new Set(), writeSubThreadFolds: () => {}, setPanes: () => {}, focusPane: () => {},
    chats: { refresh: async () => {} },
  };
  return { seen, create: load(app, "const createSubThread = async", "/** The sub-threads of a deck thread", scope, "createSubThread") };
}
const parent = { id: "p", workspaceId: "w" };
const anchor = { fromSeq: 9, fromOriginSeq: 0 };

test("the reply anchor is sent whole, and only to a host that keeps it", async () => {
  const anchored = deck();
  await anchored.create(parent, { anchor });
  assert.deepEqual({ ...anchored.seen.calls[0][1], id: undefined }, { parentId: "p", id: undefined, ...anchor });

  for (const [host, request] of [[deck({ capabilities: [SUB_THREADS_CAPABILITY] }), { anchor }], [deck(), {}], [deck(), undefined]]) {
    await host.create(parent, request);
    assert.deepEqual(Object.keys(host.seen.calls[0][1]).sort(), ["id", "parentId"]);
  }
});

test("a message's action rejects without a toast; the thread menu keeps its toasts", async () => {
  const message = deck({ fails: "nope" });
  await assert.rejects(message.create(parent, {}), /nope/);
  assert.deepEqual(message.seen.toasts, []);
  await assert.rejects(deck({ capabilities: [] }).create(parent, {}), /doesn't support sub-threads/);

  const menu = deck({ fails: "nope" });
  await menu.create(parent);
  assert.deepEqual(menu.seen.toasts, ["Could not create sub-thread: Error: nope"]);
});

test("adding to an existing sub-thread opens it, queues the quote for its machine and creates nothing", async () => {
  const host = deck();
  await host.create(parent, { into: "child", quote: quote("a") });
  assert.deepEqual(host.seen.calls, []);
  assert.deepEqual(host.seen.opened, [["vps", "child"]]);
  assert.deepEqual(host.seen.queued, [["vps", "child", quote("a")]]);
});

test("waiting quotes are keyed by machine, added rather than replaced, and dropped once taken", () => {
  const add = quotes("addWaitingQuote"), drop = quotes("dropWaitingQuotes");
  let all = add({}, "mac", "c", "1", quote("first"));
  all = add(all, "vps", "c", "2", quote("other machine"));
  all = add(all, "mac", "c", "3", quote("second"));
  assert.deepEqual(all["mac:c"].map((batch) => batch.quotes[0].text), ["first", "second"]);
  assert.deepEqual(all["vps:c"].map((batch) => batch.id), ["2"]);

  all = drop(all, "1");
  assert.deepEqual(all["mac:c"].map((batch) => batch.id), ["3"]);
  all = drop(all, "3");
  assert.equal("mac:c" in all, false);
  assert.deepEqual(Object.keys(all), ["vps:c"]);
});

test("both chat screens pass the sub-thread props behind their host capabilities", () => {
  assert.match(app, /const offered = [^\n]*assistantTaskId && !offlineHost\(hostId\) && route\.supports\?\.\(SUB_THREADS_CAPABILITY\) === true;/);
  assert.match(app, /onSubThread: offered \?/);
  assert.match(app, /subThreadAnchors: route\.supports\?\.\(SUB_THREADS_ANCHOR_CAPABILITY\) === true/);
  assert.match(app, /subThreadBlocked: cleanParentId\(pane\.id, pane\.parentId\) \? ONE_LEVEL_MAX : undefined/);
  assert.match(app, /incomingQuotes: waitingQuotes\[subThreadKey\(hostId, pane\.id\)\]\?\.\[0\]/);
  assert.match(app, /<ChatPane \{\.\.\.subThreadPaneProps\(pane, paneBackend\)\}/);
  assert.match(app, /<TalkOnlyChat [^\n]*incomingQuotes=\{waitingQuotes\[subThreadKey\(openChat!\.hostId, openChat!\.room\)\]\?\.\[0\]\}/);
  assert.match(chat, /const offersSubThread = online && !row\.promotedTo && raw\?\.supports\?\.\(SUB_THREADS_CAPABILITY\) === true;/);
  assert.match(chat, /onSubThread=\{offersSubThread \? createSubThread : undefined\}/);
  assert.match(chat, /const anchor = subThreadAnchors \? request\?\.anchor : undefined;/);
  assert.match(chat, /fromSeq: anchor\.fromSeq, fromOriginSeq: anchor\.fromOriginSeq/);
});
