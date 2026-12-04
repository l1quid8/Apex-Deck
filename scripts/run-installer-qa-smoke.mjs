// Run from the task checkout. Set APEX_DAEMON_BIN to an existing test-support Host fixture binary.
import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import electron from 'electron';
import { waitForSocket } from '../desktop/sidecar.mjs';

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
  // Electron normally starts a persistent shared sidecar. Own this fixture
  // process instead so it exits even if Electron fails or the runner dies.
  const host = spawn(daemon, ['serve', '--exit-on-stdin-close', '--data-dir', env.APEX_DECK_DATA_DIR], {
    env, stdio: ['pipe', 'ignore', 'inherit'],
  });
  let failure;
  host.once('error', error => { failure = error; });
  const closed = new Promise(resolve => host.once('close', resolve));
  try {
    const ready = await Promise.race([
      waitForSocket(path.join(env.APEX_DECK_DATA_DIR, 'daemon.sock')),
      closed.then(() => false),
    ]);
    if (failure) throw failure;
    assert.ok(ready, 'Fixture Host did not start');
    const result = spawnSync(electron, [temp], { env, stdio: 'inherit', timeout: 120000, killSignal: 'SIGKILL' });
    if (result.error) throw result.error;
    assert.equal(result.status, 0);
    assert.ok(fs.existsSync(path.join(temp, 'passed')), 'Electron exited before smoke completed');
  } finally {
    host.stdin.end();
    const deadline = setTimeout(() => host.kill('SIGKILL'), 5000);
    try { await closed; } finally { clearTimeout(deadline); }
  }
} finally {
  fs.rmSync(temp, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
}
