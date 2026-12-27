// `npm run desktop:dev`: the Vite dev server, and Electron pointed at it.

import { execFileSync, spawn } from 'node:child_process';
import electron from 'electron';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import fs from 'node:fs';
import * as devTest from './dev-test/profile.mjs';
import { createServer } from 'vite';
import { developmentDataDir, developmentHostDataDir } from './sidecar.mjs';
import { electronApp, ensureVerifiableSignature } from './devElectronSignature.mjs';
import { startDriverDev, usesDevDriver } from './driverDev.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
if (process.platform === 'win32') {
  execFileSync('cargo', ['build', '-p', 'apex-computer-helper-windows', '--features', 'dev-computer-use'], { cwd: repo, stdio: 'inherit' });
}
const server = await createServer();
await server.listen();
const url = server.resolvedUrls.local[0];
const env = { ...process.env, APEX_DECK_DEV_URL: url };
// When APEX_DECK_DATA_DIR is explicitly set or APEX_DECK_USE_LIVE_DAEMON=1 is
// requested, connect directly to that data directory / live daemon socket so
// development can test against real assistants and settings. Otherwise,
// keep the dev host socket separate from an installed service.
const rawDataDir = process.env.APEX_DECK_DATA_DIR?.trim();
const explicitDataDir = rawDataDir ? path.resolve(rawDataDir) : undefined;
const attachLive = process.env.APEX_DECK_USE_LIVE_DAEMON === '1' || Boolean(explicitDataDir);
env.APEX_DECK_DATA_DIR = attachLive
  ? (explicitDataDir || developmentDataDir(repo, env))
  : developmentHostDataDir(developmentDataDir(repo, env));
// On macOS and Windows, default `npm run desktop:dev` uses the separate unprivileged Dev-HMR
// store and debug-only `apex-daemon-dev` backend, leaving Stable, Nightly, and
// the protected Dev Test store untouched.
const hmrBin = devTest.hmrDaemon(repo);
const useHmr = !attachLive || explicitDataDir === devTest.hmrFolder;
if (process.platform === 'win32' && useHmr) {
  devTest.prepareWindowsHmr();
  if (!devTest.hmrSelected({ platform: process.platform, packaged: false, dataDir: devTest.hmrFolder, binary: hmrBin, repo })) {
    throw new Error('Dev-HMR requires the isolated test store and local debug daemon.');
  }
}
if (['darwin', 'win32'].includes(process.platform) && fs.existsSync(hmrBin) && useHmr) {
  env.APEX_DECK_DATA_DIR = devTest.hmrFolder;
  env.APEX_DAEMON_BIN = hmrBin;
} else if (process.platform === 'darwin' && fs.existsSync(devTest.daemon) &&
    explicitDataDir === devTest.folder) {
  env.APEX_DECK_DATA_DIR = devTest.folder;
  env.APEX_DAEMON_BIN = devTest.daemon;
}
ensureVerifiableSignature(electronApp(electron));
// The sidebar's ApexDriver icon opens the app built from this checkout (driverDev.mjs).
let stopDriver;
if (usesDevDriver({ dataDir: env.APEX_DECK_DATA_DIR, binary: env.APEX_DAEMON_BIN, repo })) stopDriver = startDriverDev(repo);
const app = spawn(electron, ['.'], { stdio: 'inherit', env });
if (stopDriver) {
  for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) {
    process.once(signal, () => {
      void stopDriver();
      app.kill(signal);
    });
  }
  app.once('error', () => { void stopDriver(); });
}
app.on('exit', async (code) => {
  await stopDriver?.();
  await server.close();
  process.exit(code ?? 0);
});
