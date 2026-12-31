import assert from 'node:assert/strict';
import test from 'node:test';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('DeviceMatch submits one typed choice per step and keeps matching separate until desktop confirmation', { timeout: 120_000 }, async () => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'alfred-device-match-'));
  const page = `
    import React from 'react';
    import { createRoot } from 'react-dom/client';
    import '/src/styles.css';
    import '/src/phone/phone.css';
    import { DeviceMatch } from '/src/alfred/DeviceMatch.tsx';
    const root = createRoot(document.getElementById('root'));
    const f = window.fixture = { calls: [], pending: false, view: 'choose', mount() {
      const common = { machine: f.machine ?? 'mac', deviceName: 'A long Studio Mac name', phoneName: 'iPhone', attemptId: f.attemptId ?? 'attempt-1', pending: f.pending,
        onIntent: intent => f.calls.push(intent) };
      const props = f.view === 'choose' ? { ...common, audience: 'phone', step: 'choose', challenges: f.challenges ?? ['004321', '700008', '123450'] }
        : f.view === 'waiting' ? { ...common, audience: 'phone', step: 'waiting' }
        : f.view === 'number' ? { ...common, audience: 'desktop', step: 'show-number', code: '004321' }
        : { ...common, audience: 'desktop', step: 'confirm', code: f.code ?? '004321' };
      root.render(React.createElement(DeviceMatch, props));
    } };
    f.mount(); window.ready = true;
  `;
  const server = await createServer({
    configFile: false, cacheDir: path.join(dir, 'vite'), server: { host: '127.0.0.1', port: 0 }, logLevel: 'error',
    plugins: [{ name: 'alfred-device-match-test', configureServer(vite) {
      vite.middlewares.use('/device-match', async (_req, res) => {
        res.setHeader('content-type', 'text/html');
        res.end(await vite.transformIndexHtml('/device-match', '<div id="root"></div><script type="module">' + page + '</script>'));
      });
    } }],
  });
  try {
    await server.listen();
    const main = path.join(dir, 'main.cjs');
    await fs.writeFile(main, `
      const { app, BrowserWindow } = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => {
        const win = new BrowserWindow({ show: false, width: 420, height: 800, webPreferences: { backgroundThrottling: false } });
        const run = fn => win.webContents.executeJavaScript('(' + fn.toString() + ')()');
        const wait = async fn => { for (let i = 0; i < 300; i++) { if (await run(fn)) return; await new Promise(r => setTimeout(r, 20)); } throw Error('Timeout: ' + await run(() => document.body.innerText)); };
        const clickTwice = label => win.webContents.executeJavaScript('(()=>{const b=[...document.querySelectorAll("button")].find(b=>b.getAttribute("aria-label")===' + JSON.stringify(label) + '||b.textContent.trim()===' + JSON.stringify(label) + ');if(!b)throw Error("Missing button: "+' + JSON.stringify(label) + ');b.dispatchEvent(new MouseEvent("click",{bubbles:true}));b.dispatchEvent(new MouseEvent("click",{bubbles:true}));})()');
        try {
          await win.loadURL('http://127.0.0.1:${server.httpServer?.address?.()?.port ?? 0}/device-match');
          await wait(() => window.ready && !!document.querySelector('.device-match-number'));
          assert.equal(await run(() => document.querySelectorAll('.device-match-number').length), 3);
          assert.match(await run(() => document.body.innerText), /004 321/);
          await clickTwice('Number 1: 0 0 4 3 2 1');
          await wait(() => window.fixture.calls.length === 1);
          assert.deepEqual(await run(() => window.fixture.calls), [{ attemptId: 'attempt-1', step: 'choose', choice: '004321' }]);
          await run(() => { window.fixture.calls = []; window.fixture.attemptId = 'attempt-2'; window.fixture.challenges = ['123456', '123456', '012345']; window.fixture.mount(); });
          await wait(() => !!document.querySelector('.device-match [role=alert]'));
          assert.equal(await run(() => document.querySelector('.pairing-art').getAnimations({subtree:true}).length), 0, 'invalid numbers show no activity');
          assert.deepEqual(await run(() => [...document.querySelectorAll('.device-match-number')].map(b => b.disabled)), [true, true, true]);
          await clickTwice('None of these');
          await wait(() => window.fixture.calls.length === 1);
          assert.deepEqual(await run(() => window.fixture.calls), [{ attemptId: 'attempt-2', step: 'choose', choice: 'none' }]);
          await run(() => { window.fixture.calls = []; window.fixture.challenges = undefined; window.fixture.view = 'waiting'; window.fixture.mount(); });
          await wait(() => [...document.querySelectorAll('button')].some(b => b.textContent.trim() === 'Cancel'));
          await clickTwice('Cancel');
          await wait(() => window.fixture.calls.length === 1);
          assert.deepEqual(await run(() => window.fixture.calls), [{ attemptId: 'attempt-2', step: 'waiting', choice: 'cancel' }]);
          await run(() => { window.fixture.calls = []; window.fixture.view = 'number'; window.fixture.mount(); });
          await wait(() => document.querySelector('.device-match-code'));
          assert.match(await run(() => document.body.innerText), /004 321/);
          assert.match(await run(() => document.body.innerText), /Tap this number in Deck on your iPhone/);
          await clickTwice('Later');
          await wait(() => window.fixture.calls.length === 1);
          assert.deepEqual(await run(() => window.fixture.calls), [{ attemptId: 'attempt-2', step: 'show-number', choice: 'later' }]);
          await run(() => { window.fixture.calls = []; window.fixture.view = 'confirm'; window.fixture.mount(); });
          await wait(() => [...document.querySelectorAll('button')].some(b => b.textContent.trim() === 'Yes, that was me'));
          assert.match(await run(() => document.body.innerText), /share your chat and let Alfred work on this Mac/);
          await clickTwice('Yes, that was me');
          await wait(() => window.fixture.calls.length === 1);
          assert.deepEqual(await run(() => window.fixture.calls), [{ attemptId: 'attempt-2', step: 'confirm', choice: 'yes' }]);
          await run(() => { window.fixture.calls = []; window.fixture.attemptId = 'attempt-3'; window.fixture.code = '12x456'; window.fixture.machine = 'pc'; window.fixture.mount(); });
          await wait(() => !!document.querySelector('.device-match [role=alert]'));
          assert.equal(await run(() => document.querySelector('.pairing-art').dataset.machine), 'pc');
          assert.equal(await run(() => document.querySelector('.device-match .primary').disabled), true);
          await clickTwice('No');
          await wait(() => window.fixture.calls.length === 1);
          assert.deepEqual(await run(() => window.fixture.calls), [{ attemptId: 'attempt-3', step: 'confirm', choice: 'no' }]);
          await run(() => { window.fixture.calls = []; window.fixture.attemptId = 'attempt-4'; window.fixture.pending = true; window.fixture.code = '012345'; window.fixture.mount(); });
          await wait(() => document.querySelector('.device-match-digits')?.textContent === '012 345');
          assert.equal(await run(() => document.querySelectorAll('.device-match button:enabled').length), 0);
          app.exit(0);
        } catch (error) { console.error(error.stack || error); app.exit(1); }
      });
    `);
    const result = await runElectronScenario(electron, main, dir, { timeoutMs: 50_000 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    await fs.rm(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
});
