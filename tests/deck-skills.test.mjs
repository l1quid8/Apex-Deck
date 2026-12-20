import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { appFile } from "../desktop/files.mjs";
import { indexSkills, skillMetadata } from "../scripts/index-deck-skills.mjs";
import { searchDeckSkills, loadDeckSkill } from "../src/deckSkills.ts";

test("indexing rejects metadata or headings the literal loader cannot match", () => {
  const source = "---\nname: sample\ndescription: Plain text\n---\n\n# Sample\nBody.";
  assert.deepEqual(skillMetadata("sample", source.replaceAll("\n", "\r\n")),
    { id: "sample", title: "Sample", description: "Plain text" });
  for (const invalid of ["Plain text\nversion: 1", "'Plain text'", "Plain text # comment"]) {
    assert.throws(() => skillMetadata("sample", source.replace("Plain text", invalid)), /Invalid skill/);
  }
  assert.throws(() => skillMetadata("sample", source.replace("# Sample", "# Sample ")), /Invalid skill/);
});

test("the picker index matches every portable folder and the desktop route loads its body", async () => {
  const skills = searchDeckSkills();
  assert.deepEqual(skills, indexSkills(), "Run node scripts/index-deck-skills.mjs");
  assert.equal(skills.length, 15);
  const root = fileURLToPath(new URL("../public/", import.meta.url));
  for (const {id, title} of skills) {
    const body = await loadDeckSkill(id, async path => new Response(await readFile(appFile(root, "app://deck" + path))));
    assert.equal(body.split("\n")[0], "# " + title);
    assert.ok(body.slice(title.length + 2).trim());
  }
});

test("search combines words across metadata and returns independent results", () => {
  const results = searchDeckSkills("  Hierarchy  UI ");
  assert.ok(results.some(skill => skill.id === "ui-101"));
  results[0].id = "changed";
  assert.deepEqual(searchDeckSkills("changed"), []);
  assert.equal(searchDeckSkills("deep-debugging")[0].title, "Deep Debugging");
});

test("reject unknown paths before fetching, failed requests, fallback HTML and wrong skills", async () => {
  let called = false;
  await assert.rejects(loadDeckSkill("../ui-101", () => { called = true; }), /Unknown/);
  assert.equal(called, false);
  await assert.rejects(loadDeckSkill("ui-101", async () => new Response("", {status: 404})), /404/);
  for (const text of ["<html>Deck</html>", "---\nname: other\n---\n# Other\nText"]) {
    await assert.rejects(loadDeckSkill("ui-101", async () => new Response(text)), /Invalid/);
  }
});
