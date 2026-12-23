import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { pairingDeviceLabel } from "../src/phone/pairing.ts";
import { keyboardLayoutMode, resolveBackAction } from "../src/phone/androidNavigation.ts";

function baseBack(overrides = {}) {
  return {
    keyboardOpen: false,
    pairingOpen: false,
    runnerDiffOpen: false,
    composerOpen: false,
    assistantWorkspaceOpen: false,
    showQuestionSheet: false,
    handoffDetailOpen: false,
    alfredEditorOpen: false,
    subThreadPickOpen: false,
    worktreesOpen: false,
    agentSheetOpen: false,
    botSheetOpen: false,
    botPanelOpen: false,
    browseOpen: false,
    chatSheetOpen: false,
    menuOpen: false,
    sheetOpen: false,
    skillsOpen: false,
    askOpen: false,
    inChat: false,
    tab: "threads",
    terminalViewing: false,
    financePage: "home",
    hasSelectedMachine: false,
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
  assert.equal(resolveBackAction(baseBack({ keyboardOpen: true, pairingOpen: true, sheetOpen: true, inChat: true })), "dismiss-keyboard");
  assert.equal(resolveBackAction(baseBack({ pairingOpen: true, sheetOpen: true, inChat: true })), "cancel-pairing");
  assert.equal(resolveBackAction(baseBack({ runnerDiffOpen: true, composerOpen: true })), "close-runner-diff");
  assert.equal(resolveBackAction(baseBack({ composerOpen: true, sheetOpen: true })), "close-composer");
  assert.equal(resolveBackAction(baseBack({ assistantWorkspaceOpen: true, sheetOpen: true })), "close-assistant-workspace");
  assert.equal(resolveBackAction(baseBack({ showQuestionSheet: true, sheetOpen: true })), "close-question-sheet");
  assert.equal(resolveBackAction(baseBack({ handoffDetailOpen: true, sheetOpen: true })), "close-handoff-detail");
  assert.equal(resolveBackAction(baseBack({ alfredEditorOpen: true, sheetOpen: true })), "close-alfred-editor");
  assert.equal(resolveBackAction(baseBack({ subThreadPickOpen: true, sheetOpen: true })), "close-sub-thread-pick");
  assert.equal(resolveBackAction(baseBack({ worktreesOpen: true, sheetOpen: true })), "close-worktrees");
  assert.equal(resolveBackAction(baseBack({ agentSheetOpen: true, sheetOpen: true })), "close-agent-sheet");
  assert.equal(resolveBackAction(baseBack({ botSheetOpen: true, sheetOpen: true })), "close-bot-sheet");
  assert.equal(resolveBackAction(baseBack({ botPanelOpen: true, sheetOpen: true })), "close-bot-panel");
  assert.equal(resolveBackAction(baseBack({ browseOpen: true, sheetOpen: true })), "close-browse");
  assert.equal(resolveBackAction(baseBack({ chatSheetOpen: true, sheetOpen: true })), "close-chat-sheet");
  assert.equal(resolveBackAction(baseBack({ menuOpen: true, sheetOpen: true })), "close-menu");
  assert.equal(resolveBackAction(baseBack({ sheetOpen: true, skillsOpen: true })), "close-sheet");
  assert.equal(resolveBackAction(baseBack({ skillsOpen: true, askOpen: true })), "close-skills");
  assert.equal(resolveBackAction(baseBack({ askOpen: true, inChat: true })), "cancel-ask");
  assert.equal(resolveBackAction(baseBack({ inChat: true })), "close-chat");

  assert.equal(resolveBackAction(baseBack({ tab: "app-permissions" })), "tab-computer");
  assert.equal(resolveBackAction(baseBack({ tab: "computer", hasSelectedMachine: true })), "tab-machine-or-machines");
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
  assert.match(scanner, /KeyEvent\.KEYCODE_BACK/);
  assert.match(scanner, /FEATURE_CAMERA_ANY/);
  assert.match(scanner, /if \(mediaImage == null\)/);
  assert.match(scanner, /activeScanner\.close\(\)/);
  assert.match(scanner, /protected void handleOnDestroy\(\)/);
  assert.doesNotMatch(scanner, /if \(answered\.getAndSet\(false\)\)/);
});
