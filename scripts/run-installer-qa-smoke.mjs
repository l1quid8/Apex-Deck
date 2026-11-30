// Run from the task checkout. Set APEX_DAEMON_BIN to an existing test-support Host fixture binary.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import electron from 'electron';

const repo = fileURLToPath(new URL('../', import.meta.url));
assert.equal(process.platform, 'darwin', 'This native desktop smoke runs on macOS.');
const daemon = path.resolve(process.env.APEX_DAEMON_BIN || path.join(repo, 'target/debug/apex-daemon-fixture'));
fs.accessSync(daemon, fs.constants.X_OK);
const temp = fs.mkdtempSync('/tmp/installer-qa-');
try {
  // Use the app's existing smoke entry point in a private copy of the shell.
  fs.cpSync(path.join(repo, 'desktop'), path.join(temp, 'desktop'), { recursive: true });
  fs.copyFileSync(path.join(repo, 'tests/helpers/installer-qa-smoke.mjs'), path.join(temp, 'desktop/smoke.mjs'));
  for (const directory of ['shared', 'third_party', 'node_modules']) {
    fs.symlinkSync(path.join(repo, directory), path.join(temp, directory), 'dir');
  }
  fs.copyFileSync(path.join(repo, 'package.json'), path.join(temp, 'package.json'));
  fs.mkdirSync(path.join(temp, 'project'));
  execFileSync(process.execPath, [path.join(repo, 'node_modules/vite/bin/vite.js'), 'build', '--logLevel', 'warn', '--outDir', path.join(temp, 'dist')], { cwd: repo, stdio: 'inherit' });
  const env = {
    ...process.env,
    TMPDIR: path.dirname(temp),
    APEX_DAEMON_BIN: daemon,
    APEX_DECK_DATA_DIR: path.join(temp, 'host'),
    APEX_DECK_SMOKE: '1',
    INSTALLER_QA_NODE: process.execPath,
  };
  for (const key of ['ELECTRON_RUN_AS_NODE', 'APEX_DECK_MULTI_HOST_ROOT', 'APEX_DECK_DEV_URL', 'APEX_DECK_ANSWERS_SMOKE']) delete env[key];
  // Route the test workspace through the normal remote-workspace transport.
  // The SSH fixture runs a second Host in the disposable project store.
  const hostsDir = env.APEX_DECK_DATA_DIR + '-desktop';
  fs.mkdirSync(hostsDir);
  fs.writeFileSync(path.join(hostsDir, 'hosts.json'), JSON.stringify({
    version: 1, last: 'local', windows: ['local'],
    hosts: [{ id: 'qa-host', name: 'QA fixture', ssh: 'qa-fixture', command: 'apex-daemon' }],
  }));
  const bin = path.join(temp, 'bin');
  fs.mkdirSync(bin);
  fs.writeFileSync(path.join(bin, 'ssh'), '#!/bin/sh\nexec "$APEX_DAEMON_BIN" --stdio --data-dir "$APEX_DECK_DATA_DIR-workspace"\n', {mode: 0o755});
  env.PATH = bin + path.delimiter + env.PATH;
  const result = spawnSync(electron, [temp], { env, stdio: 'inherit', timeout: 120000, killSignal: 'SIGKILL' });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    const log = path.join(temp, 'host/desktop-daemon.log');
    if (fs.existsSync(log)) console.error(fs.readFileSync(log, 'utf8'));
  }
  assert.equal(result.status, 0);
  assert.ok(fs.existsSync(path.join(temp, 'passed')), 'Electron exited before smoke completed');
} finally {
  fs.rmSync(temp, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
}
