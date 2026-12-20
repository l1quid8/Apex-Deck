import { execFileSync } from "node:child_process";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { setTimeout as sleep } from "node:timers/promises";

function run(file, args) {
  try {
    return execFileSync(file, args, {
      encoding: "utf8", windowsHide: true, timeout: 30000, stdio: ["ignore", "pipe", "pipe"],
    });
  } catch {
    return "";
  }
}

export async function smoke(apk, {
  sdk = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT,
  execute = run, wait = sleep,
} = {}) {
  if (!sdk) throw new Error("Set ANDROID_HOME to the Android SDK directory.");
  const exe = process.platform === "win32" ? ".exe" : "";
  const aapt = join(sdk, "build-tools", "35.0.0", "aapt2" + exe);
  const file = resolve(apk);
  const info = execute(aapt, ["dump", "badging", file]);
  const pkg = info.match(/^package: name='([a-zA-Z][\w.]*)'/m)?.[1];
  const activity = info.match(/^launchable-activity: name='([\w.]+)'/m)?.[1];
  if (!pkg || !activity || !/^application-debuggable\s*$/m.test(info)) {
    throw new Error("Expected a launchable debug APK. Check the file and Build Tools 35.0.0.");
  }

  const adb = (...args) => execute(join(sdk, "platform-tools", "adb" + exe), args);
  const emulators = adb("devices", "-l").split(/\r?\n/).filter(line => /^emulator-\d+\s/.test(line));
  const transport = emulators[0]?.match(/^emulator-\d+\s+device\s+.*\btransport_id:(\d+)\b/)?.[1];
  if (emulators.length !== 1 || !transport) throw new Error("Start exactly one Android emulator and wait for ADB.");
  // A transport ID stops working if this emulator disconnects, even if its port is reused.
  const device = (...args) => adb("-t", transport, ...args);
  const shell = (...args) => device("shell", ...args);
  if (shell("getprop", "ro.kernel.qemu").trim() !== "1" ||
      shell("getprop", "sys.boot_completed").trim() !== "1") {
    throw new Error("Expected a fully booted Android emulator.");
  }
  if (!/^Success\s*$/m.test(device("install", "-r", file))) {
    throw new Error("APK installation failed. Check signing key, version and emulator ABI.");
  }
  const launch = shell("am", "start", "-W", "-S", "-a", "android.intent.action.MAIN",
    "-c", "android.intent.category.LAUNCHER", "-n", pkg + "/" + activity);
  if (!/^Status: ok\s*$/m.test(launch)) throw new Error("Android could not launch the app.");
  for (let i = 0; i < 3; i++) {
    await wait(1000);
    const top = shell("dumpsys", "activity", "activities")
      .match(/^\s*(?:topResumedActivity|mResumedActivity)[:=]\s*ActivityRecord\{[^\r\n]*?\s([\w.]+)\//m);
    if (!top) throw new Error("ADB did not report a resumed activity. Check emulator status and retry.");
    if (top[1] !== pkg && ["com.google.android.permissioncontroller", "com.android.permissioncontroller"].includes(top[1])) {
      throw new Error("Android permission prompt blocked startup. Respond in the emulator and retry.");
    }
    if (top[1] !== pkg) throw new Error("App did not stay in the foreground. Check for a crash or blocking dialog.");
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (process.argv.length !== 3) {
    console.error("Usage: node scripts/android-smoke.mjs <debug.apk>");
    process.exitCode = 2;
  } else {
    try {
      await smoke(process.argv[2]);
      console.log("PASS  Debug APK installed, launched and foregrounded at all three checks.");
    } catch (error) {
      console.error("FAIL  " + error.message);
      process.exitCode = 1;
    }
  }
}
