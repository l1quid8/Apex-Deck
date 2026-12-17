import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';

/** Loads the preload for one platform and returns what the window would see. */
function bridgeOn(platform) {
  let bridge;
  const ipc = { on() {}, removeListener() {}, sendSync: () => ({}), invoke: async () => ({}) };
  vm.runInNewContext(fs.readFileSync(new URL('../desktop/preload.cjs', import.meta.url), 'utf8'), {
    require: () => ({
      contextBridge: { exposeInMainWorld(_name, value) { bridge = value; } },
      ipcRenderer: ipc,
      webFrame: {},
      webUtils: { getPathForFile: () => '' },
    }),
    window: { addEventListener() {} },
    localStorage: { getItem: () => '' },
    process: { platform },
    Date,
  });
  return bridge;
}

test('Windows gets the voice bridge too, so local calls can start there', () => {
  const windows = bridgeOn('win32');
  for (const name of ['status', 'install', 'cancelInstall', 'start', 'warm', 'stop', 'onProgress', 'onSuspend'])
    assert.equal(typeof windows.voice[name], 'function', `voice.${name}`);
  // The rest of the bridge must survive the change.
  assert.equal(typeof windows.clipboard.writeText, 'function');
  assert.equal(typeof windows.daemon.connect, 'function');
});

test('macOS keeps the same voice bridge', () => {
  assert.equal(typeof bridgeOn('darwin').voice.start, 'function');
});

test('Windows settings and composer keep their voice entries', () => {
  const settings = fs.readFileSync(new URL('../src/SettingsPage.tsx', import.meta.url), 'utf8');
  const row = settings.split('\n').find((line) => line.includes('Voice & call settings'));
  assert.ok(row, 'the Calls link row exists');
  assert.doesNotMatch(row, /isWindows/, 'the row is no longer Mac-only');
  assert.doesNotMatch(settings, /ids\.delete\('calls'\)/, 'the Calls section stays listed on Windows');
  for (const file of ['../src/AssistantEditor.tsx', '../src/ChatPane.tsx']) {
    const text = fs.readFileSync(new URL(file, import.meta.url), 'utf8');
    assert.doesNotMatch(text, /!isWindows/, `${file} keeps its voice controls everywhere`);
  }
});
