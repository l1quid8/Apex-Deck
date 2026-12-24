// Structural guard for the Capacitor declarations used in this repo. Device
// behavior, permissions and lifecycle still need the Android journey tests.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { basename, join } from "node:path";
import test from "node:test";
import { loadExpectedLocalPluginDescriptors } from "../scripts/android-verify-apk.mjs";

const read = path => readFileSync(path, "utf8");
const inventory = JSON.parse(read("docs/android-plugins.json"));
const sources = (dir, suffix) => readdirSync(dir, { recursive: true })
  .filter(file => file.endsWith(suffix))
  .map(file => [basename(file), read(join(dir, file))]);
const matches = (text, pattern) => Array.from(text.matchAll(pattern), m => m[1]).sort();
const clean = text => text.replace(/\/\*[\s\S]*?\*\/|^\s*\/\/.*$/gm, "");

function swiftPlugins(file, source) {
  const plugins = [];
  for (const block of clean(source).split(/\bclass\s+(?=\w+\s*:[^{]*\bCAPBridgedPlugin\b)/).slice(1)) {
    const native = block.match(/^\w+/)[0];
    const name = block.match(/\bjsName\s*=\s*"(\w+)"/)?.[1];
    const list = block.match(/\bpluginMethods\s*:\s*\[CAPPluginMethod\]\s*=\s*\[([^\]]*)\](\.map)?/);
    assert.ok(name && list, file + ": unsupported plugin declaration in " + native);
    // GeneratedCards maps a string array, the other plugins use literals.
    const method = list[2] ? /"(\w+)"/g : /CAPPluginMethod\s*\(\s*name:\s*"(\w+)"[^)]*\)/g;
    const methods = matches(list[1], method);
    assert.equal(list[1].replace(method, "").replace(/[\s,]/g, ""), "", name + ": unknown method format");
    plugins.push({ name, native, file, methods });
  }
  return plugins;
}

