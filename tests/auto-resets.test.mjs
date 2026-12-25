import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';
import { autoUseLine } from '../src/autoResets.ts';

test('a countdown runs to when Deck uses the credit, not to when it expires', () => {
  const auto = { enabled: true, leadSeconds: 300, notice: false, done: [{ provider: 'codex', credit: 'spent' }], results: [] };
  const credit = { id: 'a', granted_at: 0, expires_at: 20_000 };
  assert.deepEqual(autoUseLine(auto, 'codex', credit, 20_000 - 300 - 3909), { at: 19_700, text: 'Auto-uses in 01:05:09' });
  assert.equal(autoUseLine(auto, 'codex', credit, 19_700).text, 'Using now…');
  // Everything Deck won't use keeps the plain expiry countdown.
  assert.equal(autoUseLine({ ...auto, enabled: false }, 'codex', credit, 0), null);
  assert.equal(autoUseLine(undefined, 'codex', credit, 0), null);
  assert.equal(autoUseLine(auto, 'codex', { ...credit, id: 'spent' }, 0), null);
  assert.equal(autoUseLine(auto, 'claude_code', { ...credit, id: 'spent' }, 0)?.at, 19_700);
  assert.equal(autoUseLine(auto, 'codex', { id: 'b', granted_at: 0 }, 0), null);
});

const page = `
import React from 'react';
import { createRoot } from 'react-dom/client';
import '/src/styles.css';
import '/src/appearance-studio.css';
import '/src/phone/phone.css';
import '/src/phone/composer-panel.css';
import { QuickResets } from '/src/PlanResets.tsx';
import { PhoneResets } from '/src/phone/PhoneResets.tsx';
import { AutoResetNotices } from '/src/AutoResetNotices.tsx';
const now = Math.floor(Date.now() / 1000);
window.calls = [];
let state = { enabled: true, leadSeconds: 300, notice: true, done: [], results: [{ id: 'r1', provider: 'codex', kind: 'used', text: 'Codex reset used automatically, 5 min before it expired.' }] };
let heard = () => {};
const save = (next) => { state = { ...state, ...next }; heard(); return Promise.resolve(state); };
const backend = {
  supports: (name) => name === 'auto_resets_v1',
  autoResetsGet: async () => state,
  autoResetsSet: async (enabled) => { window.calls.push(['set', enabled]); return save({ enabled, notice: false }); },
  autoResetsSeen: async (notice, results) => { if (window.full) throw new Error('disk full'); window.calls.push(['seen', notice, results]); return save({ notice: state.notice && !notice, results: state.results.filter(r => !results.includes(r.id)) }); },
  onAutoResetsChanged: async (cb) => { heard = cb; return () => {}; },
};
const old = { supports: () => false, autoResetsGet: async () => { window.calls.push(['old host asked']); throw new Error('unknown command'); } };
const credits = { available: 2, credits: [{ id: 'a', title: 'Full reset', granted_at: 0, expires_at: now + 14709 }, { id: 'b', title: 'Forever', granted_at: 0 }] };
const shared = { credits, windows: [], provider: 'Codex', tool: 'codex', use: async () => 'reset' };
const e = React.createElement;
createRoot(document.getElementById('root')).render(e('div', null,
  e('div', { id: 'desk', style: { width: 320, display: 'flex', flexWrap: 'wrap' } }, e(QuickResets, { ...shared, backend })),
  e('div', { id: 'phone', className: 'ph-app', style: { width: 380 } }, e(PhoneResets, { ...shared, backend, offline: '' })),
  e('div', { id: 'old', style: { width: 320 } }, e(QuickResets, { ...shared, backend: old })),
  e('div', { className: 'toasts' }, e(AutoResetNotices, { card: 'toast', hosts: [{ id: 'local', name: 'PC', backend }, { id: 'old', name: 'Old', backend: old }] }))));
`;

