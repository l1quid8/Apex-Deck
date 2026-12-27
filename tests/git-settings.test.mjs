import assert from "node:assert/strict";
import test from "node:test";
import { agentsOpenPullRequests } from "../src/gitSettings.ts";
import { CATALOG_ENTRIES, searchSettings } from "../src/settingsCatalog.ts";

test("agentsOpenPullRequests defaults to off and only accepts true", () => {
  assert.equal(agentsOpenPullRequests(undefined), false);
  assert.equal(agentsOpenPullRequests(null), false);
  assert.equal(agentsOpenPullRequests({}), false);
  assert.equal(agentsOpenPullRequests({ agentsOpenPullRequests: "true" }), false);
  assert.equal(agentsOpenPullRequests({ agentsOpenPullRequests: false }), false);
  assert.equal(agentsOpenPullRequests({ agentsOpenPullRequests: true }), true);
});

test("the pull request setting is found under Agents", () => {
  const entry = CATALOG_ENTRIES.find((e) => e.id === "agents-open-pull-requests");
  assert.equal(entry.section, "agents");
  assert.ok(searchSettings("git", CATALOG_ENTRIES).includes(entry));
});
