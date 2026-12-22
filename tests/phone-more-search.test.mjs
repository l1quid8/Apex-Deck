import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';
import { getSpeech } from '../src/personalSpeech.ts';

test('leaving dictation before native permission resolves never starts capture', async () => {
  const previous = globalThis.Capacitor;
  const permission = Promise.withResolvers();
  const actions = [];
  globalThis.Capacitor = { Plugins: { SpeechRecognition: {
    requestPermissions: () => permission.promise, available: () => ({ available: true }),
    addListener: () => ({ remove() {} }), start() { actions.push('start'); }, stop() { actions.push('stop'); },
  } } };
  try {
    const request = new AbortController();
    const pending = getSpeech().listen(() => {}, request.signal);
    request.abort();
    permission.resolve({ speechRecognition: 'granted' });
    assert.equal(await pending, '');
    assert.deepEqual(actions, []);
  } finally {
    if (previous) globalThis.Capacitor = previous; else delete globalThis.Capacitor;
  }
});

test('native speech ignores empty partials and serializes cleanup before a restart', async () => {
  const previous = globalThis.Capacitor;
  const order = [];
  const removeGate = Promise.withResolvers();
  let partialCb;
  let resolveFirst;
  let startCount = 0;
  globalThis.Capacitor = { Plugins: { SpeechRecognition: {
    requestPermissions: async () => ({ speechRecognition: 'granted' }),
    available: async () => ({ available: true }),
    addListener: async (_event, callback) => {
      const id = ++startCount;
      order.push(`add:${id}`);
      partialCb = callback;
      return {
        remove: async () => {
          order.push(`remove-start:${id}`);
          if (id === 1) await removeGate.promise;
          order.push(`remove-end:${id}`);
        },
      };
    },
    start: () => {
      const id = startCount;
      order.push(`start:${id}`);
      if (id === 1) return new Promise(resolve => { resolveFirst = resolve; });
      return Promise.resolve({ matches: ['second'] });
    },
    stop: async () => { order.push('stop'); resolveFirst?.({ matches: [] }); },
  } } };
  try {
    const speech = getSpeech();
    const partials = [];
    const firstAbort = new AbortController();
    const first = speech.listen(text => partials.push(text), firstAbort.signal);
    await new Promise(resolve => setImmediate(resolve));
    partialCb({ matches: ['hello'] });
    partialCb({ matches: ['   '] });
    partialCb({ matches: [''] });
    assert.deepEqual(partials, ['hello'], 'empty/whitespace partials do not overwrite transcript');
    firstAbort.abort();
    await new Promise(resolve => setImmediate(resolve));
    const second = speech.listen(() => {});
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(order.includes('add:2'), false, 'second session waits until first cleanup finishes');
    removeGate.resolve();
    assert.equal(await first, 'hello');
    assert.equal(await second, 'second');
    assert.ok(order.indexOf('remove-end:1') < order.indexOf('add:2'));
  } finally {
    if (previous) globalThis.Capacitor = previous; else delete globalThis.Capacitor;
  }
});

const fixture = `<div id="root"></div><script type="module">
  import React from 'react';
  import { createRoot } from 'react-dom/client';
  import { PhoneMore } from '/src/phone/PhoneMore.tsx';
  window.calls = []; window.stops = 0; window.moreOpens = []; window.codeHolds = 0;
  window.Capacitor = { Plugins: { SpeechRecognition: {
    requestPermissions: async () => ({ speechRecognition: 'granted' }), available: async () => ({ available: true }),
    addListener: async (_, callback) => { window.said = text => callback({ matches: [text] }); return { remove() {} }; },
    start: () => new Promise(resolve => { window.finish = resolve; }),
    stop: () => { window.stops++; window.finish({ matches: [] }); },
  } } };
  const hosts = ['Mac','Server','Offline'].map(name => ({
    machine: { id: name, name }, supports: cap => cap === 'search_v1',
    connection: { get: () => ({ status: { kind: name === 'Offline' ? 'disconnected' : 'connected' } }) },
    backend: { ptyList: async () => {
      if (name === 'Offline') throw new Error('offline');
      return [{ id: 'alive', state: 'running' }, { id: 'done', state: 'exited' }];
    }, call: async (cmd, args) => {
      window.calls.push({ name, cmd, args });
      if (cmd !== 'search') return null;
      const message = name === 'Server';
      const hit = { kind: message ? 'message' : 'thread', title: 'Release', roomTitle: 'Release', snippet: message ? 'The release is ready' : 'Release', ranges: message ? [[4,11]] : [[0,7]],
        target: message ? { type: 'message', room: 'shared-id', roomKind: 'work', originSeq: 12, seq: 12, speaker: 'You' } : { type: 'room', room: 'shared-id', roomKind: 'work' } };
      return { hits: [hit], totals: { [hit.kind]: { count: 1, exact: true } }, skipped: [], tookMs: 1 };
    } },
  }));
  const root = createRoot(document.querySelector('#root'));
  window.closeMore = () => root.unmount();
  root.render(React.createElement(PhoneMore, { hosts, agentCount: 3, taskCount: 2, taskAttention: true,
    covered: false, terminalNeedsAnswer: false, onOpen: item => window.moreOpens.push(item), onCodeHold: () => { window.codeHolds++; },
    onOpenSearchHit: hit => { window.chosen = hit; } }));
</script>`;

