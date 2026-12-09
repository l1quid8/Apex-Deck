import test from 'node:test';
import assert from 'node:assert/strict';
import { electronApp, ensureVerifiableSignature } from '../desktop/devElectronSignature.mjs';

const exe = '/repo/node_modules/electron/dist/Electron.app/Contents/MacOS/Electron';

test('finds the Electron .app on macOS only', () => {
  assert.equal(electronApp(exe, 'darwin'), '/repo/node_modules/electron/dist/Electron.app');
  assert.equal(electronApp(exe, 'linux'), null);
  assert.equal(electronApp('/usr/bin/electron', 'darwin'), null);
});

function fake(results) {
  const calls = [];
  const run = (cmd, args) => { calls.push(args.join(' ')); return results.shift(); };
  return { run, calls };
}

test('leaves an already verifiable app alone', () => {
  const { run, calls } = fake([{ status: 0 }]);
  assert.equal(ensureVerifiableSignature('/x/Electron.app', run), 'valid');
  assert.deepEqual(calls, ['--verify /x/Electron.app']);
});

test('re-signs ad hoc when verification fails, then checks again', () => {
  const { run, calls } = fake([{ status: 1 }, { status: 0, stderr: '' }, { status: 0 }]);
  assert.equal(ensureVerifiableSignature('/x/Electron.app', run), 'resigned');
  assert.deepEqual(calls, ['--verify /x/Electron.app', '--force --deep --sign - /x/Electron.app', '--verify /x/Electron.app']);
});

test('reports a failed re-sign without throwing', () => {
  const { run } = fake([{ status: 1 }, { status: 1, stderr: 'no permission' }]);
  assert.equal(ensureVerifiableSignature('/x/Electron.app', run), 'failed');
});

test('skips when there is no app', () => {
  assert.equal(ensureVerifiableSignature(null, () => { throw new Error('ran'); }), 'skipped');
});
