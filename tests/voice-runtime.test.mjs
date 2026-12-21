import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { EventEmitter } from "node:events";
import {
  downloadVerified,
  acquireInstallLock,
  extractorPath,
  importCheck,
  interpreterPath,
  killTree,
  launchEnvironment,
  UNSUPPORTED,
  voiceTarget,
  VoiceRuntimeManager,
} from "../desktop/voiceRuntime.mjs";
const temporary = () => fs.mkdtemp(path.join(os.tmpdir(), "deck-voice-runtime-"));
test("failed hash cannot activate or overwrite verified cache", async () => {
  const root = await temporary();
  try {
    await assert.rejects(
      downloadVerified(
        { url: "https://example.test/file", sha256: "a".repeat(64), size: 3 },
        path.join(root, "file"),
        { fetch: async () => new Response("bad") },
      ),
      /hash/i,
    );
    await assert.rejects(fs.stat(path.join(root, "file")));
  } finally {
    await fs.rm(root, { recursive: true, force: true });
  }
});
test("only Apple Silicon macOS and Windows x64 have a target", () => {
  assert.deepEqual(voiceTarget("darwin", "arm64"), {
    manifest: "runtime-manifest.json",
    engine: "mlx",
  });
  assert.deepEqual(voiceTarget("win32", "x64"), {
    manifest: "runtime-manifest-win32-x64.json",
    engine: "cpu",
  });
  for (const [platform, arch] of [
    ["linux", "x64"],
    ["darwin", "x64"],
    ["win32", "arm64"],
    ["win32", "ia32"],
  ])
    assert.equal(voiceTarget(platform, arch), null, `${platform} ${arch}`);
});
test("absent runtime is off and unsupported platforms never install", async () => {
  const root = await temporary();
  try {
    const r = new VoiceRuntimeManager({
      root,
      source: root,
      platform: "linux",
      arch: "x64",
    });
    const status = await r.status();
    assert.equal(status.installed, false);
    assert.equal(status.supported, false);
    assert.equal(status.reason, UNSUPPORTED);
    assert.doesNotMatch(status.reason, /Apple Silicon macOS$/);
    await assert.rejects(r.start(1), new RegExp(UNSUPPORTED));
    await assert.rejects(r.install(), new RegExp(UNSUPPORTED));
  } finally {
    await fs.rm(root, { recursive: true, force: true });
  }
});
test("Windows x64 selects the Windows manifest and reports unsupported nowhere", async () => {
  const root = await temporary();
  try {
    const source = path.join(root, "sidecar");
    await fs.mkdir(source, { recursive: true });
    await fs.writeFile(
      path.join(source, "runtime-manifest-win32-x64.json"),
      JSON.stringify({ version: "1", downloadBytes: 11, requiredDiskBytes: 33 }),
    );
    const r = new VoiceRuntimeManager({ root, source, platform: "win32", arch: "x64" });
    assert.deepEqual(await r.manifest(), {
      version: "1",
      downloadBytes: 11,
      requiredDiskBytes: 33,
    });
    const status = await r.status();
    assert.equal(status.supported, true);
    assert.equal(status.reason, undefined);
    assert.equal(status.downloadBytes, 11);
  } finally {
    await fs.rm(root, { recursive: true, force: true });
  }
});
test("the interpreter is python.exe on Windows and bin/python3 elsewhere", () => {
  assert.equal(interpreterPath("C:\\voice\\1", "win32"), path.win32.join("C:\\voice\\1", "python", "python.exe"));
  assert.equal(interpreterPath("/voice/1", "darwin"), "/voice/1/python/bin/python3");
});
test("extraction uses System32 tar.exe on Windows and /usr/bin/tar elsewhere", () => {
  assert.equal(extractorPath("win32", { SystemRoot: "D:\\Windows" }), "D:\\Windows\\System32\\tar.exe");
  assert.equal(extractorPath("win32", { WINDIR: "C:\\WINNT" }), "C:\\WINNT\\System32\\tar.exe");
  assert.equal(extractorPath("win32", {}), "C:\\Windows\\System32\\tar.exe");
  assert.equal(extractorPath("darwin", {}), "/usr/bin/tar");
});
test("Windows verifies the CPU engines and never asks for MLX", () => {
  const check = importCheck("win32");
  for (const name of [
    "ctranslate2",
    "faster_whisper",
    "kokoro_onnx",
    "onnxruntime",
    "websockets",
    "WhisperFeatureExtractor",
    'find_spec("silero_vad")',
  ])
    assert.match(check, new RegExp(name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")));
  assert.doesNotMatch(check, /mlx/i);
  assert.match(importCheck("darwin"), /mlx\.core/);
  assert.doesNotMatch(importCheck("darwin"), /faster_whisper/);
});
test("the Windows helper env is private, offline and keeps no system Python", () => {
  const env = launchEnvironment({
    root: "C:\\voice\\1",
    platform: "win32",
    env: {
      SystemRoot: "C:\\Windows",
      USERPROFILE: "C:\\Users\\me",
      TEMP: "C:\\Temp",
      PATH: "C:\\Windows\\System32;C:\\Python311",
      HOME: "/nope",
      RANDOM_THING: "x",
    },
  });
  assert.equal(env.HOME, "C:\\Users\\me");
  assert.equal(env.USERPROFILE, "C:\\Users\\me");
  assert.equal(env.PYTHONNOUSERSITE, "1");
  assert.equal(env.PYTHONUTF8, "1");
  assert.equal(env.HF_HUB_OFFLINE, "1");
  assert.equal(env.TRANSFORMERS_OFFLINE, "1");
  assert.equal(env.TOKENIZERS_PARALLELISM, "false");
  assert.equal(env.HF_HOME, path.win32.join("C:\\voice\\1", "cache"));
  assert.equal(env.RANDOM_THING, undefined);
  assert.deepEqual(env.PATH.split(";"), [
    "C:\\voice\\1\\python",
    "C:\\voice\\1\\python\\Scripts",
    "C:\\Windows\\System32",
    "C:\\Windows",
  ]);
  const mac = launchEnvironment({
    root: "/voice/1",
    platform: "darwin",
    env: { HOME: "/Users/me" },
  });
  assert.deepEqual(mac, {
    HOME: "/Users/me",
    PATH: "/usr/bin:/bin",
    HF_HUB_OFFLINE: "1",
    TRANSFORMERS_OFFLINE: "1",
    HF_HOME: "/voice/1/cache",
    PYTHONNOUSERSITE: "1",
    TOKENIZERS_PARALLELISM: "false",
  });
});
function fakeChild(pid = 4321) {
  const child = new EventEmitter();
  child.pid = pid;
  child.exitCode = null;
  child.signalCode = null;
  child.kills = 0;
  child.kill = () => {
    child.kills++;
    child.exitCode = 0;
    child.emit("exit", 0, "SIGTERM");
  };
  return child;
}
test("a Windows helper tree is ended with taskkill, not a bare kill", async () => {
  const child = fakeChild();
  const calls = [];
  const spawner = (program, args) => {
    calls.push([program, args]);
    const killer = new EventEmitter();
    killer.pid = 1;
    setImmediate(() => {
      child.exitCode = 1;
      child.emit("exit", 1, null);
    });
    return killer;
  };
  await killTree(child, { platform: "win32", spawn: spawner });
  assert.deepEqual(calls, [["taskkill", ["/PID", "4321", "/T", "/F"]]]);
  assert.equal(child.kills, 0);
});
test("taskkill missing falls back to kill, and POSIX uses kill", async () => {
  const broken = fakeChild(11);
  const spawner = () => {
    const killer = new EventEmitter();
    setImmediate(() => killer.emit("error", Error("ENOENT")));
    return killer;
  };
  await killTree(broken, { platform: "win32", spawn: spawner });
  assert.equal(broken.kills, 1);
  const posix = fakeChild(12);
  await killTree(posix, { platform: "darwin", spawn: () => assert.fail("no taskkill") });
  assert.equal(posix.kills, 1);
  assert.equal(await killTree(null), undefined);
});
test("an already dead helper is not killed twice", async () => {
  const child = fakeChild();
  child.exitCode = 0;
  await killTree(child, { platform: "win32", spawn: () => assert.fail("no taskkill") });
  assert.equal(child.kills, 0);
});
test("shutdown ends the helper process tree on Windows", async () => {
  const m = new VoiceRuntimeManager({
    root: "C:\\voice",
    source: "C:\\app",
    platform: "win32",
    arch: "x64",
  });
  const child = fakeChild(77);
  m.child = child;
  m.connection = { port: 1 };
  m.owner = 5;
  const calls = [];
  m.spawn = (program, args) => {
    calls.push(program);
    const killer = new EventEmitter();
    setImmediate(() => child.emit("exit", 0, null));
    return killer;
  };
  await m.shutdown();
  assert.deepEqual(calls, ["taskkill"]);
  assert.equal(m.child, null);
  assert.equal(m.connection, null);
  assert.equal(m.owner, null);
});
test("stale install owner can be recovered without removing live locks", async () => {
  const root = await temporary();
  const lock = path.join(root, "install.lock");
  try {
    await fs.mkdir(lock);
    await fs.writeFile(
      path.join(lock, "owner.json"),
      JSON.stringify({ pid: 999999999 }),
    );
    const release = await acquireInstallLock(lock);
    await assert.rejects(acquireInstallLock(lock), /already running/);
    await release();
    const next = await acquireInstallLock(lock);
    await next();
  } finally {
    await fs.rm(root, { recursive: true, force: true });
  }
});
test("warm loads the helper and keeps it 10 minutes without a call", async () => {
  const m = new VoiceRuntimeManager({ root: "/nonexistent", source: "/x", platform: "darwin", arch: "arm64" });
  assert.equal(m.idleMs, 600000);
  let launches = 0;
  m.status = async () => ({ supported: true, installed: true });
  m.launch = async () => { launches++; m.connection = { port: 9, token: "t", protocolVersion: 1 }; return m.connection; };
  assert.equal(await m.warm(), true);
  assert.equal(await m.warm(), true);
  assert.equal(launches, 1);
  assert.ok(m.idle);
  await m.start(1);
  assert.equal(launches, 1);
  await m.stop(1);
  assert.ok(m.idle);
  clearTimeout(m.idle);
});
test("the Windows helper launch passes the CPU engine and a hidden console", async () => {
  const root = await temporary();
  try {
    const source = path.join(root, "sidecar");
    await fs.mkdir(path.join(root, "1"), { recursive: true });
    await fs.writeFile(path.join(root, "1", "complete.json"), "{}");
    await fs.mkdir(source, { recursive: true });
    await fs.writeFile(
      path.join(source, "runtime-manifest-win32-x64.json"),
      JSON.stringify({ version: "1" }),
    );
    const m = new VoiceRuntimeManager({ root, source, platform: "win32", arch: "x64" });
    let seen;
    m.spawn = (program, args, options) => {
      seen = { program, args, options };
      const child = fakeChild();
      child.stdin = { end: () => {} };
      child.stdout = new EventEmitter();
      child.stderr = new EventEmitter();
      setImmediate(() => {
        child.exitCode = 0;
        child.emit("exit", 0, null);
      });
      return child;
    };
    await assert.rejects(m.launch(), /helper stopped/);
    assert.equal(seen.program, path.win32.join(root, "1", "python", "python.exe"));
    const engine = seen.args.indexOf("--engine");
    assert.equal(seen.args[engine + 1], "cpu");
    const parent = seen.args.indexOf("--parent-pid");
    assert.notEqual(parent, -1, "the helper watches our pid");
    assert.equal(seen.args[parent + 1], String(process.pid));
    assert.equal(seen.options.windowsHide, true);
    assert.equal(seen.options.env.PYTHONNOUSERSITE, "1");
    assert.equal(seen.options.env.HOME, process.env.USERPROFILE ?? process.env.HOME);
  } finally {
    await fs.rm(root, { recursive: true, force: true });
  }
});