test('the switch, countdown, notice and result work on desktop and phone', { timeout: 120_000 }, async () => {
  const dir = await mkdtemp(path.join(os.tmpdir(), 'deck-auto-resets-'));
  const server = await createServer({
    configFile: false, cacheDir: path.join(dir, 'vite'), server: { host: '127.0.0.1', port: 0 }, logLevel: 'error',
    plugins: [{
      name: 'auto-resets-page',
      resolveId: (id) => id === '/auto-resets-page.js' ? id : undefined,
      load: (id) => id === '/auto-resets-page.js' ? page : undefined,
      configureServer: (s) => { s.middlewares.use('/auto-resets', async (_req, res) => { res.setHeader('content-type', 'text/html'); res.end(await s.transformIndexHtml('/auto-resets', '<div id="root"></div><script type="module" src="/auto-resets-page.js"></script>')); }); },
    }],
  });
  try {
    await server.listen();
    const url = `http://127.0.0.1:${server.httpServer.address().port}/auto-resets`;
    const main = path.join(dir, 'main.cjs');
    await writeFile(main, `
const { app, BrowserWindow } = require('electron');
app.whenReady().then(async () => {
  const win = new BrowserWindow({ width: 900, height: 800, show: false, webPreferences: { backgroundThrottling: false } });
  try {
    await win.loadURL(${JSON.stringify(url)});
    const out = await win.webContents.executeJavaScript(${JSON.stringify(`(async () => {
      const wait = async (check, what) => { for (let i = 0; i < 300; i++) { if (check()) return; await new Promise(r => setTimeout(r, 50)); } throw new Error('Timed out: ' + what + ' | ' + document.body.innerText); };
      const $ = (q) => document.querySelector(q);
      const button = (words, inside = document) => [...inside.querySelectorAll('button')].find(b => b.textContent === words);
      await wait(() => $('.auto-reset-notice.first'), 'the notice');
      const out = { notices: $('.toasts').innerText };
      $('#desk .quick-resets-trigger').click(); $('#phone .ph-srow').click(); $('#old .quick-resets-trigger').click();
      await wait(() => $('#desk .reset-auto') && $('#phone .ph-reset-auto'), 'both switches');
      out.desk = $('#desk').innerText; out.phone = $('#phone').innerText; out.old = $('#old').innerText;
      window.full = true;
      button('Got it', $('.auto-reset-notice:not(.first)')).click();
      await wait(() => $('.auto-reset-notice[role=alert]'), 'the failed save');
      out.problem = $('.auto-reset-notice[role=alert]').innerText;
      button('Got it', $('.auto-reset-notice[role=alert]')).click();
      await wait(() => !$('.auto-reset-notice[role=alert]'), 'the failed save to go');
      window.full = false;
      button('Got it', $('.auto-reset-notice:not(.first)')).click();
      await wait(() => !document.body.innerText.includes('used automatically'), 'the result to go');
      $('#phone [role=switch]').click();
      await wait(() => !$('#desk [role=switch]').checked, 'the desktop switch to follow the phone');
      out.off = $('#desk').innerText; out.noticeLeft = Boolean($('.auto-reset-notice'));
      $('#desk [role=switch]').click();
      await wait(() => $('#phone [role=switch]').getAttribute('aria-checked') === 'true', 'the phone switch to follow the desktop');
      out.calls = window.calls;
      return out;
    })()`)});
    console.log('RESULT ' + JSON.stringify(out));
    app.exit(0);
  } catch (error) { console.error(error); app.exit(1); }
});`);
    const result = await runElectronScenario(electron, main, dir, { timeoutMs: 45000 });
    assert.equal(result.code, 0, result.output);
    const out = JSON.parse(result.output.split('RESULT ')[1].split('\n')[0]);
    assert.match(out.notices, /Deck now uses banked resets before they expire/);
    assert.match(out.notices, /with 5 minutes left, Deck uses it for you/);
    assert.match(out.notices, /Codex reset used automatically, 5 min before it expired\./);
    for (const side of [out.desk, out.phone]) {
      assert.match(side, /Auto-uses in 0[34]:\d\d:\d\d/);
      assert.match(side, /Expires \w+, /);
      assert.match(side, /Never expires/);
      assert.match(side, /Use resets before they expire/);
      assert.match(side, /Uses one 5 minutes before it would be lost\. Applies to this computer\./);
    }
    assert.match(out.problem, /Couldn't save that: disk full/);
    assert.match(out.old, /Expires in 0[34]:/);
    assert.doesNotMatch(out.old, /Auto-uses|before they expire/);
    assert.match(out.off, /Expires in 0[34]:/);
    assert.equal(out.noticeLeft, false);
    assert.deepEqual(out.calls, [['seen', false, ['r1']], ['set', false], ['set', true]]);
  } finally {
    await server.close();
    await rm(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
});