function androidPlugins(source) {
  const plugins = [];
  for (const block of clean(source).split(/@CapacitorPlugin\s*\(/).slice(1)) {
    const name = block.match(/\bname\s*=\s*"(\w+)"/)?.[1];
    const native = block.match(/\bclass\s+(\w+)/)?.[1];
    assert.ok(name && native, "Unknown Android plugin declaration");
    const methods = matches(block, /@PluginMethod\s+public\s+void\s+(\w+)\s*\(/g);
    plugins.push({ name, native, methods });
  }
  return plugins;
}

function checkLocal(ios, android, spec) {
  const swift = ios.flatMap(([file, source]) => swiftPlugins(file, source));
  const java = android.flatMap(([, source]) => androidPlugins(source));
  const registration = files => files.map(([, source]) => clean(source)).join("\n");
  assert.deepEqual(matches(registration(ios), /registerPluginInstance\s*\(\s*(\w+)/g),
    swift.map(p => p.native).sort(), "Check iPhone plugin registrations");
  assert.deepEqual(matches(registration(android), /registerPlugin\s*\(\s*(\w+)\.class/g),
    java.map(p => p.native).sort(), "Check Android plugin registrations");
  assert.deepEqual(swift.map(p => p.name).sort(), Object.keys(spec).sort(), "Update docs/android-plugins.json");
  for (const { name, file, methods } of swift) {
    const { ios, methods: expected, exception } = spec[name];
    assert.equal(file, ios, name);
    assert.deepEqual(methods, [...expected].sort(), name + ": review changed iPhone methods");
    const peer = java.find(p => p.name === name);
    if (exception) {
      assert.ok(!peer, name + ": remove stale exception and check Android methods");
      for (const key of ["owner", "reason", "fallback"]) assert.ok(exception[key]?.trim(), name + ": missing " + key);
      assert.match(exception.target, /^(0[1-9]|1[0-9]|20)$/, name + ": missing journey");
    } else {
      assert.ok(peer, name + ": missing Android plugin or documented exception");
      assert.deepEqual(peer.methods, methods, name + ": Android method mismatch");
    }
  }
}

test("all app-local iPhone bridges have registered Android peers or scoped exceptions", () => {
  const ios = [...sources("iphone/App/App", ".swift"), ...sources("iphone/ApexRemote/Sources", ".swift")];
  const android = sources("android/app/src/main/java", ".java");
  checkLocal(ios, android, inventory);
  const scene = clean(read("iphone/App/App/SceneDelegate.swift"));
  const release = scene.replace(/#if DEBUG\b[\s\S]*?#endif/g, "");
  assert.doesNotMatch(release, /\bApexDevTrustPlugin\b/);
});

function checkDependencies(plugins, spm, settings, gradle) {
  const manifest = clean(spm);
  const target = manifest.match(/\.target\(\s*name:\s*"CapApp-SPM",\s*dependencies:\s*\[([^\]]*)\]/)?.[1];
  assert.ok(target, "Missing CapApp-SPM target");
  const packages = [...manifest.matchAll(/\.package\(\s*name:\s*"(\w+)",\s*path:\s*"[^"]*node_modules\/([^"]+)"\)/g)];
  assert.deepEqual(packages.map(m => m[2]).sort(), plugins);
  const products = matches(target, /\.product\(\s*name:\s*"(\w+)",\s*package:\s*"\1"\)/g);
  const android = clean(settings);
  assert.deepEqual(matches(android, /node_modules\/([^']+)\/android'/g), plugins);
  const linked = matches(clean(gradle), /implementation\s+project\(\s*':([^']+)'\s*\)/g);
  for (const [, product, pkg] of packages) {
    assert.ok(products.includes(product), "Missing SwiftPM product " + product);
    const project = pkg.replace("@", "").replace("/", "-");
    assert.ok(android.includes("include ':" + project + "'"), "Missing Gradle include " + project);
    assert.ok(linked.includes(project), "Missing Gradle dependency " + project);
  }
}

const spm = read("iphone/App/CapApp-SPM/Package.swift");
const settings = read("android/capacitor.settings.gradle");
const gradle = read("android/app/capacitor.build.gradle");
const supported = ["@capacitor/app", "@capacitor/keyboard", "@capacitor/push-notifications"];

test("a declared package must also be linked in both app targets", () => {
  const missing = spm.replace('.product(name: "CapacitorKeyboard", package: "CapacitorKeyboard")', "");
  assert.throws(() => checkDependencies(supported, missing, settings, gradle), /Missing SwiftPM product CapacitorKeyboard/);
  const commented = gradle.replace("implementation project(':capacitor-keyboard')", "// $&");
  assert.throws(() => checkDependencies(supported, spm, settings, commented), /Missing Gradle dependency capacitor-keyboard/);
});

test("auto-installed Capacitor plugins are present in both native projects", () => {
  const { dependencies, devDependencies } = JSON.parse(read("package.json"));
  const plugins = Object.keys({ ...dependencies, ...devDependencies })
    .filter(pkg => JSON.parse(read("node_modules/" + pkg + "/package.json")).capacitor?.ios).sort();
  assert.deepEqual(plugins, supported,
    "Review native support before adding a Capacitor dependency");
  checkDependencies(plugins, spm, settings, gradle);
  for (const pkg of plugins) {
    const dir = join("node_modules", pkg);
    const swift = sources(join(dir, "ios/Sources"), ".swift").flatMap(args => swiftPlugins(...args));
    for (const [, source] of sources(join(dir, "ios/Sources"), ".m")) {
      const name = clean(source).match(/CAP_PLUGIN\(\w+,\s*"(\w+)"/)?.[1];
      if (name) swift.push({ name, methods: matches(clean(source), /CAP_PLUGIN_METHOD\((\w+),/g) });
    }
    const java = sources(join(dir, "android/src/main/java"), ".java").flatMap(([, source]) => androidPlugins(source));
    assert.equal(swift.length, 1, pkg + ": review plugin declarations");
    const [plugin] = swift;
    assert.deepEqual(java.find(p => p.name === plugin.name)?.methods, plugin.methods, pkg + ": method mismatch");
  }
});

test("an exception covers neither new iPhone methods nor a new bridge", () => {
  const fixture = [["Example.swift", 'class Demo: CAPPlugin, CAPBridgedPlugin { let jsName = "Demo"; let pluginMethods: [CAPPluginMethod] = [] }\nregisterPluginInstance(Demo())']];
  assert.throws(() => checkLocal(fixture, [], {}), /Update docs/);
  const spec = { Demo: { ios: "Example.swift", methods: [], exception: { owner: "Test", reason: "Fixture", fallback: "None", target: "07" } } };
  checkLocal(fixture, [], spec);
  const changed = [["Example.swift", fixture[0][1].replace("= []", '= [CAPPluginMethod(name: "extra", returnType: CAPPluginReturnPromise)]')]];
  assert.throws(() => checkLocal(changed, [], spec), /changed iPhone methods/);
  const android = [["Demo.java", '@CapacitorPlugin(name = "Demo") class Demo {}\nregisterPlugin(Demo.class);']];
  assert.throws(() => checkLocal(fixture, android, spec), /stale exception/);
  delete spec.Demo.exception;
  spec.Demo.methods = ["extra"];
  assert.throws(() => checkLocal(changed, android, spec), /Android method mismatch/);
  assert.throws(() => checkLocal(changed, [["Demo.java", android[0][1].split("\n")[0]]], spec), /Android plugin registrations/);
});

test("APK verifier resolves Java class descriptors for all non-exception inventory plugins", () => {
  const expected = Object.entries(inventory)
    .filter(([, entry]) => !entry.exception)
    .map(([name]) => name)
    .sort();
  const descriptors = loadExpectedLocalPluginDescriptors();
  assert.deepEqual(descriptors.map(item => item.name).sort(), expected);
  for (const { descriptor } of descriptors) {
    assert.match(descriptor, /^Ldev\/apexdeck\/[\w/]+\/\w+;$/);
  }
});
