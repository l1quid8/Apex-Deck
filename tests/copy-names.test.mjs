import test from "node:test";
import assert from "node:assert/strict";
import { agentLabel, copyPolicy, nextCopyNumber, withNewCopyPicks, copiesUnderOriginals } from "../src/copyNames.ts";

const people = [{ id: "agent-27620d68-aaaa", display_name: "Negron" }, { id: "forge", display_name: "Forge" }];

test("a copy that left is labelled from its original", () => {
  assert.equal(agentLabel("agent-27620d68-aaaa-copy2-e44643", people), "Negron 2");
  assert.equal(agentLabel("agent-27620d68-aaaa-copy12-0a1b2c", people), "Negron 12");
});
test("a name in the roster wins", () => {
  const withCopy = [...people, { id: "forge-copy2-abcdef", display_name: "Forge Two" }];
  assert.equal(agentLabel("forge-copy2-abcdef", withCopy), "Forge Two");
});
test("anything else falls back to the id", () => {
  assert.equal(agentLabel("ghost", people), "ghost");
  assert.equal(agentLabel("forge-copy1-abcdef", people), "forge-copy1-abcdef");
  assert.equal(agentLabel("forge-copy2-ABCDEF", people), "forge-copy2-ABCDEF");
  assert.equal(agentLabel("nobody-copy2-abcdef", people), "nobody-copy2-abcdef");
});

const crew = [
  { id: "thadious", display_name: "Thadious" },
  { id: "forge", display_name: "Forge" },
  { id: "thadious-copy2-a1b2c3", display_name: "Thadious 2" },
];
test("the next copy number skips taken names, like the host", () => {
  assert.equal(nextCopyNumber(crew[0], crew), 3);
  assert.equal(nextCopyNumber(crew[1], crew), 2);
  const clash = [...crew, { id: "mine", display_name: "Forge 2" }];
  assert.equal(nextCopyNumber(crew[1], clash), 3, "a person-made Forge 2 is skipped");
  assert.equal(nextCopyNumber(crew[2], crew), null, "copies have no copies");
  assert.equal(nextCopyNumber(crew[0], crew, 1), null, "at the limit");
});
test("copies sit under their original", () => {
  assert.deepEqual(copiesUnderOriginals(crew).map((p) => p.id), ["thadious", "thadious-copy2-a1b2c3", "forge"]);
  const orphan = [{ id: "gone-copy2-a1b2c3", display_name: "Gone 2" }, crew[1]];
  assert.deepEqual(copiesUnderOriginals(orphan).map((p) => p.id), ["gone-copy2-a1b2c3", "forge"]);
});
test("the @ list offers a new copy after each family, only in work threads with copies on", () => {
  const on = { enabled: true, maxPerAgent: 4 };
  const picks = withNewCopyPicks(crew, on, true).map((p) => p.mention ?? p.id);
  assert.deepEqual(picks, ["thadious", "thadious-copy2-a1b2c3", "thadious-3", "forge", "forge-2"]);
  assert.equal(withNewCopyPicks(crew, on, true)[2].display_name, "Thadious 3 · new copy");
  assert.deepEqual(withNewCopyPicks(crew, on, false), copiesUnderOriginals(crew), "talk-only chats");
  assert.deepEqual(withNewCopyPicks(crew, { enabled: false, maxPerAgent: 4 }, true), copiesUnderOriginals(crew), "copies off");
  assert.deepEqual(withNewCopyPicks(crew, { enabled: true, maxPerAgent: 1 }, true).map((p) => p.mention ?? p.id), ["thadious", "thadious-copy2-a1b2c3", "forge", "forge-2"]);
  assert.doesNotThrow(() => withNewCopyPicks([{ id: "gone-copy2-a1b2c3", display_name: "Gone 2" }], on, true));
  const copyFirst = [crew.find((p) => p.id === "thadious-copy2-a1b2c3"), crew.find((p) => p.id === "thadious")];
  assert.deepEqual(withNewCopyPicks(copyFirst, on, true).map((p) => p.mention ?? p.id), ["thadious", "thadious-copy2-a1b2c3", "thadious-3"], "a copy listed before its original");
  const scrambled = [{ id: "thadious", display_name: "Thadious" }, { id: "forge", display_name: "Forge" }, { id: "thadious-copy2-a1b2c3", display_name: "Thadious 2" }];
  assert.deepEqual(withNewCopyPicks(scrambled, { enabled: false, maxPerAgent: 4 }, true).map((p) => p.id), ["thadious", "thadious-copy2-a1b2c3", "forge"], "copies stay under their original with copies off");
});
test("the copy setting falls back when missing or out of range", () => {
  assert.deepEqual(copyPolicy(null), { enabled: true, maxPerAgent: 4 });
  assert.deepEqual(copyPolicy({ agentCopies: { enabled: false, maxPerAgent: 2 } }), { enabled: false, maxPerAgent: 2 });
  assert.deepEqual(copyPolicy({ agentCopies: { enabled: "no", maxPerAgent: 9 } }), { enabled: true, maxPerAgent: 4 });
  assert.deepEqual(copyPolicy({ agentCopies: { maxPerAgent: 0 } }), { enabled: true, maxPerAgent: 4 });
});
