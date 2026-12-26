import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { Capacitor } from "@capacitor/core";
import { isShareLink, openIncomingLinks, shouldAutoScan } from "../src/phone/incomingLinks.ts";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const read = (rel) => fs.readFileSync(path.join(ROOT, rel), "utf8");

// Fake the Capacitor native seam (identical to tests/phoneAppLock.test.mjs).
const listeners = {};
const removed = [];
let answers = {};

Capacitor.PluginHeaders = [{
  name: "ApexShareInbox",
  methods: [
    { name: "list", rtype: "promise" },
    { name: "readFile", rtype: "promise" },
    { name: "assign", rtype: "promise" },
    { name: "unassign", rtype: "promise" },
    { name: "consume", rtype: "promise" },
    { name: "addListener", rtype: "callback" },
    { name: "removeListener", rtype: "callback" },
  ],
}];
Capacitor.nativePromise = async (plugin, method, options) => {
  assert.equal(plugin, "ApexShareInbox");
  const answer = answers[method];
  if (answer instanceof Error) throw answer;
  return typeof answer === "function" ? answer(options) : answer;
};
Capacitor.nativeCallback = async (_plugin, method, options, callback) => {
  if (method === "addListener") listeners[options.eventName] = callback;
  else if (method === "removeListener") removed.push(options);
  return 1;
};

const {
  assignShareBatch,
  base64ToBytes,
  consumeShareBatch,
  joinNote,
  listShareBatches,
  loadSharedBatch,
  mergeSharedFiles,
  parseShareBatch,
  shareInboxPresent,
  unassignShareBatch,
  watchShareInbox,
} = await import("../src/phone/shareInbox.ts");

const flush = () => new Promise((resolve) => setImmediate(resolve));

function fakeApp() {
  let listener = null;
  let launch = Promise.resolve(undefined);
  return {
    setLaunch(value) { launch = Promise.resolve(value); },
    emit(url) { listener?.({ url }); },
    addListener(_event, cb) {
      listener = cb;
      return Promise.resolve({ async remove() { if (listener === cb) listener = null; } });
    },
    getLaunchUrl() { return launch; },
  };
}

test("isShareLink recognizes Stable, Nightly, and Dev share handoff URLs only", () => {
  assert.equal(isShareLink("apexdeck://share"), true);
  assert.equal(isShareLink("apexdeck://share?batch=123-abc"), true);
  assert.equal(isShareLink("apexdeck-nightly://share?batch=123"), true);
  assert.equal(isShareLink("apexdeck-dev://share"), true);
  assert.equal(isShareLink("apexdeck://pair?p=abc"), false);
  assert.equal(isShareLink("https://apexdeck.dev/share"), false);
  assert.equal(isShareLink("not a url"), false);
});

test("incoming share links invoke onShare without failing pairing validation or opening auto-scan", async () => {
  const app = fakeApp();
  const url = "apexdeck://share?batch=1700000000000-abc";
  app.setLaunch({ url });
  const shared = [];
  const invalid = [];
  const paired = [];

  const opened = openIncomingLinks(app, async (u) => { paired.push(u); return "paired"; }, {
    refuse() {},
    invalid(msg) { invalid.push(msg); },
    onShare(u) { shared.push(u); },
  });

  // Warm event + cold launch for the exact same share URL triggers onShare once.
  app.emit(url);
  const launch = await opened.launch;
  await flush();

  assert.equal(launch, url);
  assert.equal(shouldAutoScan(launch, 0, true), false, "launching via share must not pop the QR scanner");
  assert.deepEqual(shared, [url]);
  assert.deepEqual(invalid, []);
  assert.deepEqual(paired, []);

  // A subsequent share batch URL fires onShare again.
  const second = "apexdeck://share?batch=1700000000001-def";
  app.emit(second);
  await flush();
  assert.deepEqual(shared, [url, second]);
  opened.close();
});

test("joinNote appends shared text below existing box text without replacing it", () => {
  assert.equal(joinNote("", "New bug note"), "New bug note");
  assert.equal(joinNote("Already typed  ", "Shared note"), "Already typed\n\nShared note");
  assert.equal(joinNote("Already typed", "   "), "Already typed");
});