async function scenario(url) {
  const { app, BrowserWindow } = require('electron');
  const assert = require('node:assert/strict');
  await app.whenReady();
  const win = new BrowserWindow({ show: false, width: 375, height: 700, webPreferences: { backgroundThrottling: false } });
  const run = fn => win.webContents.executeJavaScript(`(${fn.toString()})()`);
  async function wait(predicate) {
    for (let i = 0; i < 200; i++) {
      if (await run(predicate)) return;
      await new Promise(resolve => setTimeout(resolve, 25));
    }
    throw Error('Timed out on ' + predicate + '\n' + await run(() => document.body.innerText));
  }
  try {
    await win.loadURL(url);
    await wait(() => document.querySelectorAll('.ph-more-tile').length === 7);
    const moreLayout = await run(() => {
      const search = document.querySelector('.ph-more-search').getBoundingClientRect();
      const grid = document.querySelector('.ph-more-grid').getBoundingClientRect();
      return { searchTop: search.top, searchBottom: search.bottom, searchLeft: search.left, searchRight: search.right, gridTop: grid.top, gridLeft: grid.left, gridRight: grid.right };
    });
    assert.ok(moreLayout.searchBottom <= moreLayout.gridTop, 'More search bar renders above the tiles');
    assert.ok(Math.abs(moreLayout.searchLeft - moreLayout.gridLeft) <= 1 && Math.abs(moreLayout.searchRight - moreLayout.gridRight) <= 1, 'More search bar aligns horizontally with the tile grid');
    assert.match(await run(() => document.body.innerText), /2 waiting for you/);
    await wait(() => document.querySelector('.ph-more-cyan').innerText.includes('2 open terminals'));
    await run(() => document.querySelector('.ph-more-cyan').click());
    assert.deepEqual(await run(() => window.moreOpens), ['code']);
    await run(() => {
      const code = document.querySelector('.ph-more-cyan');
      code.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
      setTimeout(() => {
        code.dispatchEvent(new PointerEvent('pointerup', { bubbles: true }));
        code.click();
      }, 550);
    });
    await wait(() => window.codeHolds === 1);
    assert.deepEqual(await run(() => window.moreOpens), ['code'], 'holding opens the switcher without also opening Code');
    await run(() => document.querySelector('input[type=search]').focus());
    await win.webContents.insertText('release');
    await wait(() => document.querySelectorAll('.ph-more-hit').length === 2);
    const requests = await run(() => window.calls.filter(call => call.cmd === 'search'));
    assert.deepEqual(requests.map(call => call.name).sort(), ['Mac','Server']);
    assert.deepEqual(requests[0].args.kinds, ['thread', 'message']);
    assert.equal(await run(() => document.querySelector('[aria-label="Messages"] mark').textContent), 'release');
    assert.match(await run(() => document.body.innerText), /Offline is offline/);
    await run(() => document.querySelector('[aria-label="Messages"] .ph-more-hit').click());
    assert.deepEqual(await run(() => [window.chosen.machineId, window.chosen.target.room, window.chosen.target.originSeq]), ['Server','shared-id',12]);
    await run(() => document.querySelector('[aria-label="Dictate search"]').click());
    await wait(() => typeof window.finish === 'function');
    assert.ok(await run(() => Boolean(document.querySelector('.ph-more-mic[aria-label="Stop dictation"] rect'))), 'More search mic switches to Stop square while listening');
    await run(() => window.said('different query'));
    await wait(() => window.calls.some(call => call.cmd === 'search' && call.args.query === 'different query'));
    await run(() => window.said('   '));
    await new Promise(resolve => setTimeout(resolve, 60));
    assert.equal(await run(() => document.querySelector('input[type=search]').value), 'different query', 'empty partial does not wipe dictated search');
    await run(() => window.closeMore());
    await wait(() => window.stops === 1 && window.calls.filter(call => call.cmd === 'search_cancel').length === 2);
  } finally { win.destroy(); }
}

test('More searches paired machines, opens the matching host, and stops its microphone on leaving', { timeout: 120000 }, async () => {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'apex-phone-more-search-'));
  const server = await createServer({ configFile: false, cacheDir: path.join(temp, 'cache'), server: { host: '127.0.0.1', port: 0 }, logLevel: 'error', plugins: [{ name: 'more-search-fixture', configureServer(s) {
    s.middlewares.use('/__more_search', async (_req, res) => {
      res.setHeader('Content-Type', 'text/html'); res.end(await s.transformIndexHtml('/__more_search', fixture));
    });
  } }] });
  try {
    await server.listen();
    const url = `http://localhost:${server.httpServer.address().port}/__more_search`;
    const main = path.join(temp, 'main.cjs');
    await writeFile(main, `(${scenario.toString()})(${JSON.stringify(url)}).then(() => require('electron').app.exit(0), error => { console.error(error); require('electron').app.exit(1); });`);
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 45000 });
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); await rm(temp, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); }
});
