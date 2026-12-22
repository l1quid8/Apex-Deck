import test from "node:test";
import assert from "node:assert/strict";
import { SkillStudio, skillStudio } from "../src/skillStudio.ts";
import { skillWriters } from "../src/skillWriters.ts";

const writer = { key: "agent:codex", label: "Codex", logo: "codex", config: { id: "w" } };
const answer = { title: "Quiet", description: "Calm", instructions: "## Principles\n\nWhisper.", resources: [], questions: [{ question: "How quiet?", assumed: "Very" }], notes: [] };

function machine(replies = {}) {
  const calls = [];
  let changed;
  const host = {
    supports: (name) => name === "skills_v1",
    onSkillsChanged: async (cb) => { changed = cb; return () => {}; },
    call: async (cmd, args) => {
      calls.push([cmd, args]);
      const reply = replies[cmd];
      if (typeof reply === "function") return reply(args);
      if (cmd === "skills_list") return { skills: [{ id: "ui-101", title: "UI 101", description: "d", mine: false }, { id: "my-a", title: "A", description: "d", mine: true }], skipped: [], agentsLoad: true };
      if (cmd === "skill_save") return { id: args.id ?? "my-quiet", title: args.skill.title, description: args.skill.description, body: `# ${args.skill.title}\n\n${args.skill.instructions}`, resources: args.skill.resources };
      return reply ?? null;
    },
  };
  return { studio: new SkillStudio(host), calls, of: (cmd) => calls.filter(([name]) => name === cmd).map(([, args]) => args), change: () => changed() };
}
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

test("the pickers get only the person's own skills and follow changes from the machine", async () => {
  const m = machine();
  await m.studio.refresh();
  assert.deepEqual(m.studio.mine().map((skill) => skill.id), ["my-a"]);
  const before = m.of("skills_list").length;
  m.change();
  await settle();
  assert.equal(m.of("skills_list").length, before + 1);
});

test("a brief becomes a draft, answers change it, and saving sends exactly what is on screen", async () => {
  const m = machine({ skill_draft: (args) => (args.request.draft ? { ...answer, title: "Quieter" } : answer) });
  m.studio.setBrief({ text: "whisper", urls: ["https://example.com"], images: [{ name: "a.png", data: "AAA" }], references: [{ name: "a.md", text: "x" }] });
  await m.studio.write(writer);
  assert.deepEqual(m.of("skill_draft")[0], { writer: { id: "w" }, request: { brief: "whisper", references: [{ name: "a.md", text: "x" }], urls: ["https://example.com"], images: ["AAA"] } });
  assert.equal(m.studio.get().view, "draft");
  assert.equal(m.of("skill_save").length, 0, "a draft isn't saved");

  m.studio.change({ sections: [{ heading: "Principles", text: "Edited." }] });
  await m.studio.write(writer, "How quiet?\nVery very");
  const { request } = m.of("skill_draft")[1];
  assert.equal(request.draft.instructions, "## Principles\n\nEdited.");
  assert.equal(request.note, "How quiet?\nVery very");
  assert.equal(m.studio.get().draft.title, "Quieter");

  await m.studio.save();
  assert.deepEqual(m.of("skill_save")[0], { skill: { title: "Quieter", description: "Calm", instructions: "## Principles\n\nWhisper.", resources: [] } });
  assert.equal(m.studio.get().draft, null);
  assert.equal(m.studio.get().view, "detail");
  assert.equal(m.studio.get().brief.text, "");
});

test("a cancelled draft's late answer is dropped, and a failure keeps the work", async () => {
  let finish;
  const m = machine({ skill_draft: () => new Promise((resolve) => { finish = resolve; }) });
  m.studio.setBrief({ text: "x" });
  const writing = m.studio.write(writer);
  m.studio.cancel();
  finish(answer);
  await writing;
  assert.equal(m.studio.get().draft, null);

  const broken = machine({ skill_save: () => { throw new Error("disk full"); } });
  broken.studio.blank();
  broken.studio.change({ title: "Mine" });
  await broken.studio.save();
  assert.equal(broken.studio.get().problem, "disk full");
  assert.equal(broken.studio.get().draft.title, "Mine");
  assert.equal(broken.studio.get().busy, "");
});

