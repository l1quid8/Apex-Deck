import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { transform } from "sucrase";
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

test("phone starts new threads with the owning machine's Status emojis setting on both room paths", async () => {
  const phone = source("../src/phone/PhoneApp.tsx");
  const defaults = phone.indexOf("const NEW_THREAD:");
  const tab = phone.indexOf("type Tab =", defaults);
  const start = phone.indexOf("const newThread = await machineNewThread(host.backend);", tab);
  const end = phone.indexOf("let snapshot: RoomSnapshot;", start);
  assert.ok(defaults >= 0 && tab > defaults && start > tab && end > start);
  const { code } = transform(phone.slice(defaults, tab) + phone.slice(start, end), { transforms: ["typescript"] });
  const create = new Function("savedStatusEmojis", "host", "useHostProfiles", "pendingAgents", "openWorkspace", "loadRoomState",
    `return (async () => { ${code} return open("thread"); })()`);
  for (const useHostProfiles of [false, true]) {
    for (const enabled of [true, false, undefined]) {
      const backend = {
        async call(command, args) {
          if (command === "settings_load") {
            if (enabled === undefined) throw new Error("Older machine");
            return { statusEmojis: enabled };
          }
          assert.equal(command, "room_create");
          assert.equal(useHostProfiles, true);
          return args.options;
        },
      };
      const options = await create(savedStatusEmojis, { backend }, useHostProfiles, [{ id: "agent" }], { path: "/project" },
        (route, id, agents, options) => {
          assert.equal(route, backend);
          assert.equal(useHostProfiles, false);
          return { snapshot: options };
        });
      assert.deepEqual(options, { policy: "mention", max_bot_hops: null, status_emojis: enabled === true });
    }
  }
  assert.doesNotMatch(phone, /options: NEW_THREAD/);
  assert.equal(savedStatusEmojis({ statusEmojis: true }), true);
  assert.equal(savedStatusEmojis({ newThread: { status_emojis: true } }), true);
  assert.equal(savedStatusEmojis({ statusEmojis: "yes", newThread: { status_emojis: "yes" } }), false);
  assert.equal(savedStatusEmojis(null), false);
});
