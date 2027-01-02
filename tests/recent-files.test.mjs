import test from "node:test";
import assert from "node:assert/strict";
import { rememberFile, fileKind, findFiles, loadRecentFiles, recentFiles, restoreRecentFiles } from "../src/recentFiles.ts";

test("recent files keep the newest first, once each, and at most 30", () => {
  let list = [];
  for (let i = 0; i < 35; i++) list = rememberFile(list, `/f/${i}.txt`, i);
  list = rememberFile(list, "/f/34.txt", 99);
  assert.equal(list.length, 30);
  assert.equal(list[0].path, "/f/34.txt");
  assert.equal(list[0].name, "34.txt");
  assert.equal(list.filter((f) => f.path === "/f/34.txt").length, 1);
});

test("a file's kind comes from its extension, and search reads its name", () => {
  assert.equal(fileKind("shot.PNG"), "img");
  assert.equal(fileKind("photo.jpeg"), "img");
  assert.equal(fileKind("notes.md"), "doc");
  const list = [rememberFile([], "/a/image (22).png", 1)[0], rememberFile([], "/b/daemon-ubuntu.md", 2)[0]];
  assert.deepEqual(findFiles(list, "DAEMON").map((f) => f.name), ["daemon-ubuntu.md"]);
  assert.deepEqual(findFiles(list, "").length, 2);
});

const KEY = "apex-deck.recent-files.v1";
const store = new Map();
globalThis.localStorage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)) };

test("copies that finish out of order keep pick order", () => {
  let list = rememberFile([], "/f/later.txt", 2);
  list = rememberFile(list, "/f/slow.txt", 1);
  assert.deepEqual(list.map((f) => f.name), ["later.txt", "slow.txt"]);
});

test("the list saved before is backed up once, still opens, and can be put back", () => {
  // A copy of a list as the previous version saved it.
  const old = JSON.stringify([{ path: "/f/old.txt", name: "old.txt", at: 1 }]);
  store.set(KEY, old);
  assert.deepEqual(recentFiles.get().map((f) => f.name), ["old.txt"]);
  // No time given, as the multi-host smoke test calls it: it must default to now and survive a reload.
  recentFiles.remember("/f/new.txt");
  recentFiles.remember("/f/newer.txt");
  assert.equal(store.get(`${KEY}.backup`), old);
  assert.equal(loadRecentFiles().length, 3);
  assert.equal(restoreRecentFiles(), true);
  assert.equal(store.get(KEY), old);
  assert.deepEqual(recentFiles.get().map((f) => f.name), ["old.txt"]);
});

test("the saved list is left alone when it can't be backed up", () => {
  store.clear();
  store.set(KEY, "[]");
  const set = localStorage.setItem;
  localStorage.setItem = (k, v) => { if (k.endsWith(".backup")) throw new Error("full"); set(k, v); };
  try { recentFiles.remember("/f/a.txt"); } finally { localStorage.setItem = set; }
  assert.equal(store.get(KEY), "[]");
});
