import test from "node:test";
import assert from "node:assert/strict";
import { readSettings } from "../src/settings.ts";
import { folderOverride, readWorktrees, preferredFolder } from "../src/worktreePreferences.ts";
import { searchSettings, CATALOG_ENTRIES } from "../src/settingsCatalog.ts";

test("worktree defaults and malformed settings are safe", () => {
  assert.deepEqual(readWorktrees({ keep: -1, cleanup: "no", root: 0, fetch: "true" }),
    { root: "", fetch: false, cleanup: true, ask: true, keep: 15, environments: [] });
  assert.equal(preferredFolder(readWorktrees(null), "/repo", "topic"), "~/.deck/worktrees/repo/topic");
  assert.equal(folderOverride(readWorktrees(null), "/repo", "topic", null), null);
  assert.equal(folderOverride(readWorktrees(null), "/repo", "topic", "/chosen"), "/chosen");
  assert.ok(searchSettings("cleanup", CATALOG_ENTRIES).some(row => row.section === "worktrees"));
});

test("saved project roots override the machine root and preserve branch folders", () => {
  const prefs = { root: "D:\\copies\\", fetch: true, cleanup: false, keep: 8, ask: false,
    environments: [{ project: "C:\\src\\deck", root: "E:\\special" }] };
  assert.equal(folderOverride(prefs, "C:/src/deck", "main", null), "E:/special/deck/main");
  assert.deepEqual(readSettings({worktrees: prefs}).worktrees, prefs);
  assert.equal(preferredFolder(prefs, "C:/src/deck/", "fix/bug"), "E:/special/deck/fix-bug");
  assert.equal(preferredFolder(prefs, "C:/src/other", "main"), "D:/copies/other/main");
});
