import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const MAX_BUFFER = 64 * 1024 * 1024;
const DEFAULT_PACKAGE = "dev.apexdeck.phone";
const DEFAULT_MIN_SDK = 26;
const DEFAULT_ABIS = ["arm64-v8a", "x86_64"];
const DEFAULT_WEB_ENTRY = "assets/public/index.html";
const DEFAULT_PLUGINS_JSON = "assets/capacitor.plugins.json";
const clean = text => text.replace(/\/\*[\s\S]*?\*\/|^\s*\/\/.*$/gm, "");

function runText(file, args) {
  try {
    return execFileSync(file, args, {
      encoding: "utf8",
      maxBuffer: MAX_BUFFER,
      windowsHide: true,
      timeout: 30000,
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch {
    return "";
  }
}

function runBuffer(file, args) {
  try {
    return execFileSync(file, args, {
      encoding: "buffer",
      maxBuffer: MAX_BUFFER,
      windowsHide: true,
      timeout: 30000,
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch {
    return null;
  }
}

export function loadExpectedCapacitorPlugins(root = process.cwd()) {
  const { dependencies, devDependencies } = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));
  return Object.keys({ ...dependencies, ...devDependencies })
    .filter(pkg => {
      try {
        return Boolean(JSON.parse(readFileSync(join(root, "node_modules", pkg, "package.json"), "utf8")).capacitor?.ios);
      } catch {
        return false;
      }
    })
    .sort();
}

export function loadExpectedLocalPluginDescriptors(root = process.cwd()) {
  const inventory = JSON.parse(readFileSync(join(root, "docs", "android-plugins.json"), "utf8"));
  const expectedNames = Object.entries(inventory)
    .filter(([, entry]) => !entry.exception)
    .map(([name]) => name)
    .sort();

  const javaDir = join(root, "android", "app", "src", "main", "java");
  const found = new Map();
  for (const file of readdirSync(javaDir, { recursive: true })) {
    if (!file.endsWith(".java")) continue;
    const source = clean(readFileSync(join(javaDir, file), "utf8"));
    const pkg = source.match(/^\s*package\s+([\w.]+)\s*;/m)?.[1];
    for (const block of source.split(/@CapacitorPlugin\s*\(/).slice(1)) {
      const name = block.match(/\bname\s*=\s*"(\w+)"/)?.[1];
      const cls = block.match(/\bclass\s+(\w+)/)?.[1];
      if (pkg && name && cls) {
        found.set(name, `L${pkg.replaceAll(".", "/")}/${cls};`);
      }
    }
  }

  return expectedNames.map(name => {
    const descriptor = found.get(name);
    if (!descriptor) throw new Error(`Missing Android Java class for inventory plugin ${name}.`);
    return { name, descriptor };
  });
}

// Verifies packaged contents of an un-obfuscated debug APK (minifyEnabled false).
// Dex scanning checks class presence only; MainActivity registration is enforced
// by tests/android-parity.test.mjs.
export function verifyApk(apk, {
  sdk = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT,
  packageName = DEFAULT_PACKAGE,
  minSdk = DEFAULT_MIN_SDK,
  abis = DEFAULT_ABIS,
  webEntry = DEFAULT_WEB_ENTRY,
  expectedCapacitorPlugins,
  expectedLocalPlugins,
  root = process.cwd(),
  execute = runText,
  executeBuffer = runBuffer,
} = {}) {
  const checks = [];
  const check = (name, ok, detail) => checks.push({ name, ok, ...(ok || !detail ? {} : { detail }) });

  if (!sdk) throw new Error("Set ANDROID_HOME to the Android SDK directory.");
  const exe = process.platform === "win32" ? ".exe" : "";
  const aapt = join(sdk, "build-tools", "35.0.0", "aapt2" + exe);
  const file = resolve(apk);

  const info = execute(aapt, ["dump", "badging", file]);
  const pkg = info.match(/^package: name='([a-zA-Z][\w.]*)'/m)?.[1];
  const activity = info.match(/^launchable-activity: name='([\w.]+)'/m)?.[1];
  const debuggable = /^application-debuggable\s*$/m.test(info);
  const sdkVersion = Number(info.match(/^(?:minSdkVersion|sdkVersion):'(\d+)'/m)?.[1]);

  check(`Package ${packageName}`, pkg === packageName, pkg ? `Found ${pkg}.` : "Package name missing.");
  check("Debuggable flag", debuggable, "Expected application-debuggable in APK badging.");
  check("Launchable activity", Boolean(activity), "Expected a launchable-activity in APK badging.");
  check(`Minimum SDK >= ${minSdk}`, Number.isInteger(sdkVersion) && sdkVersion >= minSdk,
    Number.isInteger(sdkVersion) ? `Found API ${sdkVersion}.` : "minSdkVersion missing.");

  const entries = execute("unzip", ["-Z1", file])
    .split(/\r?\n/)
    .map(line => line.trim())
    .filter(Boolean);
  const entrySet = new Set(entries);

  check(`Web entry ${webEntry}`, entrySet.has(webEntry), `Missing ${webEntry} in APK.`);
  for (const abi of abis) {
    const lib = `lib/${abi}/libapex_remote.so`;
    check(`Native library ${lib}`, entrySet.has(lib), `Missing ${lib} in APK.`);
  }
  check(`Plugin manifest ${DEFAULT_PLUGINS_JSON}`, entrySet.has(DEFAULT_PLUGINS_JSON),
    `Missing ${DEFAULT_PLUGINS_JSON} in APK.`);

  const wantedCapacitor = (expectedCapacitorPlugins ?? loadExpectedCapacitorPlugins(root)).slice().sort();
  if (entrySet.has(DEFAULT_PLUGINS_JSON)) {
    const raw = execute("unzip", ["-p", file, DEFAULT_PLUGINS_JSON]);
    let parsed = null;
    try {
      parsed = JSON.parse(raw);
    } catch {
      parsed = null;
    }
    if (!Array.isArray(parsed) || parsed.some(item => !item || typeof item.pkg !== "string" || typeof item.classpath !== "string")) {
      check("Packaged Capacitor plugins", false, `Invalid ${DEFAULT_PLUGINS_JSON} payload.`);
    } else {
      const actual = parsed.map(item => item.pkg).sort();
      const missing = wantedCapacitor.filter(name => !actual.includes(name));
      const extra = actual.filter(name => !wantedCapacitor.includes(name));
      const ok = missing.length === 0 && extra.length === 0;
      const parts = [];
      if (missing.length) parts.push(`missing: ${missing.join(", ")}`);
      if (extra.length) parts.push(`extra: ${extra.join(", ")}`);
      check("Packaged Capacitor plugins", ok, parts.join("; "));
    }
  } else {
    check("Packaged Capacitor plugins", false, `Missing ${DEFAULT_PLUGINS_JSON} in APK.`);
  }

  const dexFiles = entries.filter(name => /^classes\d*\.dex$/.test(name));
  check("DEX bytecode present", dexFiles.length > 0, "No classes*.dex entries found in APK.");

  const wantedLocal = expectedLocalPlugins ?? loadExpectedLocalPluginDescriptors(root);
  if (dexFiles.length > 0) {
    const dexBuffers = dexFiles.map(name => executeBuffer("unzip", ["-p", file, name]));
    const unreadable = dexBuffers.some(buf => !Buffer.isBuffer(buf) || buf.length === 0);
    if (unreadable) {
      check("Packaged local plugins", false, "Failed to read one or more classes*.dex entries.");
    } else {
      for (const { name, descriptor } of wantedLocal) {
        const needle = Buffer.from(descriptor, "ascii");
        const present = dexBuffers.some(buf => buf.includes(needle));
        check(`Local plugin ${name}`, present, `Class descriptor ${descriptor} not found in classes*.dex.`);
      }
    }
  } else {
    check("Packaged local plugins", false, "Skipped because no classes*.dex entries were found.");
  }

  return { ok: checks.every(c => c.ok), checks };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  const json = args.includes("--json");
  const positional = args.filter(arg => arg !== "--json");
  if (positional.length !== 1 || args.some(arg => arg.startsWith("--") && arg !== "--json")) {
    console.error("Usage: node scripts/android-verify-apk.mjs <debug.apk> [--json]");
    process.exitCode = 2;
  } else {
    try {
      const report = verifyApk(positional[0]);
      if (json) console.log(JSON.stringify(report));
      else for (const { name, ok, detail } of report.checks) console.log(ok ? `OK  ${name}` : `FAIL  ${name} - ${detail}`);
      if (!report.ok) process.exitCode = 1;
    } catch (error) {
      console.error("FAIL  " + error.message);
      process.exitCode = 1;
    }
  }
}
