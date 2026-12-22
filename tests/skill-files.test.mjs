import test from "node:test";
import assert from "node:assert/strict";
import { importSkill, isResourceName, joinSections, parseSkillText, readTextFile, resourceName, SKILL_RESOURCE_MAX, splitSections } from "../src/skillFiles.ts";

const file = (path, text) => ({ path, size: new TextEncoder().encode(text).length, text: async () => text });

test("a SKILL.md header is read plain, quoted and folded", () => {
  const read = (description) => parseSkillText(`---\nname: ios-like-apple\ndescription: ${description}\nlicense: MIT\n---\n\n# iOS like Apple\n\n## Principles\nOne accent.\n`);
  assert.deepEqual(read("Calm screens: spacing"), { title: "iOS like Apple", description: "Calm screens: spacing", instructions: "## Principles\nOne accent.", resources: [] });
  assert.equal(read(String.raw`"Say \"hi\""`).description, 'Say "hi"');
  assert.equal(read("'It''s calm'").description, "It's calm");
  assert.equal(read(">-\n  Calm\n  screens").description, "Calm screens");
});

test("text without a header or title still imports, and an empty one does not", () => {
  assert.deepEqual(parseSkillText("\uFEFFJust do it.\r\nTwice."), { title: "", description: "", instructions: "Just do it.\nTwice.", resources: [] });
  assert.equal(parseSkillText("---\nname: my-quiet-mode\ndescription: x\n---\nHush.").title, "Quiet mode");
  assert.throws(() => parseSkillText("---\nname: x\n---\n"), /no instructions/);
});

test("importing a folder keeps text references and reports everything else", async () => {
  const { skill, notes } = await importSkill([
    file("demo/SKILL.md", "---\nname: demo\ndescription: d\n---\n# Demo\n\nRead tokens.md."),
    file("demo/references/tokens.md", "8px\r\n"),
    file("demo/references/photo.png", "\0\uFFFD"),
    file("demo/references/deep/more.md", "x"),
    file("demo/scripts/run.sh", "rm -rf /"),
    file("demo/.DS_Store", "\0"),
  ]);
  assert.deepEqual(skill.resources, [{ name: "tokens.md", text: "8px\n" }]);
  assert.equal(notes.length, 1);
  for (const left of ["photo.png", "deep/more.md", "scripts/run.sh"]) assert.ok(notes[0].includes(left), left);
  assert.ok(!notes[0].includes("DS_Store"));
});

test("an imported reference with a name Deck can't keep is renamed, and says so", async () => {
  const { skill, notes } = await importSkill([file("d/SKILL.md", "# D\n\nSee _shared.md"), file("d/references/_shared.md", "x")]);
  assert.equal(skill.resources[0].name, "shared.md");
  assert.match(notes[0], /Renamed _shared\.md to shared\.md/);
});

test("a folder without one clear skill is refused", async () => {
  await assert.rejects(importSkill([file("a/readme.md", "x"), file("a/b.md", "y")]), /no SKILL\.md/);
  await assert.rejects(importSkill([file("all/a/SKILL.md", "x"), file("all/b/SKILL.md", "y")]), /several skills/);
});

test("binary and oversized files are refused by name", async () => {
  await assert.rejects(readTextFile(file("a/b.png", "\uFFFDPNG")), /b\.png isn't a text file/);
  await assert.rejects(readTextFile({ path: "big.txt", size: SKILL_RESOURCE_MAX + 1, text: async () => "" }), /over 64 KB/);
});

test("reference names become ones Deck can keep, without collisions", () => {
  assert.equal(resourceName("My notes (1).md", []), "My-notes-1-.md");
  assert.equal(resourceName("row.tsx", ["ROW.tsx", "row-2.tsx"]), "row-3.tsx");
  for (const name of ["../../etc/passwd", ".env", "日本語", "_shared.md", "aux.js", "COM1", "con.tar.gz", "a".repeat(200) + ".md", ""]) assert.ok(isResourceName(resourceName(name, [])), name);
});

test("sections split at headings, not inside code, and join back", () => {
  const text = "Intro.\n\n## Principles\n\nOne.\n\n```md\n## not a heading\n```\n\n## Checks\n\nTwo.";
  const sections = splitSections(text);
  assert.deepEqual(sections.map((s) => s.heading), ["", "Principles", "Checks"]);
  assert.equal(joinSections(sections), text);
  assert.deepEqual(splitSections("## Only\nx").map((s) => s.heading), ["Only"]);
  assert.deepEqual(splitSections(""), [{ heading: "", text: "" }]);
  assert.equal(joinSections([{ heading: "", text: " " }, { heading: "A", text: "b" }]), "## A\n\nb");
});