test("mergeSharedFiles deduplicates repeated hydration by attachment id", () => {
  const a = { id: "share:b1:f0", name: "shot.png", bytes: new Uint8Array([1, 2]), shareBatchId: "b1" };
  const b = { id: "share:b1:f1", name: "log.txt", bytes: new Uint8Array([3, 4]), shareBatchId: "b1" };
  assert.deepEqual(mergeSharedFiles([a], [a, b]).map((f) => f.id), ["share:b1:f0", "share:b1:f1"]);
});

test("shareInbox bridge lists, loads bytes, assigns, unassigns, consumes, and watches cleanly", async () => {
  assert.equal(shareInboxPresent(), true);
  const rawPayload = Buffer.from([137, 80, 78, 71]).toString("base64");
  const seenCalls = [];
  answers = {
    list: {
      batches: [
        {
          id: "1700000000000-abc",
          createdAt: 1700000000000,
          text: "'Default' is cramped.",
          warnings: ["clip.mov wasn’t attached (over 5 MB)."],
          files: [{ id: "f0", storedName: "00-shot.png", name: "shot.png", type: "image/png", size: 4 }],
        },
        { id: "empty-corrupt", text: "   ", files: [] },
      ],
    },
    readFile: (opts) => { seenCalls.push(["readFile", opts]); return { base64: rawPayload }; },
    assign: (opts) => { seenCalls.push(["assign", opts]); return { ok: true }; },
    unassign: (opts) => { seenCalls.push(["unassign", opts]); return { ok: true }; },
    consume: (opts) => { seenCalls.push(["consume", opts]); return { ok: true }; },
  };

  const batches = await listShareBatches();
  assert.equal(batches.length, 1);
  assert.equal(batches[0].id, "1700000000000-abc");

  const loaded = await loadSharedBatch(batches[0]);
  assert.ok(loaded);
  assert.equal(loaded.batchId, "1700000000000-abc");
  assert.equal(loaded.text, "'Default' is cramped.");
  assert.deepEqual(loaded.warnings, ["clip.mov wasn’t attached (over 5 MB)."]);
  assert.equal(loaded.files.length, 1);
  assert.equal(loaded.files[0].shareBatchId, "1700000000000-abc");
  assert.deepEqual([...loaded.files[0].bytes], [...base64ToBytes(rawPayload)]);

  assert.equal(await assignShareBatch(batches[0].id, { kind: "thread", key: "local:p1", hostId: "local", paneId: "p1" }), true);
  assert.equal(await unassignShareBatch(batches[0].id), true);
  assert.equal(await consumeShareBatch(batches[0].id), true);

  let pings = 0;
  const stop = await watchShareInbox(() => { pings += 1; });
  listeners.inboxChanged({ pendingCount: 1 });
  assert.equal(pings, 1);
  await stop();
  assert.equal(removed.length, 1);
  assert.equal(removed[0].eventName, "inboxChanged");
});

test("parseShareBatch tolerates malformed native payloads safely", () => {
  assert.equal(parseShareBatch(null), null);
  assert.equal(parseShareBatch({ id: "" }), null);
  assert.equal(parseShareBatch({ id: "b1", text: "", files: [] }), null);
  const valid = parseShareBatch({ id: "b1", text: "hi", assigned: { kind: "invalid", key: "k" } });
  assert.ok(valid);
  assert.equal(valid.assigned, undefined);
});

