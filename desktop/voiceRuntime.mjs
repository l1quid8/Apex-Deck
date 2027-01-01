import fs from "node:fs/promises";
import path from "node:path";
import crypto from "node:crypto";
import { spawn } from "node:child_process";
import { createReadStream, createWriteStream } from "node:fs";
import { Readable, Transform } from "node:stream";
import { pipeline } from "node:stream/promises";
const digest = async (file) => {
  const hash = crypto.createHash("sha256");
  for await (const b of createReadStream(file)) hash.update(b);
  return hash.digest("hex");
};
// Local speech runs on Apple Silicon Macs (MLX) and Windows x64 (CPU only). Every
// other platform stays off; the daemon makes the same two choices on its side.
const targets = new Map([
  ["darwin:arm64", { manifest: "runtime-manifest.json", engine: "mlx" }],
  ["win32:x64", { manifest: "runtime-manifest-win32-x64.json", engine: "cpu" }],
]);
export const UNSUPPORTED =
  "Local voice requires Apple Silicon macOS or Windows x64";
const CANCELED = "Local voice start canceled";
/** The runtime this build can install, or null when the platform is not one. */
export function voiceTarget(platform = process.platform, arch = process.arch) {
  return targets.get(`${platform}:${arch}`) ?? null;
}
/** The private interpreter: python/python.exe on Windows, python/bin/python3 elsewhere. */
export function interpreterPath(root, platform = process.platform) {
  return platform === "win32"
    ? path.win32.join(root, "python", "python.exe")
    : path.posix.join(root, "python", "bin", "python3");
}
/** Windows has no /usr/bin; its tar.exe lives in System32. */
export function extractorPath(platform = process.platform, env = process.env) {
  if (platform !== "win32") return "/usr/bin/tar";
  const systemRoot = env.SystemRoot ?? env.SYSTEMROOT ?? env.WINDIR;
  return systemRoot
    ? path.win32.join(systemRoot, "System32", "tar.exe")
    : "C:\\Windows\\System32\\tar.exe";
}
/** The check the installed engines must pass before a runtime counts as ready. */
export function importCheck(platform = process.platform) {
  return platform === "win32"
    ? 'import ctranslate2, faster_whisper, kokoro_onnx, onnxruntime, websockets; from transformers import WhisperFeatureExtractor; import importlib.util; assert importlib.util.find_spec("silero_vad"); print("ok")'
    : 'import mlx.core, mlx_whisper, mlx_audio, silero_vad, websockets; print("ok")';
}
// Windows has no HOME and no /usr/bin, and the helper must never reach a system
// Python. Pass only what Windows needs, with the private Python first on PATH.
const windowsPassThrough = [
  "SYSTEMROOT",
  "SystemRoot",
  "WINDIR",
  "USERPROFILE",
  "TEMP",
  "TMP",
  "LOCALAPPDATA",
  "APPDATA",
  "PATHEXT",
  "ComSpec",
  "PROCESSOR_ARCHITECTURE",
  "NUMBER_OF_PROCESSORS",
];
export function launchEnvironment({
  root,
  platform = process.platform,
  env = process.env,
}) {
  const common = {
    HF_HUB_OFFLINE: "1",
    TRANSFORMERS_OFFLINE: "1",
    HF_HOME: (platform === "win32" ? path.win32 : path.posix).join(root, "cache"),
    PYTHONNOUSERSITE: "1",
    TOKENIZERS_PARALLELISM: "false",
  };
  if (platform !== "win32")
    return { HOME: env.HOME, PATH: "/usr/bin:/bin", ...common };
  const kept = {};
  for (const name of windowsPassThrough)
    if (env[name] !== undefined) kept[name] = env[name];
  const home = env.USERPROFILE ?? env.HOME;
  const systemRoot = env.SystemRoot ?? env.SYSTEMROOT ?? env.WINDIR ?? "C:\\Windows";
  return {
    ...kept,
    ...(home ? { HOME: home, USERPROFILE: home } : {}),
    PATH: [
      path.win32.join(root, "python"),
      path.win32.join(root, "python", "Scripts"),
      path.win32.join(systemRoot, "System32"),
      systemRoot,
    ].join(path.win32.delimiter),
    ...common,
    PYTHONUTF8: "1",
  };
}
export async function downloadVerified(
  item,
  destination,
  {
    signal,
    progress = () => {},
    fetch: fetcher = globalThis.fetch,
    local,
  } = {},
) {
  await fs.mkdir(path.dirname(destination), { recursive: true });
  if (await fs.stat(destination).catch(() => null)) {
    if ((await digest(destination)) === item.sha256) {
      progress(item.size);
      return;
    }
    await fs.rm(destination);
  }
  const temporary = destination + ".partial";
  try {
    let input;
    if (local) input = createReadStream(local);
    else {
      const response = await fetcher(item.url, {
        signal: signal ?? AbortSignal.timeout(120000),
      });
      if (!response.ok)
        throw Error(`Voice download failed (${response.status})`);
      input = Readable.fromWeb(response.body);
    }
    let received = 0;
    const count = new Transform({
      transform(chunk, _enc, cb) {
        received += chunk.length;
        if (received > item.size + 1024)
          cb(Error("Voice download exceeds manifest size"));
        else {
          progress(chunk.length);
          cb(null, chunk);
        }
      },
    });
    await pipeline(input, count, createWriteStream(temporary), { signal });
    if ((await digest(temporary)) !== item.sha256)
      throw Error("Voice download hash mismatch");
    await fs.rename(temporary, destination);
  } finally {
    await fs.rm(temporary, { force: true });
  }
}
export async function acquireInstallLock(lock) {
  const owner = { pid: process.pid, id: crypto.randomUUID() };
  try {
    await fs.mkdir(lock);
  } catch {
    const existing = await fs
      .readFile(path.join(lock, "owner.json"), "utf8")
      .then(JSON.parse)
      .catch(() => null);
    let alive = true;
    if (Number.isInteger(existing?.pid)) {
      try {
        process.kill(existing.pid, 0);
      } catch (e) {
        if (e.code === "ESRCH") alive = false;
      }
    } else {
      const stat = await fs.stat(lock);
      alive = Date.now() - stat.mtimeMs < 300000;
    }
    if (alive) throw Error("Voice setup is already running.");
    // Windows can lose the rename race with a dying owner; retry a few times.
    const stale = lock + ".stale-" + crypto.randomUUID();
    for (let attempt = 0; ; attempt++) {
      try {
        await fs.rename(lock, stale);
        break;
      } catch (e) {
        if (attempt >= 4 || !["EPERM", "EBUSY", "EACCES"].includes(e.code)) throw e;
        await new Promise((r) => setTimeout(r, 100));
      }
    }
    await fs.rm(stale, { recursive: true, force: true });
    await fs.mkdir(lock);
  }
  await fs.writeFile(path.join(lock, "owner.json"), JSON.stringify(owner));
  return async () => {
    const current = await fs
      .readFile(path.join(lock, "owner.json"), "utf8")
      .then(JSON.parse)
      .catch(() => null);
    if (current?.id === owner.id)
      await fs.rm(lock, { recursive: true, force: true });
  };
}
// Windows only ends the direct child on kill; the tree needs taskkill. Wait a
// bounded time so a helper never outlives the app, and never hang the caller.
export async function killTree(
  child,
  { platform = process.platform, timeoutMs = 5000, spawn: spawner = spawn } = {},
) {
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  const exited = new Promise((resolve) => child.once("exit", resolve));
  if (platform === "win32" && Number.isInteger(child.pid)) {
    const killer = spawner("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
      windowsHide: true,
      detached: true,
    });
    killer.once("error", () => child.kill());
  } else child.kill();
  let timer;
  await Promise.race([
    exited,
    new Promise((resolve) => {
      timer = setTimeout(resolve, timeoutMs);
      timer.unref?.();
    }),
  ]);
  clearTimeout(timer);
}
function execute(program, args, { signal, spawn: spawner = spawn, ...options } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawner(program, args, {
      ...options,
      stdio: ["ignore", "pipe", "pipe"],
    });
    let detail = "";
    let settled = false;
    const done = (fn, value) => {
      if (settled) return;
      settled = true;
      signal?.removeEventListener("abort", onAbort);
      fn(value);
    };
    // Cancel must not leave a pip or tar child behind.
    const onAbort = () =>
      void killTree(child, { platform: options.platform, spawn: spawner }).then(
        () => done(reject, Error("Voice setup canceled")),
      );
    child.stderr.on("data", (b) => {
      detail = (detail + b.toString()).slice(-2000);
    });
    child.once("error", (e) => done(reject, e));
    child.once("exit", (code) =>
      code === 0
        ? done(resolve)
        : done(reject, Error(`Voice setup command failed (${code}): ${detail}`)),
    );
    if (signal?.aborted) onAbort();
    else signal?.addEventListener("abort", onAbort, { once: true });
  });
}
export class VoiceRuntimeManager {
  constructor({
    root,
    source,
    origins = ["app://deck", "null"],
    platform = process.platform,
    arch = process.arch,
    progress = () => {},
    log = () => {},
    idleMs = 600000,
    spawn: spawner = spawn,
  }) {
    Object.assign(this, { root, source, origins, platform, arch, progress, log, idleMs, spawn: spawner });
    this.owner = null;
    this.child = null;
    this.installing = null;
    this.abort = null;
    this.idle = null;
    this.starting = null;
    // Aborted and replaced by every shutdown, which cancels the starts before it.
    this.lifetime = new AbortController();
    this.stopping = null;
    this.closed = false;
  }
  get windows() {
    return this.platform === "win32";
  }
  get target() {
    return voiceTarget(this.platform, this.arch);
  }
  async manifest() {
    const name = this.target?.manifest ?? "runtime-manifest.json";
    return JSON.parse(await fs.readFile(path.join(this.source, name), "utf8"));
  }
  async status() {
    const supported = !!this.target;
    const manifest = await this.manifest().catch(() => null);
    const version = manifest?.version ?? "1";
    const installed = !!(await fs
      .stat(path.join(this.root, version, "complete.json"))
      .catch(() => null));
    return {
      supported,
      ...(supported ? {} : { reason: UNSUPPORTED }),
      installed,
      installing: !!this.installing,
      downloadBytes: manifest?.downloadBytes ?? 0,
      requiredDiskBytes: manifest?.requiredDiskBytes ?? 0,
    };
  }
  async install() {
    if (this.installing) return this.installing;
    if (!this.target) throw Error(UNSUPPORTED);
    this.abort = new AbortController();
    this.installing = this.performInstall(this.abort.signal);
    try {
      return await this.installing;
    } finally {
      this.installing = null;
      this.abort = null;
    }
  }
  cancelInstall() {
    this.abort?.abort();
  }
  async performInstall(signal) {
    const manifest = await this.manifest();
    await fs.mkdir(this.root, { recursive: true });
    const lock = path.join(this.root, "install.lock");
    const releaseLock = await acquireInstallLock(lock);
    const stage = path.join(this.root, manifest.version + ".staging");
    const final = path.join(this.root, manifest.version);
    let downloaded = 0;
    const report = (bytes = 0, stageName = "Downloading local voice") => {
      downloaded += bytes;
      this.progress({
        stage: stageName,
        downloaded,
        total: manifest.downloadBytes,
      });
    };
    const windows = this.windows;
    const run = (program, args, extra = {}) =>
      execute(program, args, {
        signal,
        spawn: this.spawn,
        windowsHide: windows,
        platform: this.platform,
        ...extra,
      });
    try {
      const previous = manifest.previousVersion
        ? path.join(this.root, manifest.previousVersion)
        : null;
      const reuse = async (relative, item) => {
        const file = previous && path.join(previous, relative);
        return file &&
          (await fs.stat(file).catch(() => null)) &&
          (await digest(file)) === item.sha256
          ? { local: file }
          : {};
      };
      const disk = await fs.statfs(this.root);
      if (disk.bavail * disk.bsize < manifest.requiredDiskBytes)
        throw Error("Not enough disk space for local voice setup");
      await fs.mkdir(stage, { recursive: true });
      const cache = path.join(this.root, "downloads");
      await fs.mkdir(cache, { recursive: true });
      const archive = path.join(cache, "python.tar.gz");
      await downloadVerified(manifest.python, archive, {
        signal,
        progress: (n) => report(n),
      });
      if (signal.aborted) throw Error("Voice setup canceled");
      report(0, "Installing private Python runtime");
      // System32 tar.exe ships with Windows 10+ and takes the same -xzf flags as
      // GNU tar. PATH tar is the fallback if the folder ever moves.
      let extractor = extractorPath(this.platform);
      if (windows && !(await fs.stat(extractor).catch(() => null)))
        extractor = "tar";
      await run(extractor, ["-xzf", archive, "-C", stage]);
      const python = interpreterPath(stage, this.platform);
      const wheels = path.join(stage, "wheels");
      await fs.mkdir(wheels, { recursive: true });
      for (const item of manifest.wheels) {
        const file = path.join(wheels, item.filename);
        await downloadVerified(item, file, {
          signal,
          progress: (n) => report(n),
          ...(item.bundled
            ? { local: path.join(this.source, "wheels", item.filename) }
            : await reuse(path.join("wheels", item.filename), item)),
        });
      }
      report(0, "Installing speech engines");
      // Windows: the private interpreter keeps its own env so a system Python
      // or user site-packages can never leak into the runtime. macOS keeps the
      // environment it has always had.
      const environment = windows
        ? launchEnvironment({ root: stage, platform: this.platform, env: process.env })
        : { ...process.env, PIP_NO_INDEX: "1", PYTHONNOUSERSITE: "1" };
      await run(
        python,
        [
          "-I",
          "-m",
          "pip",
          "install",
          "--no-index",
          "--no-deps",
          "--no-warn-script-location",
          ...manifest.wheels.map((w) => path.join(wheels, w.filename)),
        ],
        { env: environment },
      );
      for (const item of manifest.models) {
        if (!item.path.startsWith("models/") || item.path.includes(".."))
          throw Error("Invalid model manifest");
        await downloadVerified(item, path.join(stage, item.path), {
          signal,
          progress: (n) => report(n),
          ...(await reuse(item.path, item)),
        });
      }
      report(0, "Verifying local speech imports");
      await run(python, ["-I", "-c", importCheck(this.platform)], {
        env: environment,
      });
      await fs.writeFile(
        path.join(stage, "complete.json"),
        JSON.stringify({
          version: manifest.version,
          manifestHash: crypto
            .createHash("sha256")
            .update(JSON.stringify(manifest))
            .digest("hex"),
        }),
      );
      if (signal.aborted) throw Error("Voice setup canceled");
      // Never replace a valid installed version in place. Versions are immutable.
      if (await fs.stat(final).catch(() => null))
        throw Error(
          "This runtime version already exists; update the runtime manifest version before replacing it",
        );
      await fs.rename(stage, final);
      report(0, "Ready");
      return this.status();
    } finally {
      await releaseLock();
    }
  }
  async start(owner) {
    if (!this.target) throw Error(UNSUPPORTED);
    if (this.closed) throw Error(CANCELED);
    if (this.owner !== null && this.owner !== owner)
      throw Error("A voice call is already open in another window");
    this.owner = owner;
    clearTimeout(this.idle);
    if (this.connection) return this.connection;
    const { signal } = this.lifetime;
    try {
      return await this.sharedLaunch();
    } catch (e) {
      // After a shutdown the hold may already belong to a newer attempt.
      if (!signal.aborted && this.owner === owner) this.owner = null;
      throw e;
    }
  }
  // Load the models before a call (mic hover) so tapping the mic starts fast.
  async warm() {
    const { signal } = this.lifetime;
    const status = await this.status();
    if (!status.supported || !status.installed) return false;
    if (signal.aborted || this.closed) return false;
    if (!this.connection) await this.sharedLaunch();
    if (signal.aborted) return false;
    if (this.owner === null) this.armIdle();
    return true;
  }
  armIdle() {
    clearTimeout(this.idle);
    this.idle = setTimeout(() => this.shutdown(), this.idleMs);
    this.idle.unref?.();
  }
  /** The one launch that calls and preloading wait on; shutdown rejects it at once. */
  sharedLaunch() {
    if (this.starting) return this.starting;
    const { signal } = this.lifetime;
    let cancel;
    const canceled = new Promise((_, reject) => {
      cancel = () => reject(Error(CANCELED));
      signal.addEventListener("abort", cancel, { once: true });
    });
    const starting = Promise.race([this.launch(signal), canceled]).finally(() => {
      signal.removeEventListener("abort", cancel);
      if (this.starting === starting) this.starting = null;
    });
    this.starting = starting;
    return starting;
  }
  async launch(signal = this.lifetime.signal) {
    while (this.stopping) await this.stopping;
    const target = this.target;
    if (!target) throw Error(UNSUPPORTED);
    if (!(await this.status()).installed)
      throw Error("Set up local voice first");
    const manifest = await this.manifest();
    const root = path.join(this.root, manifest.version);
    const token = crypto.randomBytes(32).toString("hex");
    // The entry module is our signed app resource; the private runtime is writable data.
    const bootstrap =
      'import runpy,sys;sys.path.insert(0,sys.argv.pop(1));runpy.run_module("voice_sidecar.server",run_name="__main__")';
    if (signal.aborted || this.closed) throw Error(CANCELED);
    const child = this.spawn(
      interpreterPath(root, this.platform),
      [
        "-I",
        "-c",
        bootstrap,
        this.source,
        "--root",
        root,
        "--token-fd",
        "0",
        "--engine",
        target.engine,
        // Windows helpers outlive a crashed app unless they watch our pid.
        ...(this.windows ? ["--parent-pid", String(process.pid)] : []),
        ...this.origins.flatMap((x) => ["--origin", x]),
      ],
      {
        stdio: ["pipe", "pipe", "pipe"],
        windowsHide: this.windows,
        env: launchEnvironment({
          root,
          platform: this.platform,
          env: process.env,
        }),
      },
    );
    this.child = child;
    child.stdin.end(token + "\n");
    return new Promise((resolve, reject) => {
      let buffer = "";
      let settled = false;
      const stop = async (error) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        await killTree(child, { platform: this.platform, spawn: this.spawn });
        reject(error);
      };
      const timer = setTimeout(
        () => void stop(Error("Local voice warmup timed out")),
        90000,
      );
      child.stdout.on("data", (chunk) => {
        buffer += chunk.toString();
        if (buffer.length > 65536) {
          void stop(Error("Invalid helper handshake"));
          return;
        }
        const lines = buffer.split("\n");
        buffer = lines.pop();
        for (const line of lines) {
          try {
            const m = JSON.parse(line);
            if (
              !settled &&
              this.child === child &&
              m.type === "ready" &&
              m.protocolVersion === 1 &&
              Number.isInteger(m.port) &&
              m.port > 0 &&
              m.port < 65536
            ) {
              clearTimeout(timer);
              this.connection = { port: m.port, token, protocolVersion: 1 };
              resolve(this.connection);
            }
          } catch {}
        }
      });
      // The helper only writes fixed JSON status lines here, never session content or credentials.
      let errBuffer = "";
      child.stderr.on("data", (chunk) => {
        errBuffer = (errBuffer + chunk.toString()).slice(-65536);
        const lines = errBuffer.split("\n");
        errBuffer = lines.pop();
        for (const line of lines) {
          try {
            const m = JSON.parse(line);
            if (m.type === "sessionError" || m.type === "speechDropped" || m.type === "voiceLog")
              this.log(JSON.stringify(m));
          } catch {}
        }
      });
      child.once("error", (e) => {
        settled = true;
        clearTimeout(timer);
        reject(e);
      });
      child.once("exit", (code, signal) => {
        clearTimeout(timer);
        this.log(JSON.stringify({ type: "helperExit", code, signal }));
        if (this.child === child) {
          this.child = null;
          this.connection = null;
          this.owner = null;
        }
        reject(Error("Local voice helper stopped"));
      });
    });
  }
  async stop(owner) {
    if (this.owner !== owner) return;
    this.owner = null;
    this.armIdle();
  }
  /** `permanent` is for quitting: no voice start is accepted afterwards. */
  async shutdown({ permanent = false } = {}) {
    if (permanent) this.closed = true;
    clearTimeout(this.idle);
    this.abort?.abort();
    this.lifetime.abort();
    this.lifetime = new AbortController();
    this.starting = null;
    const child = this.child;
    this.connection = null;
    this.child = null;
    this.owner = null;
    // Includes any earlier shutdown that is still waiting for its helper.
    const stopping = Promise.allSettled([
      this.stopping,
      killTree(child, { platform: this.platform, spawn: this.spawn }),
    ]).then(() => {
      if (this.stopping === stopping) this.stopping = null;
    });
    this.stopping = stopping;
    await stopping;
  }
}
