import test from "node:test";
import assert from "node:assert/strict";
import { ShareDrafts } from "../src/phone/shareDrafts.ts";
import { joinNote, loadSharedBatch } from "../src/phone/shareInbox.ts";
import { parseComposer, postable } from "../src/commands.ts";

/** One phone: what is kept on it outlives any number of ShareDrafts, as it outlives the app. */
function phone() {
  const kept = new Map();
  const calls = [];
  const answers = { assign: true, unassign: true, consume: true };
  const bridge = Object.fromEntries(Object.keys(answers).map((name) => [name, async (id) => { calls.push([name, id]); return answers[name]; }]));
  const storage = { getItem: (key) => kept.get(key) ?? null, setItem: (key, value) => { kept.set(key, value); } };
  return { calls, answers, open: () => new ShareDrafts(bridge, storage), consumed: () => calls.filter(([name]) => name === "consume").map(([, id]) => id) };
}
const share = (batchId, text, files = []) => ({ batchId, text, files: files.map((id) => ({ id: `${batchId}:${id}`, name: id, bytes: new Uint8Array(1), shareBatchId: batchId })) });
const thread = (key) => ({ kind: "thread", key, hostId: "local", paneId: key });
const tick = () => new Promise((resolve) => setImmediate(resolve));

test("a shared item blocks text-only offline sends for its Alfred until resolved across launches", async () => {
  const it = phone();
  it.open().place(share("a", "paperwork", ["photo"]), { kind: "alfred", key: "studio", hostId: "mac" });
  const drafts = it.open();
  assert.equal(drafts.hasDraftFor("studio"), true);
  assert.equal(drafts.hasDraftFor("office"), false);
  await drafts.finish(["a"]);
  assert.equal(it.open().hasDraftFor("studio"), false);
});

test("a box that isn't drawn yet is not an emptied box", async () => {
  const it = phone();
  const drafts = it.open();
  drafts.place(share("a", "", ["photo"]), thread("t"));
  drafts.boxChanged("t", "", []);
  await tick();
  assert.deepEqual(it.consumed(), []);
  drafts.boxChanged("t", "", ["a:photo"]);
  drafts.boxChanged("t", "", []);
  await tick();
  assert.deepEqual(it.consumed(), ["a"]);
});

test("only the shares that were in the box when Send was pressed go with the message", async () => {
  const it = phone();
  const drafts = it.open();
  drafts.place(share("first", "one"), thread("t"));
  drafts.boxChanged("t", "one", []);
  const sent = drafts.hold("t");
  drafts.place(share("late", "two"), thread("t"));
  drafts.place(share("elsewhere", "three"), thread("u"));
  drafts.queue("message", sent);
  drafts.delivered("message");
  await tick();
  assert.deepEqual(it.consumed(), ["first"]);
  assert.equal(drafts.destination("late").key, "t");
});

test("two queued messages that read the same each let go of their own share", async () => {
  const it = phone();
  const drafts = it.open();
  for (const id of ["a", "b"]) {
    drafts.place(share(id, "same"), thread("t"));
    drafts.queue("same", drafts.hold("t"));
  }
  drafts.delivered("same");
  await tick();
  assert.deepEqual(it.consumed(), ["a"]);
  drafts.returned("same", true);
  drafts.boxChanged("t", "", []);
  await tick();
  assert.deepEqual(it.consumed(), ["a"], "an emptied box from before the message came back says nothing");
  drafts.boxChanged("t", "same", []);
  drafts.boxChanged("t", "", []);
  await tick();
  assert.deepEqual(it.consumed(), ["a", "b"]);
});

test("a restart brings back what was left of a share, not the share as it arrived", () => {
  const it = phone();
  const note = share("a", "Hello", ["keep", "drop"]);
  const before = it.open();
  before.place(note, thread("t"));
  before.boxChanged("t", "Hello", ["a:keep", "a:drop"]);
  before.boxChanged("t", "Hello there", ["a:keep"]);

  const back = it.open().restore(note, thread("t"), "");
  assert.equal(back.saved, "Hello there");
  assert.equal(back.note.text, "", "its words are already in the saved ones");
  assert.deepEqual(back.note.files.map((file) => file.id), ["a:keep"]);

  // Closed before the box was ever drawn: everything is still to be put in.
  const early = phone();
  early.open().place(note, thread("t"));
  assert.equal(early.open().restore(note, thread("t"), "").note.text, "Hello");
});

test("a sent share stays sent until its copy is really deleted", async () => {
  const it = phone();
  it.answers.consume = false;
  const drafts = it.open();
  drafts.place(share("a", "one"), thread("t"));
  await drafts.finish(["a"]);
  const later = it.open();
  assert.equal(later.isDone("a"), true);
  await later.clearDone();
  assert.equal(later.isDone("a"), true);
  it.answers.consume = true;
  await later.clearDone();
  assert.equal(it.open().isDone("a"), false);
});

test("where a share went holds even when the inbox refused to record it", () => {
  const it = phone();
  it.answers.assign = it.answers.unassign = false;
  it.open().place(share("a", "one"), thread("t"));
  assert.equal(it.open().destination("a").key, "t");
  void it.open().takeOut((to) => to.key === "t");
  assert.equal(it.open().destination("a", thread("t")), undefined, "taken out here, whatever the inbox still says");
});

test("a new thread's project, worktree and agents are remembered and follow it when it is sent", () => {
  const it = phone();
  const drafts = it.open();
  drafts.place(share("a", "one"), { kind: "new", key: "draft-1", workspaceId: "w" }, { workspaceId: "w" });
  drafts.setStart("draft-1", { workspaceId: "x", agents: ["bot"], tree: "/tmp/tree" });
  drafts.setStart("unrelated", { workspaceId: "x" });
  assert.deepEqual(it.open().startOf("draft-1"), { workspaceId: "x", agents: ["bot"], tree: "/tmp/tree" });
  assert.equal(it.open().startOf("unrelated"), undefined);
  drafts.move("draft-1", thread("t"));
  assert.equal(it.open().destination("a").key, "t");
  assert.equal(it.open().startOf("draft-1"), undefined);
});

test("shared words are never a command, and arrive exactly as they were shared", () => {
  for (const words of ["/clear", "/goal rewrite it", "/usr/bin/env node", "// a comment"]) {
    const box = joinNote("", words);
    assert.ok(!("command" in parseComposer(box)), words);
    assert.equal(postable(box), words);
  }
  assert.equal(joinNote("See", "/clear"), "See\n\n/clear");
});

test("only a file that is gone for good is dropped from a share", async () => {
  const batch = { id: "b", createdAt: 1, text: "", warnings: [], files: [{ id: "f0", storedName: "00-a.png", name: "a.png", type: "image/png", size: 1 }] };
  const refuse = (code) => ({ readFile: async () => { throw Object.assign(new Error("no"), code ? { code } : {}); } });
  assert.equal(await loadSharedBatch(batch, refuse("LOCKED")), "later");
  assert.equal(await loadSharedBatch(batch, refuse()), "later");
  assert.equal(await loadSharedBatch({ ...batch, text: "words" }, refuse()), "later", "not even part of it is used");
  assert.equal(await loadSharedBatch(batch, refuse("FILE_MISSING")), "empty");
  const partly = await loadSharedBatch({ ...batch, text: "words" }, refuse("FILE_REFUSED"));
  assert.deepEqual([partly.text, partly.files.length, partly.warnings], ["words", 0, ["Couldn’t load a.png."]]);
});
