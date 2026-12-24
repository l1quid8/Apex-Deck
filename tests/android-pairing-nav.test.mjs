import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { pairingDeviceLabel } from "../src/phone/pairing.ts";
import { createBackLayers } from "../src/backLayers.ts";
import { keyboardLayoutMode, resolveBackAction } from "../src/phone/androidNavigation.ts";

function baseBack(overrides = {}) {
  return {
    keyboardOpen: false,
    layerOpen: false,
    inChat: false,
    tab: "threads",
    terminalViewing: false,
    financePage: "home",
    ...overrides,
  };
}

test("pairingDeviceLabel names Android phones accurately and preserves iPhone", () => {
  assert.equal(pairingDeviceLabel("android"), "Android phone");
  assert.equal(pairingDeviceLabel("ios"), "iPhone");
  assert.equal(pairingDeviceLabel("web"), "iPhone");
  assert.equal(pairingDeviceLabel(), "iPhone");
});

test("keyboardLayoutMode keeps iOS manual and uses OS resize on Android", () => {
  assert.equal(keyboardLayoutMode("ios"), "ios-manual");
  assert.equal(keyboardLayoutMode("android"), "android-resize");
  assert.equal(keyboardLayoutMode("web"), "viewport");
});

test("resolveBackAction dismisses keyboard, then top sheet, then detail, then backgrounds at root", () => {
  assert.equal(resolveBackAction(baseBack({ keyboardOpen: true, layerOpen: true, inChat: true })), "dismiss-keyboard");
  assert.equal(resolveBackAction(baseBack({ layerOpen: true, inChat: true })), "close-layer");
  assert.equal(resolveBackAction(baseBack({ layerOpen: true, tab: "finance", financePage: "spending" })), "close-layer");
  assert.equal(resolveBackAction(baseBack({ inChat: true })), "close-chat");

  assert.equal(resolveBackAction(baseBack({ tab: "app-permissions" })), "tab-computer");
  assert.equal(resolveBackAction(baseBack({ tab: "computer" })), "tab-machine-or-machines");
  assert.equal(resolveBackAction(baseBack({ tab: "machine" })), "tab-machines");
  assert.equal(resolveBackAction(baseBack({ tab: "appearance" })), "tab-settings");
  assert.equal(resolveBackAction(baseBack({ tab: "log" })), "tab-settings");
  assert.equal(resolveBackAction(baseBack({ tab: "settings" })), "tab-settings-return");
  assert.equal(resolveBackAction(baseBack({ tab: "machines" })), "tab-machines-return");
  assert.equal(resolveBackAction(baseBack({ tab: "code", terminalViewing: true })), "terminal-home");
  assert.equal(resolveBackAction(baseBack({ tab: "code", terminalViewing: false })), "tab-more");
  assert.equal(resolveBackAction(baseBack({ tab: "tasks" })), "tab-tasks-return");
  assert.equal(resolveBackAction(baseBack({ tab: "finance", financePage: "spending" })), "finance-home");
  assert.equal(resolveBackAction(baseBack({ tab: "finance", financePage: "home" })), "tab-more");
  assert.equal(resolveBackAction(baseBack({ tab: "agents" })), "tab-more");
  assert.equal(resolveBackAction(baseBack({ tab: "library" })), "tab-more");
  assert.equal(resolveBackAction(baseBack({ tab: "usage" })), "tab-more");

  assert.equal(resolveBackAction(baseBack({ tab: "threads" })), "minimize");
  assert.equal(resolveBackAction(baseBack({ tab: "alfred" })), "minimize");
  assert.equal(resolveBackAction(baseBack({ tab: "more" })), "minimize");
});

test("Back closes the newest layer with its own close, and a locked one holds", () => {
  const layers = createBackLayers();
  const log = [];
  assert.equal(layers.closeTop(), false);
  const removeSheet = layers.add(() => { log.push("sheet"); removeSheet(); });
  let locked = true;
  const removeConfirm = layers.add(() => { if (locked) return; log.push("confirm"); removeConfirm(); });

  // Locked: handled, but nothing closes, so what's behind it is untouched.
  assert.equal(layers.closeTop(), true);
  assert.deepEqual(log, []);
  locked = false;
  layers.closeTop();
  layers.closeTop();
  assert.deepEqual(log, ["confirm", "sheet"]);
  assert.equal(layers.open, false);
});

