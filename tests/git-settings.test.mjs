import assert from "node:assert/strict";
import test from "node:test";
import { agentsOpenPullRequests } from "../src/gitSettings.ts";
import { CATALOG_SECTIONS, CATALOG_ENTRIES } from "../src/settingsCatalog.ts";

test("agentsOpenPullRequests defaults to off and only accepts true", () => {
  assert.equal(agentsOpenPullRequests(undefined), false);
  assert.equal(agentsOpenPullRequests(null), false);
  assert.equal(agentsOpenPullRequests({}), false);
  assert.equal(agentsOpenPullRequests({ agentsOpenPullRequests: "true" }), false);
  assert.equal(agentsOpenPullRequests({ agentsOpenPullRequests: false }), false);
  assert.equal(agentsOpenPullRequests({ agentsOpenPullRequests: true }), true);
});

test("Git settings section exists with only the PR toggle", () => {
  const section = CATALOG_SECTIONS.find((s) => s.id === "git");
  assert.ok(section, "Git section should be present");
  assert.equal(section.label, "Git");
  const entries = CATALOG_ENTRIES.filter((e) => e.section === "git");
  assert.deepEqual(
    entries.map((e) => e.id),
    ["agents-open-pull-requests"],
  );
});
