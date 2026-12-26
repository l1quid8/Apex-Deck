// ApexDriver Dev: the real ApexDriver, built from this checkout for `npm run desktop:dev`
// on macOS and opened by the same sidebar icon as the installed one. It has its own name
// and bundle ID, and talks only to this checkout's Dev-HMR backend and the dev helper.
//
// Never packaged (electron-builder.yml). What each side accepts from the other is compiled
// in by debug-only build flags, not decided here: Cargo's `apexdriver-dev` and Swift's
// `APEX_DRIVER_DEV`. See docs/apexdriver/dev-build.md.

import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import * as devTest from './dev-test/profile.mjs';
import { requirementFor, signedApp } from './apexDriver.mjs';

const run = promisify(execFile);
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const APP = 'ApexDriver Dev.app';
const EXECUTABLE = 'Contents/MacOS/ApexDriverApp';
const ID = 'dev.apexdeck.driver.dev';
const requirement = requirementFor(ID);

export const appBundle = repo => path.join(repo, 'target/driver-dev', APP);
export const helperBundle = (home = os.homedir()) =>
  path.join(home, 'Library/Application Support/Apex Unified Computer Use Dev/Unified Computer Use Dev.app');
/** The same build `npm run desktop:dev` starts with, so a Rust save rebuilds only what changed. */
export const backendBuild = ['build', '--locked', '-p', 'apex-daemon', '--features', 'remote,apexdriver-dev', '--bin', 'apex-daemon-dev'];

/** Only this checkout's own Dev-HMR backend and data; never a live daemon or an installed one. */
export function usesDevDriver({ platform = process.platform, packaged = false, dataDir, binary, repo }) {
  return platform === 'darwin' && !packaged && dataDir === devTest.hmrFolder && binary === devTest.hmrDaemon(repo);
}

// ------------------------------------------------------------ building

const sources = {
  app: ['apex-driver/Sources', 'apex-driver/Package.swift', 'apex-driver/Resources', 'branding/apexdriver', 'desktop/driverDev.mjs'],
  helper: ['computer-helper/spike/Sources', 'computer-helper/spike/Package.swift', 'computer-helper/spike/scripts'],
};

/** Which part a saved file belongs to: the app, the helper, the Rust backend, or none. */
export function affected(file) {
  for (const [name, roots] of Object.entries(sources)) {
    if (roots.some(root => file === root || file.startsWith(root + '/'))) return name;
  }
  if (/^(Cargo\.(toml|lock)|crates\/[^/]+\/(src\/.+|native\/.+|Cargo\.toml|build\.rs))$/.test(file)) return 'backend';
}

/** One value for everything a part is built from, kept in its bundle: the same value, no rebuild. */
export function digest(repo, roots, ...extra) {
  const hash = createHash('sha256').update(JSON.stringify(extra));
  const add = file => {
    const full = path.join(repo, file);
    if (fs.statSync(full).isDirectory()) {
      for (const name of fs.readdirSync(full).sort()) if (name !== '.DS_Store') add(file + '/' + name);
    } else {
      hash.update(JSON.stringify(file)).update(createHash('sha256').update(fs.readFileSync(full)).digest());
    }
  };
  roots.forEach(add);
  return hash.digest('hex');
}

const builtFrom = bundle => {
  try { return fs.readFileSync(path.join(bundle, 'Contents/Resources/source-digest.txt'), 'utf8').trim(); } catch { return null; }
};

/**
 * Rebuilds a part some time after its last save, one at a time. `build` gets `current()`,
 * false once that part was saved again, so a stale result is never put in place. A part
 * that failed is tried again with the next save.
 */
export function reloader(build, report, debounce = 250) {
  const dirty = new Set(), failed = new Set();
  let timer, running, stopped = false;
  async function update() {
    while (dirty.size && !stopped) {
      const name = dirty.values().next().value;
      dirty.delete(name);
      failed.delete(name);
      try {
        await build(name, () => !stopped && !dirty.has(name));
      } catch (error) {
        if (stopped) return;
        failed.add(name);
        report(name, error);
      }
    }
  }
  return {
    change(name) {
      if (stopped || !name) return;
      failed.forEach(other => dirty.add(other));
      dirty.add(name);
      if (running) return;
      clearTimeout(timer);
      timer = setTimeout(() => { running = Promise.resolve().then(update).finally(() => { running = undefined; }); }, debounce);
    },
    async close() {
      stopped = true;
      clearTimeout(timer);
      await running;
    },
  };
}

