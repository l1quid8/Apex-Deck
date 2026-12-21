import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { transform } from "sucrase";
import * as deckSkills from "../src/deckSkills.ts";
import { postFromPhone } from "../src/phone/phonePost.ts";
import { giveBack } from "../src/phoneQueue.ts";
import { ChatDeliveryController } from "../src/chatDelivery.ts";
import { ParticipantQueues } from "../src/turnQueue.ts";

const source = fs.readFileSync(new URL("../src/DeckSkillsSettings.tsx", import.meta.url), "utf8");
const compiled = transform(
  source.replace(/^import .*;\n/gm, "").replace("export function DeckSkillsSettings", "function DeckSkillsSettings"),
  { transforms: ["typescript", "jsx"], jsxRuntime: "classic" },
).code;

function harness(loadSkillImpl) {
  const states = [];
  let cursor = 0;
  const React = { createElement: (type, props, ...children) => ({ type, props: props ?? {}, children }) };
  const useState = (initial) => {
    const i = cursor++;
    if (!(i in states)) states[i] = typeof initial === "function" ? initial() : initial;
    return [states[i], (value) => { states[i] = typeof value === "function" ? value(states[i]) : value; }];
  };
  const fn = new Function(
    "React",
    "useState",
    "deckSkillCategory",
    "loadDeckSkill",
    "searchDeckSkills",
    `${compiled};return DeckSkillsSettings;`,
  )(React, useState, deckSkills.deckSkillCategory, loadSkillImpl, deckSkills.searchDeckSkills);
  return { render: () => { cursor = 0; return fn(); } };
}

const text = (node) => node == null ? "" : typeof node !== "object" ? String(node) : Array.isArray(node) ? node.map(text).join("") : (node.children ?? []).map(text).join("");
function find(node, pred) {
  if (!node || typeof node !== "object") return null;
  if (Array.isArray(node)) { for (const c of node) { const hit = find(c, pred); if (hit) return hit; } return null; }
  if (pred(node)) return node;
  return find(node.children, pred);
}
function findAll(node, pred, out = []) {
  if (!node || typeof node !== "object") return out;
  if (Array.isArray(node)) { for (const c of node) findAll(c, pred, out); return out; }
  if (pred(node)) out.push(node);
  return findAll(node.children, pred, out);
}

test("DeckSkillsSettings lists all 15 bundled skills, filters, reassures about CLI folders, and loads instructions", async () => {
  const loaded = [];
  const h = harness(async (id) => { loaded.push(id); return `# ${id}\nDetailed skill instructions.`; });
  let tree = h.render();

  assert.match(text(tree), /~\/\.claude\/skills.*~\/\.codex\/skills.*untouched/);
  assert.equal(findAll(tree, (n) => n.type === "li").length, 15);

  // Filter by category
  const qualityBtn = find(tree, (n) => n.type === "button" && text(n) === "Quality");
  qualityBtn.props.onClick();
  tree = h.render();
  assert.equal(findAll(tree, (n) => n.type === "li").length, 5);

  // Filter by search query
  const search = find(tree, (n) => n.type === "input" && n.props?.type === "search");
  search.props.onChange({ target: { value: "security" } });
  tree = h.render();
  assert.equal(findAll(tree, (n) => n.type === "li").length, 1);
  assert.match(text(tree), /Security Review/);

  // Expand instructions
  const viewBtn = find(tree, (n) => n.type === "button" && text(n) === "View instructions");
  viewBtn.props.onClick();
  await new Promise((r) => setTimeout(r, 0));
  tree = h.render();
  assert.deepEqual(loaded, ["security-review"]);
  assert.match(text(tree), /Detailed skill instructions\./);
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
