import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { appFile } from "../desktop/files.mjs";
import { indexSkills, indexSkillsWithBodies, parseSkill, renderRustCatalog, skillMetadata } from "../scripts/index-deck-skills.mjs";
import { searchDeckSkills, loadDeckSkill, parseDeckSkillBody, normalizeDeckSkills, MAX_MESSAGE_SKILLS } from "../src/deckSkills.ts";

test("indexing parses YAML frontmatter directly, supports valid punctuation, and surfaces raw js-yaml errors", () => {
  const source = "---\nname: sample\ndescription: \"Check: [layout], *focus* & #contrast\"\n---\n\n# Sample\nBody instructions.";
  const meta = skillMetadata("sample", source.replaceAll("\n", "\r\n"));
  assert.deepEqual(meta, { id: "sample", title: "Sample", description: "Check: [layout], *focus* & #contrast" });
  // Cross-check the indexer metadata against the runtime body parser on the exact same source.
  assert.equal(parseDeckSkillBody(meta, source), "# Sample\nBody instructions.");

  // Unquoted YAML with brackets or hashes still parses when valid YAML.
  const bracketed = "---\nname: sample\ndescription: Plain [text] works\n---\n# Sample\nBody.";
  const bracketMeta = skillMetadata("sample", bracketed);
  assert.equal(bracketMeta.description, "Plain [text] works");
  assert.equal(parseDeckSkillBody(bracketMeta, bracketed), "# Sample\nBody.");

  // Invalid YAML surfaces the raw js-yaml YAMLException instead of hiding it behind a regex error.
  assert.throws(
    () => skillMetadata("sample", "---\nname: sample\ndescription: [unterminated\n---\n# Sample\nBody."),
    (err) => err?.name === "YAMLException",
  );

  // Extra keys, wrong name, trailing heading spaces, or empty body are still rejected.
  assert.throws(() => skillMetadata("sample", "---\nname: sample\ndescription: Plain\nversion: 1\n---\n# Sample\nBody."), /Invalid skill metadata keys/);
  assert.throws(() => skillMetadata("sample", "---\nname: other\ndescription: Plain\n---\n# Sample\nBody."), /Invalid skill metadata/);
  assert.throws(() => skillMetadata("sample", "---\nname: sample\ndescription: Plain\n---\n# Sample \nBody."), /Invalid skill title/);
  assert.throws(() => skillMetadata("sample", "---\nname: sample\ndescription: Plain\n---\n# Sample\n   "), /Invalid skill title/);
});

test("the picker index, desktop route, and embedded Rust catalog stay in sync with public/skills", async () => {
  const skills = searchDeckSkills();
  const indexed = indexSkillsWithBodies();
  assert.deepEqual(skills, indexSkills(), "Run node scripts/index-deck-skills.mjs");
  assert.equal(skills.length, 15);

  const rustGenerated = await readFile(new URL("../crates/apex-core/src/deck_skills_generated.rs", import.meta.url), "utf8");
  assert.equal(rustGenerated, renderRustCatalog(indexed), "Rust catalog drifted from public/skills; run node scripts/index-deck-skills.mjs");

  const root = fileURLToPath(new URL("../public/", import.meta.url));
  for (const entry of indexed) {
    const filePath = appFile(root, "app://deck/skills/" + entry.id + "/SKILL.md");
    const raw = await readFile(filePath, "utf8");
    const parsed = parseSkill(entry.id, raw);
    const body = await loadDeckSkill(entry.id, async path => new Response(await readFile(appFile(root, "app://deck" + path))));
    assert.equal(body, parsed.body);
    assert.equal(body.split("\n")[0], "# " + entry.title);
    assert.ok(body.slice(entry.title.length + 2).trim());
  }
});

test("search combines words across metadata and category and returns independent results", () => {
  const results = searchDeckSkills("  Hierarchy  UI ");
  assert.ok(results.some(skill => skill.id === "ui-101"));
  results[0].id = "changed";
  assert.deepEqual(searchDeckSkills("changed"), []);
  assert.equal(searchDeckSkills("deep-debugging")[0].title, "Deep Debugging");
  assert.ok(searchDeckSkills("quality").some(skill => skill.id === "code-review"));
});

test("normalizeDeckSkills dedupes, drops unknown ids, and enforces the cap", () => {
  const all = searchDeckSkills().map(s => s.id);
  const normalized = normalizeDeckSkills([" ui-101 ", "unknown-skill", "ui-101", ...all]);
  assert.equal(normalized.length, MAX_MESSAGE_SKILLS);
  assert.equal(normalized[0], "ui-101");
  assert.equal(new Set(normalized).size, MAX_MESSAGE_SKILLS);
  assert.ok(!normalized.includes("unknown-skill"));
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
