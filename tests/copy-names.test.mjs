import test from "node:test";
import assert from "node:assert/strict";
import { agentLabel, changeRoster, threadNames, copyPolicy, nextCopyNumber, copiesUnderOriginals, requestedCopyOriginal } from "../src/copyNames.ts";

const people = [{ id: "agent-27620d68-aaaa", display_name: "Negron" }, { id: "forge", display_name: "Forge" }];

test("a departed copy keeps its own name, never a guess from its original", () => {
  const id = "agent-00000000-0000-4000-8000-000000000001-copy2-37dc17";
  const original = [{ id: id.split("-copy")[0], display_name: "Legacy" }];
  assert.equal(agentLabel(id, original, [{ id, display_name: "Nova" }]), "Nova");
  assert.equal(agentLabel(id, original), "Former agent");
  assert.equal(agentLabel(id, []), "Former agent");
  assert.equal(agentLabel(id, [{ id, display_name: id }]), "Former agent");
  assert.equal(agentLabel(id, [], [{ id, display_name: "  " }]), "Former agent");
});
test("a name in the roster wins", () => {
  const withCopy = [...people, { id: "forge-copy2-abcdef", display_name: "Forge Two" }];
  assert.equal(agentLabel("forge-copy2-abcdef", withCopy), "Forge Two");
});
test("legacy ids and malformed copies are never displayed as names", () => {
  for (const id of ["ghost", "forge-copy1-abcdef", "forge-copy2-ABCDEF", "nobody-copy2-abcdef"]) {
    assert.equal(agentLabel(id, people), "Former agent");
  }
  assert.equal(agentLabel("deck", []), "Deck");
});

test("rename, removal, duplicate removal and rejoin only update the matching identity", () => {
  const copy = { id: "forge-copy2-abcdef", display_name: "Forge 2", persona: "private" };
  let room = { participants: [copy], formerParticipants: [{ id: "forge", display_name: "Ada" }] };
  room = changeRoster(room, [{ ...copy, display_name: "Nova" }]);
  room = changeRoster(changeRoster(room, []), []);
  assert.deepEqual(room.formerParticipants, [{ id: "forge", display_name: "Ada" }, { id: copy.id, display_name: "Nova" }]);
  room = changeRoster(room, [{ ...copy, id: "forge-copy2-111111" }]);
  assert.equal(threadNames(room).get(copy.id), "Nova");
  assert.deepEqual(room.participants.map(p => p.id), ["forge-copy2-111111"]);
  room = changeRoster(room, [...room.participants, { ...copy, display_name: "Atlas" }]);
  assert.equal(threadNames(room).get(copy.id), "Atlas");
  assert.ok(!room.formerParticipants.some(p => p.id === copy.id));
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
  const scrambled = [crew[1], crew[2], crew[0]];
  assert.deepEqual(copiesUnderOriginals(scrambled).map((p) => p.id), ["forge", "thadious", "thadious-copy2-a1b2c3"], "a copy listed before its original still sits under it");
});
test("the @ list offers only agents that are here, never an unstarted copy", () => {
  // The @ menu is the live roster, so a copy that the host has not started has no entry.
  const listed = copiesUnderOriginals(crew);
  assert.deepEqual(listed.map((p) => p.id), ["thadious", "thadious-copy2-a1b2c3", "forge"]);
  assert.equal(listed.some((p) => p.id.startsWith("new-copy:")), false, "no synthetic new-copy entries");
  assert.equal(listed.some((p) => "mention" in p), false, "nothing writes a handle the roster does not have");
  assert.deepEqual(copiesUnderOriginals(people).map((p) => p.id), ["agent-27620d68-aaaa", "forge"], "an agent with no copies lists alone");
});
test("typing a copy handle still asks for a new copy", () => {
  // Hiding the picks must not break manual typing: the text is what asks for the copy.
  assert.equal(requestedCopyOriginal("thadious-3", crew), "thadious");
  assert.equal(requestedCopyOriginal("forge-2", crew), "forge");
  assert.equal(requestedCopyOriginal("thadious-2", crew), null, "a copy that is here answers to its own handle");
  assert.equal(requestedCopyOriginal("thadious", crew), null, "the original answers to its own handle");
  assert.equal(requestedCopyOriginal("nobody-2", crew), null, "no such agent");
});
test("the copy setting falls back when missing or out of range", () => {
  assert.deepEqual(copyPolicy(null), { enabled: true, maxPerAgent: 4 });
  assert.deepEqual(copyPolicy({ agentCopies: { enabled: false, maxPerAgent: 2 } }), { enabled: false, maxPerAgent: 2 });
  assert.deepEqual(copyPolicy({ agentCopies: { enabled: "no", maxPerAgent: 9 } }), { enabled: true, maxPerAgent: 9 });
  assert.deepEqual(copyPolicy({ agentCopies: { maxPerAgent: 20 } }), { enabled: true, maxPerAgent: 20 });
  assert.deepEqual(copyPolicy({ agentCopies: { maxPerAgent: 21 } }), { enabled: true, maxPerAgent: 4 });
  assert.deepEqual(copyPolicy({ agentCopies: { maxPerAgent: 0 } }), { enabled: true, maxPerAgent: 4 });
});
