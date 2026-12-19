import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { DEFAULT_SETTINGS, readSettings } from "../src/settings.ts";
import { savedStatusEmojis } from "../src/phoneRules.ts";

const source = (path) => readFileSync(new URL(path, import.meta.url), "utf8");

test("new threads default to unlimited bot rounds and preserve saved limits", () => {
  assert.equal(DEFAULT_SETTINGS.newThread.max_bot_hops, null);
  assert.equal(readSettings({ newThread: {} }).newThread.max_bot_hops, null);
  assert.equal(readSettings({ newThread: { max_bot_hops: 3 } }).newThread.max_bot_hops, 3);
});

test("desktop, popout, and phone thread defaults allow unlimited rounds", () => {
  assert.match(source("../src/ChatPane.tsx"), /newThread = \{ policy: "mention", max_bot_hops: null, status_emojis: false \}/);
  assert.match(source("../src/PopoutApp.tsx"), /newThread: \{ policy: "mention", max_bot_hops: null, status_emojis: false \}/);
  assert.match(source("../src/phone/PhoneApp.tsx"), /const NEW_THREAD: RoomOptions = \{ policy: "mention", max_bot_hops: null, status_emojis: false \}/);
});

test("new local chats still default to three rounds and take Status emojis from settings", () => {
  assert.match(source("../src/desktopChats.ts"), /"chat_create", [^\n]+options: \{ policy: "everyone", max_bot_hops: 3, status_emojis: live\.current\.newThread\.status_emojis === true \}/);
  assert.match(source("../src/App.tsx"), /useDesktopChats\(\{[\s\S]*?newThread: settings\.newThread,/);
  const phone = source("../src/phone/PhoneApp.tsx");
  assert.equal((phone.match(/"chat_create"/g) ?? []).length, 2);
  assert.equal((phone.match(/options: \{ policy: "everyone", max_bot_hops: 3, status_emojis: await hostStatusEmojis\(host\.backend\) \}/g) ?? []).length, 2);
  assert.doesNotMatch(phone, /"chat_create", [^\n]+status_emojis: false/);
});

test("phone and desktop new threads honor the machine's Status emojis setting", () => {
  const phone = source("../src/phone/PhoneApp.tsx");
  assert.match(phone, /roomCreate\(threadId, \[profile\], await machineNewThread\(route\), project\.cwd\)/);
  assert.match(phone, /const newThread = await machineNewThread\(host\.backend\);/);
  assert.doesNotMatch(phone, /options: NEW_THREAD/);
  assert.equal(savedStatusEmojis({ statusEmojis: true }), true);
  assert.equal(savedStatusEmojis({ newThread: { status_emojis: true } }), true);
  assert.equal(savedStatusEmojis({ statusEmojis: "yes", newThread: { status_emojis: "yes" } }), false);
  assert.equal(savedStatusEmojis(null), false);
});