export const infoPlist = `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>ApexDriverPreview</key><string>1</string>
  <key>CFBundleIdentifier</key><string>${ID}</string>
  <key>CFBundleName</key><string>ApexDriver Dev</string>
  <key>CFBundleDisplayName</key><string>ApexDriver Dev</string>
  <key>CFBundleExecutable</key><string>ApexDriverApp</string>
  <key>CFBundleIconFile</key><string>ApexDriver</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSMicrophoneUsageDescription</key><string>ApexDriver Dev listens only while a session is running and you have turned the mic on.</string>
  <key>NSSpeechRecognitionUsageDescription</key><string>ApexDriver Dev turns your speech into text on this Mac.</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
`;

/** Every running ApexDriver Dev, from this checkout or another: `[pid, executable]`. */
export async function runningApps(execute = run) {
  const { stdout } = await execute('/bin/ps', ['-axww', '-o', 'pid=,comm=']);
  return stdout.split('\n').map(line => /^\s*(\d+)\s+(.+)$/.exec(line))
    .filter(match => match?.[2].endsWith(`/target/driver-dev/${APP}/${EXECUTABLE}`))
    .map(match => [Number(match[1]), match[2]]);
}

const alive = pid => { try { process.kill(pid, 0); return true; } catch (error) { return error.code === 'EPERM'; } };
async function quit(pid, limit) {
  try { process.kill(pid, 'SIGTERM'); } catch { /* already gone */ }
  for (const until = Date.now() + limit; alive(pid);) {
    if (Date.now() > until) throw new Error(`Process ${pid} did not stop.`);
    await sleep(50);
  }
}

/** Build, sign and keep up to date: the app, the dev helper and, after a Rust save, the backend. */
export function startDriverDev(repo, { env = process.env, log = console.log, warn = console.error } = {}) {
  const out = path.join(repo, 'target/driver-dev');
  const identity = env.APEX_DECK_SIGN_IDENTITY || 'Developer ID Application: Tyler Caldwell (75N5HW62JH)';
  const stop = new AbortController();
  const say = words => log('[ApexDriver Dev] ' + words);
  async function command(file, args, options = {}) {
    const child = spawn(file, args, { cwd: repo, env, stdio: 'inherit', signal: stop.signal, ...options });
    const [code] = await once(child, 'exit');
    if (code !== 0) throw new Error(`${path.basename(file)} ${args[0] ?? ''} failed.`);
  }

  async function buildApp(current) {
    const bundle = appBundle(repo);
    const from = digest(repo, sources.app, identity);
    if (builtFrom(bundle) === from) return;
    say('Building the app…');
    const swift = ['build', '--package-path', 'apex-driver', '--scratch-path', path.join(out, 'build'), '--product', 'ApexDriverApp',
      '-Xswiftc', '-DAPEXDRIVER_PREVIEW', '-Xswiftc', '-DAPEX_DRIVER_DEV'];
    await command('swift', swift);
    const staging = fs.mkdtempSync(path.join(out, 'staging-'));
    try {
      const next = path.join(staging, APP);
      const resources = path.join(next, 'Contents/Resources');
      fs.mkdirSync(path.join(next, 'Contents/MacOS'), { recursive: true });
      fs.mkdirSync(resources);
      fs.copyFileSync(path.join(out, 'build/debug/ApexDriverApp'), path.join(next, EXECUTABLE));
      const art = path.join(repo, 'branding/apexdriver');
      for (const icon of ['macOS/ApexDriver.icns', 'menu/ApexDriverTemplate.png', 'menu/ApexDriverTemplate@2x.png']) {
        fs.copyFileSync(path.join(art, icon), path.join(resources, path.basename(icon)));
      }
      fs.writeFileSync(path.join(resources, 'source-digest.txt'), from + '\n');
      fs.writeFileSync(path.join(next, 'Contents/Info.plist'), infoPlist);
      await command('/usr/bin/codesign', ['--force', '--options', 'runtime', '--timestamp=none',
        '--entitlements', path.join(repo, 'apex-driver/Resources/ApexDriver.entitlements'), '--sign', identity, next]);
      if (!current()) return;
      const open = (await runningApps()).filter(([, file]) => file === path.join(bundle, EXECUTABLE));
      for (const [pid] of open) await quit(pid, 5000);
      fs.rmSync(bundle, { recursive: true, force: true });
      fs.renameSync(next, bundle);
      // Back in the menu bar, not in front of what you're doing.
      if (open.length) await run('/usr/bin/open', ['-g', bundle, '--args', '--background']);
      say(open.length ? 'New version running.' : 'Ready. Open it from the sidebar.');
    } finally {
      fs.rmSync(staging, { recursive: true, force: true });
    }
  }

  async function buildHelper() {
    const from = digest(repo, sources.helper, identity);
    if (builtFrom(helperBundle()) === from) return;
    say('Building the computer-use helper…');
    await command('bash', ['computer-helper/spike/scripts/build-dev-helper.sh'], {
      env: { ...env, APEX_DECK_SIGN_IDENTITY: identity, APEX_SOURCE_DIGEST: from },
    });
  }

  async function buildBackend() {
    await command('cargo', backendBuild);
    if (staleBackend(repo)) say('New backend built. Open ApexDriver from the sidebar to switch to it.');
  }

  fs.mkdirSync(out, { recursive: true });
  const parts = { app: buildApp, helper: buildHelper, backend: buildBackend };
  const loop = reloader((name, current) => parts[name](current),
    (name, error) => warn(`[ApexDriver Dev] The ${name} didn't build: ${error.message} Save again to retry.`));
  const watchers = ['apex-driver', 'branding/apexdriver', 'computer-helper/spike', 'crates', '.'].map(dir =>
    fs.watch(path.join(repo, dir), { recursive: dir !== '.' }, (_, file) => { if (file) loop.change(affected(path.join(dir, file))); }));
  loop.change('app');
  loop.change('helper');
  let closing;
  return () => closing ??= (watchers.forEach(watcher => watcher.close()), stop.abort(), loop.close());
}

