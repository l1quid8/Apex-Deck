import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { ShareDrafts } from "../src/phone/shareDrafts.ts";

// Shared words that steer a goal or loop go straight to the thread, past the queue that reports what was delivered.
// The app's own posting code runs here.
const { transform } = createRequire(import.meta.url)("sucrase");
const phone = readFileSync(new URL("../src/phone/PhoneApp.tsx", import.meta.url), "utf8").replaceAll("\r\n", "\n");
const from = phone.indexOf("  const postTalk = async ("), to = phone.indexOf("  /** Answer a goal's or loop's question with a button");
assert.ok(from > 0 && to > from);
const postTalk = (queue) => new Function("queueFor", `${transform(phone.slice(from, to), { transforms: ["typescript"] }).code}\nreturn postTalk;`)(() => queue);

test("the app counts a message it posted directly as delivered, and only that one", async () => {
  const log = [];
  const queue = { send: async () => { log.push("queued"); }, sendOnce: async () => { log.push("queued once"); } };
  const host = (keep, fail) => ({ machine: { id: "mac" }, backend: { postCapabilities: async () => ({ keep_default_v1: keep }), roomPostTo: async () => { if (fail) throw Error("offline"); log.push("posted"); } } });
  const post = (keep, to, fail) => postTalk(queue)(host(keep, fail), "room", "every 30 minutes", to, () => log.push("delivered"));
  await post(true, []);
  assert.deepEqual(log.splice(0), ["posted", "delivered"]);
  await post(true, ["bot"]);
  await post(false, []);
  assert.deepEqual(log.splice(0), ["queued once", "queued"], "the queue reports these itself");
  await assert.rejects(post(true, [], true), /offline/);
  assert.deepEqual(log, []);
  assert.match(phone, /postTalk\(host, sentPane\.id, body, talk\.to, \(\) => \{ forget\(\); shareDrafts\.delivered\(key, sentShares\); \}\)/);
});

test("a share delivered that way doesn't come back after a restart", async () => {
  const saved = new Map(), storage = { getItem: (key) => saved.get(key) ?? null, setItem: (key, value) => saved.set(key, value) };
  const native = new Set(["170-note"]);
  const bridge = { assign: async () => true, unassign: async () => true, consume: async (id) => native.delete(id) };
  const note = { batchId: "170-note", text: "every 30 minutes", files: [] };
  const drafts = new ShareDrafts(bridge, storage);
  drafts.place(note, { kind: "thread", key: "mac:room", hostId: "mac", paneId: "room" });
  drafts.boxChanged("mac:room", note.text, []);
  drafts.queue("key", drafts.hold("mac:room"));
  drafts.delivered("key");
  await new Promise((resolve) => setTimeout(resolve));
  assert.equal(native.size, 0);
  assert.equal(new ShareDrafts(bridge, storage).destination("170-note"), undefined);
});

test("sending the same words straight away leaves an earlier share that is still waiting alone", async () => {
  const drafts = new ShareDrafts({ assign: async () => true, unassign: async () => true, consume: async () => true }, null);
  const box = { kind: "thread", key: "mac:room", hostId: "mac", paneId: "room" };
  const hold = (batchId) => {
    drafts.place({ batchId, text: "again", files: [] }, box);
    drafts.boxChanged(box.key, "again", []);
    const ids = drafts.hold(box.key);
    drafts.queue("key", ids);
    return ids;
  };
  const first = hold("first"), second = hold("second");
  drafts.delivered("key", second);
  drafts.delivered("key", second);
  assert.deepEqual([drafts.isDone("first"), drafts.isDone("second")], [false, true], "saying it twice ticks off no other");
  const third = hold("third");
  drafts.returned("key", false, third);
  drafts.delivered("key");
  assert.deepEqual([drafts.isDone("first"), drafts.isDone("third")], [true, false]);
  assert.equal(first.length, 1);
});
