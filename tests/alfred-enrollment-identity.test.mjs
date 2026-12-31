// Source checks for native boundaries. Device locking, OS key stores and
// lifecycle transitions still require actual phone testing before activation.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import test from "node:test";

const ios = "iphone/ApexRemote/Sources/ApexRemote";
const android = "android/app/src/main/java/dev/apexdeck/phone";
const read = path => readFileSync(path, "utf8");
const swift = read(`${ios}/AlfredEnrollmentIdentity.swift`);
const java = read(`${android}/AlfredEnrollmentIdentity.java`);

test("enrollment has no caller, bridge, general signer or endpoint key", () => {
  for (const dir of [ios, "iphone/App/App", android]) {
    for (const file of readdirSync(dir).filter(f => /\.(java|swift)$/.test(f))) {
      if (!file.startsWith("AlfredEnrollmentIdentity.")) {
        assert.doesNotMatch(read(`${dir}/${file}`), /\bAlfredEnrollmentIdentity\b/, file);
      }
    }
  }
  assert.doesNotMatch(swift + java, /@PluginMethod|@JavascriptInterface|CAPPluginMethod|@objc|\b(?:sign|signature)\(|remote\.identity|endpoint-key|\bIdentityKey\b/);
});

test("iPhone requires the installed, active, unlocked app and a matching device-only identity", () => {
  assert.match(swift, /serverURL == bridge\.config\.localURL/);
  assert.match(swift, /appLocation\.standardizedFileURL == bundled\.standardizedFileURL/);
  assert.match(swift, /\.foregroundActive[\s\S]+isProtectedDataAvailable, appUnlocked\(\)/);
  assert.match(swift, /kSecAttrAccessibleWhenUnlockedThisDeviceOnly/);
  assert.match(swift, /isExcludedFromBackup = true[\s\S]+\.withoutOverwriting[\s\S]+SecItemAdd/);
  const load = swift.slice(swift.indexOf("static func publicKey"), swift.indexOf("private static func query"));
  assert.match(load, /requireAccess\([\s\S]+SecItemCopyMatching[\s\S]+publicKey\.rawRepresentation == pin[\s\S]+requireAccess\(/);
  assert.doesNotMatch(load, /\bcreate\(|SecItemAdd|SecItemUpdate|SecItemDelete/);
});

test("Android requires a resumed, unlocked, bundled app and never recreates on a read", () => {
  assert.match(java, /Lifecycle\.State\.RESUMED[\s\S]+isDeviceLocked\(\)[\s\S]+getServerUrl\(\) != null/);
  assert.match(java, /DEFAULT_WEB_ASSET_DIR\.equals\(bridge\.getServerBasePath\(\)\)/);
  assert.match(java, /getNoBackupFilesDir\(\)/);
  assert.match(java, /store\.containsAlias\(ALIAS\)[\s\S]+CREATE_NEW[\s\S]+setUnlockedDeviceRequired\(true\)/);
  const load = java.slice(java.indexOf("static byte[] publicKey"), java.indexOf("static byte[] newRecord"));
  assert.match(load, /requireAccess\([\s\S]+getKey\(ALIAS, null\)[\s\S]+recordPublicKey\([\s\S]+requireAccess\(/);
  assert.doesNotMatch(load, /\bcreate\(|generateKey\(|deleteEntry\(|newRecord\(/);
});
