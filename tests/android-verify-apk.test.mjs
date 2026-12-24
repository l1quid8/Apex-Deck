import assert from "node:assert/strict";
import test from "node:test";
import { verifyApk } from "../scripts/android-verify-apk.mjs";

const defaultBadging = [
  "package: name='dev.apexdeck.phone' versionCode='1' versionName='0.9.24'",
  "minSdkVersion:'26'",
  "targetSdkVersion:'36'",
  "application-debuggable",
  "launchable-activity: name='dev.apexdeck.phone.MainActivity'",
].join("\n");

const defaultEntries = [
  "AndroidManifest.xml",
  "assets/public/index.html",
  "assets/capacitor.plugins.json",
  "lib/arm64-v8a/libapex_remote.so",
  "lib/x86_64/libapex_remote.so",
  "classes.dex",
  "classes2.dex",
];

const defaultPlugins = [
  { pkg: "@capacitor/app", classpath: "com.capacitorjs.plugins.app.AppPlugin" },
  { pkg: "@capacitor/keyboard", classpath: "com.capacitorjs.plugins.keyboard.KeyboardPlugin" },
  { pkg: "@capacitor/push-notifications", classpath: "com.capacitorjs.plugins.pushnotifications.PushNotificationsPlugin" },
];

const localPlugins = [
  { name: "ApexRemote", descriptor: "Ldev/apexdeck/phone/ApexRemotePlugin;" },
  { name: "ApexScanner", descriptor: "Ldev/apexdeck/phone/ApexScannerPlugin;" },
  { name: "ApexSsh", descriptor: "Ldev/apexdeck/phone/ApexSshPlugin;" },
];

function runFixture(overrides = {}) {
  const entries = overrides.entries ?? defaultEntries;
  const badging = overrides.badging ?? defaultBadging;
  const plugins = overrides.plugins ?? JSON.stringify(defaultPlugins);
  const dex = overrides.dex ?? {
    "classes.dex": Buffer.from("header\0Ldev/apexdeck/phone/ApexRemotePlugin;\0"),
    "classes2.dex": Buffer.from("Ldev/apexdeck/phone/ApexScannerPlugin;\0Ldev/apexdeck/phone/ApexSshPlugin;"),
  };
  return verifyApk("app-debug.apk", {
    sdk: "sdk",
    expectedCapacitorPlugins: defaultPlugins.map(p => p.pkg),
    expectedLocalPlugins: localPlugins,
    execute(file, args) {
      if (args[0] === "dump") return badging;
      if (args[0] === "-Z1") return entries.join("\n");
      if (args[0] === "-p" && args[2] === "assets/capacitor.plugins.json") return plugins;
      throw new Error(`Unexpected text call: ${file} ${args.join(" ")}`);
    },
    executeBuffer(file, args) {
      if (args[0] === "-p") return dex[args[2]] ?? null;
      throw new Error(`Unexpected buffer call: ${file} ${args.join(" ")}`);
    },
  });
}

test("accepts a valid dual-ABI debug APK with packaged plugins across multi-dex", () => {
  const report = runFixture();
  assert.equal(report.ok, true);
  assert.ok(report.checks.every(c => c.ok));
});

test("rejects wrong package, missing debug flag, or low minSdk", () => {
  assert.equal(runFixture({ badging: defaultBadging.replace("dev.apexdeck.phone", "other.app") }).ok, false);
  assert.equal(runFixture({ badging: defaultBadging.replace("application-debuggable\n", "") }).ok, false);
  assert.equal(runFixture({ badging: defaultBadging.replace("minSdkVersion:'26'", "minSdkVersion:'24'") }).ok, false);
  assert.equal(runFixture({ badging: defaultBadging.replace("minSdkVersion:'26'", "sdkVersion:'26'") }).ok, true);
  assert.equal(runFixture({ badging: defaultBadging.replace("minSdkVersion:'26'", "sdkVersion:'24'") }).ok, false);
});

test("rejects missing web entry or missing ABI native library", () => {
  assert.equal(runFixture({ entries: defaultEntries.filter(e => e !== "assets/public/index.html") }).ok, false);
  assert.equal(runFixture({ entries: defaultEntries.filter(e => e !== "lib/arm64-v8a/libapex_remote.so") }).ok, false);
  assert.equal(runFixture({ entries: defaultEntries.filter(e => e !== "lib/x86_64/libapex_remote.so") }).ok, false);
});

test("rejects missing, extra or malformed capacitor.plugins.json entries", () => {
  const missing = runFixture({ plugins: JSON.stringify(defaultPlugins.slice(0, 2)) });
  assert.equal(missing.ok, false);
  assert.match(missing.checks.find(c => c.name === "Packaged Capacitor plugins").detail, /missing:/);

  const extra = runFixture({
    plugins: JSON.stringify([...defaultPlugins, { pkg: "@capacitor/extra", classpath: "x.ExtraPlugin" }]),
  });
  assert.equal(extra.ok, false);
  assert.match(extra.checks.find(c => c.name === "Packaged Capacitor plugins").detail, /extra:/);

  const malformed = runFixture({ plugins: "{not-json" });
  assert.equal(malformed.ok, false);
});

test("rejects missing local plugin class or unreadable dex", () => {
  const missingPlugin = runFixture({
    dex: {
      "classes.dex": Buffer.from("Ldev/apexdeck/phone/ApexRemotePlugin;"),
      "classes2.dex": Buffer.from("Ldev/apexdeck/phone/ApexScannerPlugin;"),
    },
  });
  assert.equal(missingPlugin.ok, false);
  assert.equal(missingPlugin.checks.find(c => c.name === "Local plugin ApexSsh").ok, false);

  const unreadable = runFixture({ dex: { "classes.dex": Buffer.alloc(0), "classes2.dex": null } });
  assert.equal(unreadable.ok, false);
  assert.equal(unreadable.checks.find(c => c.name === "Packaged local plugins").ok, false);
});
