import test from "node:test";
import assert from "node:assert/strict";
import { agentLabel } from "../src/copyNames.ts";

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
