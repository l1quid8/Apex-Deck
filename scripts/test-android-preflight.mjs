import assert from "node:assert/strict";
import { join } from "node:path";
import test from "node:test";
import { checkAndroid } from "./android-preflight.mjs";

const base = {
  env: { ANDROID_HOME: "sdk", JAVA_HOME: "jdk" },
  platform: "win32",
  exists: () => true,
  run(file) {
    assert.equal(file, join("jdk", "bin", "javac.exe"));
    return "javac 21.0.1";
  },
};

test("the base check needs neither a device nor the native toolchain", () => {
  assert.equal(checkAndroid(base).ok, true);
  const missing = checkAndroid({ env: {}, exists: () => false, run: () => null, device: true });
  assert.equal(missing.checks.length, 5);
  assert.ok(missing.checks.every(c => !c.ok && c.fix));
  assert.equal(checkAndroid({ ...base, run: () => "javac 17" }).ok, false);
});

test("device checks count states without printing identifiers", () => {
  const report = output => checkAndroid({
    ...base, device: true,
    run: file => file === join("sdk", "platform-tools", "adb.exe") ? output : base.run(file),
  });
  const idle = "List of devices attached\r\nserial1\tunauthorized\r\nserial2\toffline\r\n";
  assert.equal(report(idle).ok, false);
  const mixed = report(idle + "serial3\tdevice\r\n");
  assert.equal(mixed.ok, true);
  assert.match(mixed.checks.at(-1).name, /ready 1, unauthorized 1, offline 1/);
  assert.doesNotMatch(JSON.stringify(mixed), /serial/);
});

test("native builds require the NDK, cargo-ndk and both Rust targets", () => {
  const native = {
    ...base, native: true, list: () => ["29"],
    run: file => file === "rustup" ? "aarch64-linux-android\nx86_64-linux-android\n"
      : file === "cargo" ? "cargo-ndk 4" : base.run(file),
  };
  assert.equal(checkAndroid(native).ok, true);
  const partial = checkAndroid({
    ...native, list: () => [],
    run: file => file === "rustup" ? "aarch64-linux-android" : file === "cargo" ? null : base.run(file),
  });
  assert.deepEqual(partial.checks.filter(c => !c.ok).map(c => c.name),
    ["Android NDK", "cargo-ndk", "x86_64-linux-android"]);
});
