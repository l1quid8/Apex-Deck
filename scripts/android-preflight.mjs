import { execFileSync } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

function probe(file, args) {
  try {
    return execFileSync(file, args, {
      encoding: "utf8", timeout: 10000, windowsHide: true, stdio: ["ignore", "pipe", "pipe"],
    });
  } catch {
    // Never forward environment values, device identifiers or subprocess diagnostics.
    return null;
  }
}

function defaultSdk(env, platform, home) {
  if (platform === "win32") return join(env.LOCALAPPDATA || join(home, "AppData", "Local"), "Android", "Sdk");
  if (platform === "darwin") return join(home, "Library", "Android", "sdk");
  return join(home, "Android", "Sdk");
}

// Match Capacitor 8's Android template and AGP 8.13's default build tools.
export function checkAndroid({
  env = process.env, platform = process.platform, home = homedir(),
  exists = existsSync, list = readdirSync, run = probe, device = false, native = false,
} = {}) {
  const checks = [];
  function check(name, ok, fix) {
    checks.push({ name, ok, ...(ok ? {} : { fix }) });
  }
  const exe = platform === "win32" ? ".exe" : "";
  const sdk = env.ANDROID_HOME || env.ANDROID_SDK_ROOT || defaultSdk(env, platform, home);
  const javac = env.JAVA_HOME ? join(env.JAVA_HOME, "bin", "javac" + exe) : "javac" + exe;
  const major = Number(run(javac, ["-version"])?.match(/^javac (\d+)/m)?.[1]);
  check("Java compiler 21+", major >= 21, "Set JAVA_HOME to a JDK 21 installation.");
  check("Android SDK environment", Boolean(env.ANDROID_HOME || env.ANDROID_SDK_ROOT),
    "Set ANDROID_HOME to the SDK directory for command-line builds.");
  check("Android platform 36", exists(join(sdk, "platforms", "android-36", "android.jar")),
    "Install platforms;android-36 in SDK Manager.");
  check("Android Build Tools 35.0.0",
    ["aapt2", "zipalign"].every(tool => exists(join(sdk, "build-tools", "35.0.0", tool + exe))),
    "Install build-tools;35.0.0 in SDK Manager.");

  if (native) {
    const ndk = env.ANDROID_NDK_HOME || env.ANDROID_NDK_ROOT;
    let roots = [];
    if (ndk) roots.push(ndk);
    else {
      const dir = join(sdk, "ndk");
      if (exists(dir)) {
        try { roots = list(dir).map(version => join(dir, version)); }
        catch { /* Report an unreadable directory as unavailable. */ }
      }
    }
    const host = { win32: "windows", darwin: "darwin", linux: "linux" }[platform];
    check("Android NDK", roots.some(root => exists(join(root, "toolchains", "llvm", "prebuilt",
      host + "-x86_64", "bin", "clang" + exe))), "Install the side-by-side NDK or set ANDROID_NDK_HOME.");
    check("cargo-ndk", run("cargo", ["ndk", "--version"]) !== null, "Run cargo install cargo-ndk --locked.");
    const installed = run("rustup", ["target", "list", "--installed"])?.split(/\s+/) ?? [];
    for (const target of ["aarch64-linux-android", "x86_64-linux-android"]) {
      check(target, installed.includes(target), "Run rustup target add " + target + ".");
    }
  }

  if (device) {
    const adb = join(sdk, "platform-tools", "adb" + exe);
    const output = run(adb, ["devices"]);
    check("ADB", output !== null, "Install platform-tools and verify adb devices works.");
    if (output !== null) {
      const states = output.split(/\r?\n/).map(line => {
        const match = line.match(/^(\S+)\s+(device|offline|unauthorized|authorizing)\s*$/);
        if (match?.[2] !== "device") return match?.[2];
        const boot = run(adb, ["-s", match[1], "shell", "getprop", "sys.boot_completed"]);
        return boot?.trim() === "1" ? "ready" : "pending";
      });
      const count = state => states.filter(value => value === state).length;
      const ready = count("ready");
      const pending = count("pending") + count("authorizing");
      check(`Devices (ready ${ready}, unauthorized ${count("unauthorized")}, offline ${count("offline")}, pending ${pending})`,
        ready > 0, "Start an emulator or connect a phone, approve USB debugging and retry after Android finishes booting.");
    }
  }
  return { ok: checks.every(check => check.ok), checks };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  if (args.some(arg => !["--device", "--native", "--json"].includes(arg))) {
    console.error("Usage: node scripts/android-preflight.mjs [--device] [--native] [--json]");
    process.exitCode = 2;
  } else {
    const report = checkAndroid({ device: args.includes("--device"), native: args.includes("--native") });
    if (args.includes("--json")) console.log(JSON.stringify(report));
    else for (const { name, ok, fix } of report.checks) console.log(ok ? `OK  ${name}` : `FAIL  ${name} - ${fix}`);
    if (!report.ok) process.exitCode = 1;
  }
}
