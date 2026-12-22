import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import * as deckSkills from "../src/deckSkills.ts";
import { postFromPhone } from "../src/phone/phonePost.ts";
import { giveBack } from "../src/phoneQueue.ts";
import { ChatDeliveryController } from "../src/chatDelivery.ts";
import { ParticipantQueues } from "../src/turnQueue.ts";

test("the phone's skill rows sit in a named multi-select listbox, with search and buttons outside it", () => {
  const phone = fs.readFileSync(new URL("../src/phone/PhoneApp.tsx", import.meta.url), "utf8");
  const picker = phone.slice(phone.indexOf('aria-label="Search skills"'), phone.indexOf('className="ph-skills-foot"'));
  const [before, list] = picker.split('role="listbox" aria-label="Deck skills" aria-multiselectable="true"');
  assert.ok(list, "the listbox comes after the search field");
  assert.ok(!before.includes('role="option"'));
  assert.ok(list.indexOf('role="option"') < list.indexOf("})}</div>}"));
  assert.ok(list.indexOf("})}</div>}") < list.indexOf("+ Create a skill"));
});

test("the person's own skills are found, titled and kept alongside the bundled ones", () => {
  const mine = [{ id: "my-ios-like-apple", title: "iOS like Apple", description: "Calm", mine: true }];
  assert.equal(deckSkills.searchDeckSkills("", mine)[0].id, "my-ios-like-apple");
  assert.equal(deckSkills.searchDeckSkills("", mine).length, 16);
  assert.equal(deckSkills.searchDeckSkills("mine", mine).length, 1);
  assert.equal(deckSkills.deckSkillTitle("my-ios-like-apple", mine), "iOS like Apple");
  assert.equal(deckSkills.deckSkillTitle("my-gone-skill"), "Gone skill");
  assert.equal(deckSkills.deckSkillTitle("ui-101"), "UI 101");
  assert.deepEqual(deckSkills.normalizeDeckSkills(["my-ios-like-apple", "my-gone", "ui-101"], mine), ["my-ios-like-apple", "ui-101"]);
});

test("postFromPhone forwards skills when selected and preserves existing signature without skills", async () => {
  const calls = [];
  await postFromPhone({ roomPostTo: async (...args) => calls.push(args) }, "room", "audit this", ["bot"], undefined, false, ["security-review", "code-review"]);
  assert.deepEqual(calls, [["room", "audit this", ["bot"], undefined, undefined, false, false, ["security-review", "code-review"]]]);
});

test("ParticipantQueues preserves skills across queued delivery and edits", async () => {
  const posted = [];
  const queue = new ParticipantQueues(
    async () => ["bot"],
    async (msg, to, _kind, _hops, _voice, _oneOff, _parts, skills) => { posted.push({ msg, to, skills }); },
    async () => {},
    () => {},
    () => {},
    () => true,
    false,
    async () => ["bot"],
    null,
  );
  queue.started("bot");
  const { id } = queue.admit({
    kind: "message",
    routing: "first draft",
    servers: [],
    skills: ["ui-101", "mobile-design"],
    to: ["bot"],
    label: "first draft",
    keep: false,
    prepare: async () => ({ text: "first draft", parts: { typed: "first draft", paths: [], tldr: false } }),
  });
  await new Promise((r) => setTimeout(r, 10));
  await queue.edit(id, "edited draft", "message", { routing: "edited draft", parts: { typed: "edited draft", paths: [], tldr: false }, servers: [] }, true);
  queue.idle("bot");
  await new Promise((r) => setTimeout(r, 20));
  assert.deepEqual(posted, [{ msg: "edited draft", to: ["bot"], skills: ["ui-101", "mobile-design"] }]);
});

test("giveBack preserves and deduplicates skills when restoring an unsent phone draft", () => {
  assert.deepEqual(
    giveBack({ text: "later", files: [], skills: ["ui-101", "ux-design"] }, { text: "first", files: [], skills: ["ui-101"] }),
    { text: "first\nlater", files: [], skills: ["ui-101", "ux-design"] },
  );
  // Drafts without skills retain the legacy shape.
  assert.deepEqual(
    giveBack({ text: "later", files: [] }, { text: "first", files: [] }),
    { text: "first\nlater", files: [] },
  );
});

test("ChatDeliveryController preserves skills in outbox and forwards them on send", async () => {
  let saved = { version: 1, chats: {}, moves: {} };
  const sent = [];
  const controller = new ChatDeliveryController({
    storage: { load: () => structuredClone(saved), save: (next) => { saved = structuredClone(next); } },
    rpc: {
      exportRoom: async () => { throw Error("unused"); },
      post: async (machine, room, message) => { sent.push({ machine, room, message }); return { state: "running", replySeqs: [], clientMessageId: message.clientMessageId }; },
      claim: async () => ({ state: "fenced", replySeqs: [] }),
      importRoom: async () => { throw Error("unused"); },
      mergeHistory: async () => ({ added: 0 }),
      archive: async () => {},
      stop: async () => {},
    },
  });
  controller.cacheChat({
    id: "chat-1",
    title: "Design",
    machine: { id: "local", name: "Mac" },
    room: "r1",
    profiles: {},
    snapshot: { kind: "chat", participants: [], transcript: [], options: { policy: "mention", max_bot_hops: null } },
  });
  const id = controller.enqueue("chat-1", "review spacing", [], ["ui-101", "visual-inspection"]);
  await controller.send("chat-1", id);
  assert.equal(sent.length, 1);
  assert.deepEqual(sent[0].message.skills, ["ui-101", "visual-inspection"]);
});
