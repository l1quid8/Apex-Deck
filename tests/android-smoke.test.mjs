import assert from "node:assert/strict";
import test from "node:test";
import { smoke } from "../scripts/android-smoke.mjs";

function fixture(overrides = {}) {
  const calls = [];
  const opts = {
    sdk: "sdk",
    wait: async () => {},
    execute(_, args) {
      const command = args.join(" ");
      calls.push(command);
      if (args[0] === "dump") return overrides.info ??
        "package: name='app.test'\napplication-debuggable\nlaunchable-activity: name='app.test.Main'";
      if (args[0] === "devices") return overrides.devices ??
        "physical device transport_id:2\r\nemulator-5554 device product:sdk transport_id:3\r\n";
      assert.deepEqual(args.slice(0, 2), ["-t", "3"]);
      if (command.includes("getprop")) return overrides.prop ?? "1";
      if (args[2] === "install") return overrides.install ?? "Success\n";
      if (args[3] === "am") return overrides.launch ?? "Status: ok\n";
      assert.equal(args[3], "dumpsys");
      const pkg = overrides.apps?.shift() ?? "app.test";
      return "  topResumedActivity=ActivityRecord{abc u0 " + pkg + "/.Main t13}";
    },
  };
  return { calls, result: smoke("test debug.apk", opts) };
}

test("pins install, launch and all foreground checks to the emulator", async () => {
  const { result, calls } = fixture();
  await result;
  assert.ok(calls.some(call => call.endsWith("-n app.test/app.test.Main")));
  assert.equal(calls.filter(call => call.includes("dumpsys")).length, 3);
});

test("rejects invalid APKs and ambiguous or unready devices before install", async () => {
  for (const overrides of [
    { info: "package: name='app.test'\nlaunchable-activity: name='app.test.Main'" },
    { devices: "physical device transport_id:2" },
    { devices: "emulator-5554 device transport_id:3\nemulator-5556 offline transport_id:4" },
    { prop: "0" },
  ]) {
    const { calls, result } = fixture(overrides);
    await assert.rejects(result, /debug APK|emulator/);
    assert.ok(!calls.some(call => call.includes("install")));
  }
});

test("reports failed installs, launch timeouts and early exits", async () => {
  await assert.rejects(fixture({ install: "Failure" }).result, /installation failed/);
  await assert.rejects(fixture({ launch: "Status: timeout" }).result, /could not launch/);
  await assert.rejects(fixture({ apps: ["com.google.android.permissioncontroller"] }).result, /permission prompt/);
  await assert.rejects(fixture({ apps: ["app.test", "app.test.extra"] }).result, /foreground/);
});