test("a layer that closes out of order leaves the others in place", () => {
  const layers = createBackLayers();
  const log = [];
  const removeUnder = layers.add(() => log.push("under"));
  layers.add(() => log.push("top"));
  removeUnder();
  removeUnder();
  layers.closeTop();
  assert.deepEqual(log, ["top"]);
});

test("every phone overlay joins Back's layers", () => {
  const source = (name) => fs.readFileSync(new URL(`../src/${name}`, import.meta.url), "utf8");
  const phone = fs.readdirSync(new URL("../src/phone/", import.meta.url)).filter((name) => name.endsWith(".tsx")).map((name) => `phone/${name}`);
  // Shared with the desktop, and opened from phone screens.
  for (const name of [...phone, "AssistantCreationDialog.tsx", "WorkspaceTasksScreen.tsx"]) {
    const text = source(name);
    if (/role="(alert)?dialog"|<dialog\b/.test(text)) assert.match(text, /useBackLayer\(/, `${name} opens a dialog Back can't close`);
  }
});

test("Android manifest scopes pairing intent filter strictly to scheme resource and host pair", () => {
  const manifest = fs.readFileSync(new URL("../android/app/src/main/AndroidManifest.xml", import.meta.url), "utf8");
  const strings = fs.readFileSync(new URL("../android/app/src/main/res/values/strings.xml", import.meta.url), "utf8");
  assert.match(manifest, /android:launchMode="singleTask"/);
  assert.match(manifest, /android:name="android\.intent\.action\.VIEW"/);
  assert.match(manifest, /android:name="android\.intent\.category\.DEFAULT"/);
  assert.match(manifest, /android:name="android\.intent\.category\.BROWSABLE"/);
  assert.match(manifest, /android:scheme="@string\/pair_url_scheme"/);
  assert.match(manifest, /android:host="pair"/);
  assert.match(strings, /<string name="pair_url_scheme">apexdeck<\/string>/);
});

test("main.tsx skips iOS accessory bar and manual height subtraction on Android", () => {
  const main = fs.readFileSync(new URL("../src/phone/main.tsx", import.meta.url), "utf8");
  assert.match(main, /if \(layoutMode === "ios-manual"\)/);
  assert.match(main, /else if \(layoutMode === "android-resize"\)/);
  const iosSection = main.slice(main.indexOf('if (layoutMode === "ios-manual")'), main.indexOf('else if (layoutMode === "android-resize")'));
  const androidSection = main.slice(main.indexOf('else if (layoutMode === "android-resize")'), main.indexOf("} else if (view)"));
  assert.match(iosSection, /setAccessoryBarVisible/);
  assert.match(iosSection, /window\.innerHeight - keyboard/);
  assert.doesNotMatch(androidSection, /setAccessoryBarVisible\s*\(/);
  assert.doesNotMatch(androidSection, /innerHeight - keyboard/);
  assert.match(androidSection, /pagehide/);
});

test("ApexScannerPlugin handles concurrency, back button, null images, and destroy cleanup", () => {
  const scanner = fs.readFileSync(new URL("../android/app/src/main/java/dev/apexdeck/phone/ApexScannerPlugin.java", import.meta.url), "utf8");
  assert.match(scanner, /if \(activeCall != null\)\s*\{\s*call\.reject\("busy"\);\s*return;\s*\}/);
  assert.match(scanner, /getOnBackPressedDispatcher\(\)\.addCallback\(activity, back\)/);
  assert.match(scanner, /activeBack\.remove\(\)/);
  assert.match(scanner, /if \(call == null \|\| activeCall != call\) return;/);
  assert.match(scanner, /@OptIn\(markerClass = ExperimentalGetImage\.class\)/);
  assert.match(scanner, /FEATURE_CAMERA_ANY/);
  assert.match(scanner, /if \(mediaImage == null\)/);
  assert.match(scanner, /activeScanner\.close\(\)/);
  assert.doesNotMatch(scanner, /KEYCODE_BACK/);
  assert.match(scanner, /protected void handleOnDestroy\(\)/);
  assert.doesNotMatch(scanner, /if \(answered\.getAndSet\(false\)\)/);
});
