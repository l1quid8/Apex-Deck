import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';
import { installApexDriver, installedPreview } from '../desktop/apexDriver.mjs';

function fixture(options = {}) {
  const frame = { url: 'app://deck/' };
  const event = { sender: { mainFrame: frame }, senderFrame: frame };
  const entry = { host: 'local', win: { id: 5, webContents: event.sender } };
  const windows = new Map([[5, entry]]);
  const handlers = new Map(), calls = [];
  installApexDriver({
    ipcMain: { handle: (name, fn) => handlers.set(name, fn) },
    deckWindow: () => entry, windows, enabled: true,
    verify: async () => { calls.push('verify'); return true; },
    execute: async (bin, args) => { calls.push([bin, ...args]); },
    ...options,
  });
  return { event, entry, calls, windows,
    available: handlers.get('apex-driver:available'),
    reveal: handlers.get('apex-driver:reveal') };
}

test('Preview launcher rechecks the signed app and only opens its fixed location', async () => {
  const { calls, event, available, reveal } = fixture();
  assert.equal(await available(event), true);
  assert.deepEqual(calls, ['verify']);
  assert.equal(await reveal(event), true);
  assert.deepEqual(calls, ['verify', 'verify', ['/usr/bin/open', '-g', '/Applications/ApexDriver.app']]);
});

test('unauthorized requests cannot probe or open the installation', async () => {
  for (const update of [
    f => { f.event.senderFrame = { url: 'app://deck/' }; },
    f => { f.event.senderFrame.url = 'https://example.org/'; },
    f => { f.entry.host = 'remote'; },
    f => { f.windows.clear(); },
    f => { f.entry.win.webContents = {}; },
    f => { f.event.senderFrame = null; },
  ]) {
    const f = fixture();
    update(f);
    assert.equal(await f.available(f.event), false);
    assert.equal(await f.reveal(f.event), false);
    assert.deepEqual(f.calls, []);
  }
  for (const f of [fixture({ enabled: false }), fixture({ deckWindow: () => null })]) {
    assert.equal(await f.available(f.event), false);
    assert.equal(await f.reveal(f.event), false);
    assert.deepEqual(f.calls, []);
  }
  const f = fixture();
  for (const value of [undefined, null, {}, { path: '/tmp/test', goal: 'open', grant: true }]) {
    assert.equal(await f.reveal(f.event, value), false);
    assert.equal(await f.available(f.event, value), false);
  }
  assert.deepEqual(f.calls, []);
});

test('only one open is in flight, and replacing the main frame invalidates a pending request', async () => {
  let finish;
  const f = fixture({ verify: () => new Promise(resolve => { finish = resolve; }) });
  const first = f.reveal(f.event);
  assert.equal(await f.reveal(f.event), false);
  f.event.sender.mainFrame = { url: 'app://deck/' };
  finish(true);
  assert.equal(await first, false);
  assert.deepEqual(f.calls, []);
});

test('missing, redirected, and incorrectly signed apps fail closed', async () => {
  const fail = async () => { throw new Error('unavailable'); };
  assert.equal(await installedPreview(fail, assert.fail), false);
  assert.equal(await installedPreview(async () => '/tmp/other', assert.fail), false);
  assert.equal(await installedPreview(async path => path, fail), false);
  const f = fixture({ verify: async () => false });
  assert.equal(await f.reveal(f.event), false);
  assert.deepEqual(f.calls, []);
  let command;
  const check = flags => installedPreview(async path => path, async (...args) => {
    if (args[1][0] === '--verify') { command = args; return; }
    return { stderr: `CodeDirectory v=20500 size=2751 flags=${flags} hashes=79+3` };
  });
  assert.equal(await check('0x10000(runtime)'), true);
  assert.equal(await check('0x10004(runtime,debug)'), false);
  assert.equal(await check('0x0(none)'), false);
  assert.equal(await check('unknown'), false);
  assert.match(command[1].join(' '), /!entitlement.*get-task-allow.*disable-library-validation.*dyld.*unsigned-executable/);
  assert.equal(command[0], '/usr/bin/codesign');
  assert.equal(command[1].at(-1), '/Applications/ApexDriver.app');
  assert.match(command[1].join(' '), /--strict .*dev\.apexdeck\.driver.*75N5HW62JH.*ApexDriverPreview/);
});

test('a checkout opens its own app from its own page, and asks before switching backends', async () => {
  let ready = true;
  const f = fixture({ page: 'http://localhost:5173/', bundle: '/r/target/driver-dev/ApexDriver Dev.app',
    present: async () => true, verify: async () => true, prepare: async entry => { f.calls.push(entry.host); return ready; } });
  assert.equal(await f.available(f.event), false, 'the packaged page is not the dev page');
  assert.equal(await f.reveal(f.event), false);
  f.event.senderFrame.url = 'http://localhost:5173/';
  assert.equal(await f.available(f.event), true);
  assert.equal(await f.reveal(f.event), true);
  assert.deepEqual(f.calls, ['local', ['/usr/bin/open', '-g', '/r/target/driver-dev/ApexDriver Dev.app']]);
  for (const [answer, result] of [['cancelled', true], [false, false]]) {
    f.calls.length = 0;
    ready = answer;
    assert.equal(await f.reveal(f.event), result);
    assert.deepEqual(f.calls, ['local'], 'nothing opens');
  }
});

test('preload offers only argument-free reveal and availability on Mac main frames', async () => {
  const source = readFileSync(new URL('../desktop/preload.cjs', import.meta.url), 'utf8');
  const calls = [];
  function load(platform, isMainFrame) {
    let bridge;
    vm.runInNewContext(source, {
      require: () => ({
        contextBridge: { exposeInMainWorld(_name, value) { bridge = value; } },
        ipcRenderer: { on() {}, sendSync() { return false; }, invoke: (...args) => calls.push(args) }, webFrame: {},
      }),
      window: { addEventListener() {} }, localStorage: { getItem: () => '' },
      process: { platform, isMainFrame },
    });
    return bridge.apexDriver;
  }
  assert.equal(load('linux', true), undefined);
  assert.equal(load('darwin', false), undefined);
  const api = load('darwin', true);
  assert.equal(await api.reveal({ goal: 'test' }), false);
  await api.available();
  await api.reveal();
  assert.deepEqual(calls, [['apex-driver:available'], ['apex-driver:reveal']]);
});