// ------------------------------------------------------------ opening (Electron's main process)

/**
 * The running backend, when it isn't the newest build of this checkout: `{ pid }`, else null.
 * It outlives the desktop, so it can be days old. daemon.json is written once, as it starts.
 */
export function staleBackend(repo, { dataDir = devTest.hmrFolder, files = fs } = {}) {
  try {
    const info = path.join(dataDir, 'daemon.json');
    const { pid } = JSON.parse(files.readFileSync(info, 'utf8'));
    const fresh = files.existsSync(path.join(dataDir, 'driver.sock')) &&
      files.statSync(info).mtimeMs >= files.statSync(devTest.hmrDaemon(repo)).mtimeMs;
    return Number.isInteger(pid) && pid > 1 && !fresh ? { pid } : null;
  } catch {
    return null;
  }
}

/** Whether `pid` is a Dev-HMR backend on the Dev-HMR data, from any checkout. Nothing else is ever stopped. */
export async function isDevBackend(pid, { dataDir = devTest.hmrFolder, execute = run } = {}) {
  try {
    const { stdout } = await execute('/bin/ps', ['-ww', '-o', 'command=', '-p', String(pid)]);
    return stdout.trim().endsWith(`/target/debug/apex-daemon-dev serve --data-dir ${dataDir}`);
  } catch {
    return false;
  }
}

/** What `installApexDriver` needs for the dev app. `ask` and `restart` come from main.mjs. */
export function devLauncher({ repo, page, dataDir, binary, ask, restart }) {
  const bundle = appBundle(repo);
  return {
    enabled: usesDevDriver({ dataDir, binary, repo }),
    page,
    bundle,
    // The icon shows at once, as in the installed Deck; the first build may still be running.
    present: async () => true,
    verify: () => signedApp(bundle, bundle + '/' + EXECUTABLE, requirement),
    async prepare(entry) {
      if (!devTest.hmrSelected({ platform: process.platform, packaged: false, dataDir, binary, repo })) return false;
      const stale = staleBackend(repo);
      if (stale) {
        if (!await isDevBackend(stale.pid)) return false;
        if (!await ask(entry)) return 'cancelled';
        await quit(stale.pid, 30_000);
        await restart();
      }
      // Another checkout's copy has the same bundle ID, and macOS would show that one instead.
      for (const [pid, file] of await runningApps()) if (file !== bundle + '/' + EXECUTABLE) await quit(pid, 5000);
      return true;
    },
  };
}
