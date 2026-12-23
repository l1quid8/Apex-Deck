import assert from "node:assert/strict";
import test from "node:test";
import { autoCompactEnabled } from "../src/autoCompact.ts";

test("autoCompactEnabled defaults to off and only accepts boolean true", () => {
  assert.equal(autoCompactEnabled(null), false);
  assert.equal(autoCompactEnabled(undefined), false);
  assert.equal(autoCompactEnabled({}), false);
  assert.equal(autoCompactEnabled({ autoCompact: false }), false);
  assert.equal(autoCompactEnabled({ autoCompact: "true" }), false);
  assert.equal(autoCompactEnabled({ autoCompact: 1 }), false);
  assert.equal(autoCompactEnabled({ autoCompact: true }), true);
});