test("editing keeps the ID, a copy gets a new one, and an unsaved draft is never replaced", async () => {
  const m = machine();
  const skill = { id: "my-a", title: "A", description: "d", body: "# A\n\nText", resources: [] };
  m.studio.edit(skill, false);
  assert.equal(m.studio.get().draft.dirty, false);
  m.studio.change({ description: "e" });
  m.studio.edit({ ...skill, id: "ui-101" }, true);
  assert.match(m.studio.get().problem, /Save or discard your draft “A” first/);
  assert.equal(m.studio.get().draft.description, "e");
  m.studio.show("draft");
  await m.studio.save();
  assert.deepEqual(m.of("skill_save")[0], { id: "my-a", skill: { title: "A", description: "e", instructions: "Text", resources: [] } });

  m.studio.edit({ ...skill, id: "ui-101" }, true);
  await m.studio.save();
  assert.equal(m.of("skill_save")[1].id, undefined);
  assert.equal(m.of("skill_save")[1].skill.title, "A copy");
});

test("deleting a skill that is being changed keeps the changes as a new draft", async () => {
  const m = machine();
  m.studio.edit({ id: "my-a", title: "A", description: "d", body: "# A\n\nText", resources: [] }, false);
  m.studio.change({ description: "e" });
  await m.studio.remove("my-a");
  assert.equal(m.studio.get().draft.id, undefined);
  assert.equal(m.studio.get().draft.description, "e");
});

test("a redraft adds reference files but never drops or rewrites the person's own", async () => {
  const m = machine({ skill_draft: { ...answer, resources: [{ name: "Tokens.md", text: "shortened" }, { name: "new.md", text: "n" }] } });
  m.studio.edit({ id: "my-a", title: "A", description: "d", body: "# A\n\nText", resources: [{ name: "tokens.md", text: "mine" }, { name: "b.md", text: "b" }] }, false);
  m.studio.tell({ ask: "Shorter" });
  assert.equal(m.studio.get().draft.dirty, false);
  await m.studio.write(writer, "Shorter");
  const { draft } = m.studio.get();
  assert.deepEqual(draft.resources, [{ name: "tokens.md", text: "mine" }, { name: "b.md", text: "b" }, { name: "new.md", text: "n" }]);
  assert.match(draft.notes[0], /Kept your version of Tokens\.md/);
  assert.equal(draft.ask, "");
});

test("changes survive the skill being deleted from another window", async () => {
  const m = machine();
  m.studio.edit({ id: "my-gone", title: "G", description: "d", body: "# G\n\nText", resources: [] }, false);
  m.studio.change({ description: "e" });
  await m.studio.refresh();
  assert.equal(m.studio.get().draft.id, undefined);
  await m.studio.save();
  assert.equal(m.of("skill_save")[0].id, undefined);
  assert.equal(m.of("skill_save")[0].skill.description, "e");
});

test("a brief outlives saving some other skill, and an unchanged skill leaves no draft when deleted", async () => {
  const m = machine();
  m.studio.setBrief({ text: "later" });
  m.studio.edit({ id: "my-a", title: "A", description: "d", body: "# A\n\nText", resources: [] }, false);
  m.studio.change({ description: "e" });
  await m.studio.save();
  assert.equal(m.studio.get().brief.text, "later");
  m.studio.edit({ id: "my-a", title: "A", description: "d", body: "# A\n\nText", resources: [] }, false);
  await m.studio.remove("my-a");
  assert.equal(m.studio.get().draft, null);
});

test("panes on one machine share a studio and one read", async () => {
  const connection = {};
  const reads = [];
  const pane = () => ({ host: { connection }, supports: () => true, call: async (cmd) => { reads.push(cmd); return { skills: [], skipped: [], agentsLoad: true }; } });
  const [a, b] = [skillStudio(pane()), skillStudio(pane())];
  assert.equal(a, b);
  await Promise.all([a.refresh(), b.refresh()]);
  assert.equal(reads.length, 1);
});

test("a machine with an older Deck still shows the bundled skills", async () => {
  const studio = new SkillStudio({ call: async () => { throw new Error("unknown command"); } }, async (id) => `# ${id}`);
  await studio.refresh();
  assert.equal(studio.available(), false);
  await studio.open("ui-101");
  assert.equal(studio.get().open.body, "# ui-101");
});

test("writers are the agents signed in on that machine, then saved ones", async () => {
  const profiles = [{ id: "s", display_name: "Scout", backend: { kind: "agent", tool: "codex" }, persona: "", access: "full" }];
  const list = await skillWriters({ call: async () => ({ backends: [{ tool: "claude_code", chatOk: true }, { tool: "codex", chatOk: false }] }) }, profiles, []);
  assert.deepEqual(list.map((item) => item.label), ["Claude Code", "Scout (saved)"]);
  assert.equal(list[1].config.access, "read");
});
