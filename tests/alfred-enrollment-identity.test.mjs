// Source checks for native boundaries. Device locking, OS key stores and
// lifecycle transitions still require actual phone testing before activation.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import test from "node:test";
import { hostChannelConfig } from "../src/phone/sshScripts.ts";

const ios = "iphone/ApexRemote/Sources/ApexRemote";
const android = "android/app/src/main/java/dev/apexdeck/phone";
const read = path => readFileSync(path, "utf8");
const swift = read(`${ios}/AlfredEnrollmentIdentity.swift`);
const session = read(`${ios}/AlfredHomeSignIn.swift`);
const exchange = read(`${ios}/AlfredHomeExchange.swift`);
const java = read(`${android}/AlfredEnrollmentIdentity.java`);

test("only private native home verification may use the enrollment key", () => {
  for (const dir of [ios, "iphone/App/App", android]) {
    for (const file of readdirSync(dir).filter(f => /\.(java|swift)$/.test(f))) {
      if (!file.startsWith("AlfredEnrollmentIdentity.") && !(dir === ios && file === "AlfredHomeSignIn.swift")) {
        assert.doesNotMatch(read(`${dir}/${file}`), /\b(?:AlfredEnrollmentIdentity|AlfredHomeSignIn)\b/, file);
      }
    }
  }
  assert.doesNotMatch(swift + java + session + exchange, /@PluginMethod|@JavascriptInterface|CAPPluginMethod|@objc|remote\.identity|endpoint-key|\bIdentityKey\b/);
  assert.doesNotMatch(java + session + exchange, /\b(?:sign|signature)\(/);
  assert.equal(swift.match(/\b(?:sign|signature)\(/g)?.length, 1);
  assert.match(swift, /approveHome\(_ approval: AlfredHomeSignIn\.Approval[\s\S]+approval\.consume\(\)[\s\S]+intent\.decision\(\)[\s\S]+key\.signature\(for: bytes\)[\s\S]+SecItemAdd/);
});

test("iPhone home sign-in uses only the selected VPS binary for the pinned channel", () => {
  assert.match(session, /installation: AlfredHomeExchange\.Installation/);
  assert.match(session, /withExec\(pins\.command\(for: installation\)\)/);
  assert.equal(session.match(/\.withExec\(/g)?.length, 1);
  const commands = [...exchange.matchAll(/return #?"(exec .+?)"#?$/gm)].map(match => match[1]);
  const expected = ["stable", "nightly"].flatMap(channel => {
    const { systemBin, userBin } = hostChannelConfig(channel);
    return [`exec ${systemBin} alfred-home-ssh-v1`, `exec "${userBin}" alfred-home-ssh-v1`];
  });
  assert.deepEqual(commands.sort(), expected.sort());
});

test("iPhone server authorization belongs to a fresh private SSH stream and a native press", () => {
  assert.match(session, /HostKeyCheck\(known: pins\.fingerprint\)[\s\S]+hostKeyValidator: \.custom\(check\), reconnect: \.never/);
  assert.doesNotMatch(session, /CAPPluginCall|connections\.|SavedSignIn|call\.get/);
  assert.match(session, /withExec\([\s\S]+defer \{ if !completed \{ self\.close\(\) \} \}[\s\S]+for try await piece[\s\S]+case \.accepted = self\.phase[\s\S]+completed = true/);
  assert.match(session, /phase = \.closed[\s\S]+authorization\?\.cancel\(\)[\s\S]+alert\?\.dismiss[\s\S]+auth\?\.invalidate/);
  assert.match(session, /trust\.isEnabled = false[\s\S]+present\(sheet[\s\S]+trust\.isEnabled = true/);
  assert.match(session, /evaluatePolicy\(\.deviceOwnerAuthenticationWithBiometrics[\s\S]+\.approveHome\([\s\S]+requireLive\(\)[\s\S]+output\.write/);
  assert.match(session, /let result = try exchange\.accept\(line, expected: expected\)[\s\S]+\.confirmHome\(result,[\s\S]+try requireLive\(\)[\s\S]+phase = \.accepted\(receipt\)/);
});

test("iPhone upgrades only the matching pending home and rechecks the receipt after saving", () => {
  assert.match(session, /\.savedHome\(pins,[^\n]+\?\.expected[\s\S]+recovering: saved != nil/);
  assert.match(session, /guard case \.accepted\(let receipt\) = session\.phase[\s\S]+return receipt/);
  const home = swift.slice(swift.indexOf("static func savedHome"), swift.indexOf("static func approveHome"));
  assert.match(home, /pins\.domain == domain, key == Data\(pins\.roots\.phone\)[\s\S]+SecItemCopyMatching[\s\S]+Saved\(reading: bytes, pins: pins\)/);
  assert.match(home, /confirmHome\(_ result: AlfredHomeExchange\.Accepted[\s\S]+try savedHome\(pins,[\s\S]+try saved\.confirming\(result\)/);
  assert.match(home, /query\(service \+ "\.home", Data\(pins\.roots\.phone\)\)[\s\S]+SecItemUpdate[\s\S]+case \.confirmed\(let stored\)\? = try savedHome\(pins,[\s\S]+stored == result\.receipt/);
  assert.doesNotMatch(home, /SecItemDelete|SecItemAdd|\.signature\(/);
  assert.equal(swift.match(/SecItemUpdate\(/g)?.length, 1);
});

test("iPhone requires the installed, active, unlocked app and a matching device-only identity", () => {
  assert.match(swift, /serverURL == bridge\.config\.localURL/);
  assert.match(swift, /appLocation\.standardizedFileURL == bundled\.standardizedFileURL/);
  assert.match(swift, /\.foregroundActive[\s\S]+isProtectedDataAvailable, appUnlocked\(\)/);
  assert.match(swift, /kSecAttrAccessibleWhenUnlockedThisDeviceOnly/);
  assert.match(swift, /isExcludedFromBackup = true[\s\S]+\.withoutOverwriting[\s\S]+SecItemAdd/);
  const load = swift.slice(swift.indexOf("static func publicKey"), swift.indexOf("static func savedHome"));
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