test("Xcode project and entitlements wire AskApexDeck Action Extension across Stable, Nightly, and Dev", () => {
  const pbx = read("iphone/App/App.xcodeproj/project.pbxproj");
  for (const needle of [
    "AskApexDeck.appex",
    "com.apple.product-type.app-extension",
    "APPLICATION_EXTENSION_API_ONLY = YES;",
    "APP_GROUP_ID = group.dev.apexdeck.phone;",
    "APP_GROUP_ID = group.dev.apexdeck.phone.nightly;",
    "PRODUCT_BUNDLE_IDENTIFIER = dev.apexdeck.phone.share;",
    "PRODUCT_BUNDLE_IDENTIFIER = dev.apexdeck.phone.nightly.share;",
    "APEX_BUNDLE_SUFFIX = .share;",
    "ShareInboxStore.swift",
    "ShareInboxPlugin.swift",
    "ActionViewController.swift",
    "SharePayloadExtractor.swift",
  ]) {
    assert.ok(pbx.includes(needle), `project.pbxproj must include: ${needle}`);
  }

  const appEnt = read("iphone/App/App/App.entitlements");
  assert.ok(appEnt.includes("<string>$(APP_GROUP_ID)</string>"));

  const extEnt = read("iphone/App/AskApexDeck/AskApexDeck.entitlements");
  assert.ok(extEnt.includes("<string>$(APP_GROUP_ID)</string>"));
  assert.ok(!extEnt.includes("aps-environment"), "extension must not request push entitlements");
  assert.ok(!extEnt.includes("keychain-access-groups"), "extension must not share keychain access");

  const extPlist = read("iphone/App/AskApexDeck/Info.plist");
  assert.ok(extPlist.includes("<string>Ask $(APP_DISPLAY_NAME)</string>"));
  assert.ok(extPlist.includes("<string>com.apple.ui-services</string>"));
  assert.ok(extPlist.includes("<string>$(APP_GROUP_ID)</string>"));
  assert.ok(extPlist.includes("<string>$(APP_URL_SCHEME)</string>"));

  const devConfig = read("iphone/dev-app.xcconfig");
  assert.ok(devConfig.includes("APP_GROUP_ID = group.dev.apexdeck.phone.vpstest"));
  assert.ok(devConfig.includes("$(APEX_BUNDLE_SUFFIX)"));

  const pluginSwift = read("iphone/App/App/ShareInboxPlugin.swift");
  assert.ok(pluginSwift.includes("!AppLock.shared.locked"), "ShareInboxPlugin must respect AppLock");
});

test("a file read while the app was open is not handed over once it has locked", () => {
  const swift = read("iphone/App/App/ShareInboxPlugin.swift");
  const answer = swift.slice(swift.indexOf("try store.readFileData("), swift.indexOf('call.resolve(["base64"'));
  assert.match(answer, /DispatchQueue\.main\.async \{[\s\S]*guard !AppLock\.shared\.locked else \{\s*call\.reject\("App is locked\.", "LOCKED"\)\s*return/);
  // The codes that let the web app drop a file are the ones the store sends for a file that is gone.
  const codes = [...read("iphone/App/Shared/ShareInboxStore.swift").matchAll(/return "(FILE_\w+)"/g)].map((match) => match[1]);
  const dropped = read("src/phone/shareInbox.ts").match(/GONE_FOR_GOOD = new Set\(\[([^\]]*)\]/)[1].match(/\w+/g);
  assert.deepEqual(codes.sort(), dropped.sort());
});

test("native ShareInboxStore Swift checks pass", { skip: process.platform !== "darwin" }, () => {
  const tmpBin = path.join(os.tmpdir(), `share-inbox-check-${process.pid}-${Date.now()}`);
  try {
    execFileSync("swiftc", [
      path.join(ROOT, "iphone/App/Shared/ShareInboxStore.swift"),
      path.join(ROOT, "tests/native/ShareInboxStoreChecks.swift"),
      "-o",
      tmpBin,
    ], { stdio: "pipe" });
    const out = execFileSync(tmpBin, { encoding: "utf8" });
    assert.match(out, /Passed ShareInboxStore/);
  } finally {
    fs.rmSync(tmpBin, { force: true });
  }
});

test("an assistant's limit counts bytes, as the machine does, after the ends are trimmed", async () => {
  const { tooLongForAssistant } = await import("../src/phone/shareInbox.ts");
  const limit = /pub const MAX_TEXT_BYTES: usize = (\d+) \* (\d+);/.exec(read("crates/apex-host/src/personal.rs"));
  const bytes = Number(limit[1]) * Number(limit[2]);
  assert.equal(tooLongForAssistant("a".repeat(bytes)), false);
  assert.equal(tooLongForAssistant(`${"a".repeat(bytes)}\n\n`), false);
  assert.equal(tooLongForAssistant("a".repeat(bytes + 1)), true);
  assert.equal(tooLongForAssistant("é".repeat(bytes / 2 + 1)), true);
});

test("the app starts its page on the unlock the lock really announces", () => {
  const scene = read("iphone/App/App/SceneDelegate.swift");
  assert.match(read("iphone/App/App/AppLock.swift"), /post\(name: AppLock\.didUnlock/);
  assert.match(scene, /addObserver\(self, selector: #selector\(appUnlocked\),\s*name: AppLock\.didUnlock/);
  assert.match(scene, /removeObserver\(self, name: AppLock\.didUnlock/);
  assert.doesNotMatch(scene, /ApexGeneratedCardsUnlocked/);
});
