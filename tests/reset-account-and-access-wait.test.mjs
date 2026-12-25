import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, writeFile, rm } from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// Every reset here is a stub that records what it was asked for. None reaches a provider.
const fixture = `
import React from 'react';
import { createRoot } from 'react-dom/client';
import { BotSheet } from '/src/phone/PhoneApp.tsx';
import { PhoneResets } from '/src/phone/PhoneResets.tsx';
import { QuickResets } from '/src/PlanResets.tsx';
import { heldAccess, holdAccess } from '/src/accessChange.ts';
import { withPhoneChange } from '/src/phoneRules.ts';
import '/src/styles.css';
import '/src/phone/phone.css';
const e = React.createElement;
const root = createRoot(document.getElementById('root'));
const at = Math.floor(Date.now() / 1000);
// Claude's credit ids can be the same for both accounts, so only the mark tells them apart.
const creditsOf = account => ({ available: 1, account, credits: [{ id: 'same', title: 'Reset', granted_at: at, expires_at: at + 7200 }] });
const check = (ok, what) => { if (!ok) throw Error(what); };
const wait = async (fn, what) => { for (let i = 0; i < 400; i++) { if (fn()) return; await new Promise(r => setTimeout(r, 20)); } throw Error('Timed out: ' + what + ' | ' + document.body.innerText); };
const button = text => [...document.querySelectorAll('button')].find(b => b.textContent.trim() === text);
const backend = { supports: () => false };

async function resetsKeepTheirAccount(Component, trigger, name) {
  const asked = [];
  const show = account => root.render(e(Component, { key: name, credits: creditsOf(account), windows: [], provider: 'Claude', tool: 'claude_code', backend, offline: '',
    use: async (credit, mark) => { asked.push([credit?.id, mark]); throw Error('another account is signed in now.'); } }));
  show('first');
  await wait(() => document.querySelector(trigger), name + ' row');
  document.querySelector(trigger).click();
  await wait(() => button('Use'), name + ' credit');
  button('Use').click();
  await wait(() => button('Use reset'), name + ' question');
  show('second');
  await new Promise(r => setTimeout(r, 60));
  check(button('Use reset'), name + ' question stays open');
  button('Use reset').click();
  await wait(() => document.body.innerText.includes('another account is signed in now.'), name + ' refusal shown');
  await wait(() => button('Use') && !button('Use reset'), name + ' question closes and the credits show again');
  button('Use').click();
  await wait(() => button('Use reset'), name + ' second question');
  button('Use reset').click();
  await wait(() => asked.length === 2, name + ' second try');
  check(JSON.stringify(asked) === JSON.stringify([['same', 'first'], ['same', 'second']]), name + ': ' + JSON.stringify(asked));
  // A list that came without a mark says so, rather than passing for an older app's.
  await wait(() => button('Use') && !button('Use reset'), name + ' closes again');
  show(undefined);
  await new Promise(r => setTimeout(r, 60));
  button('Use').click();
  await wait(() => button('Use reset'), name + ' third question');
  button('Use reset').click();
  await wait(() => asked.length === 3, name + ' third try');
  check(asked[2][1] === '', name + ' unmarked: ' + JSON.stringify(asked[2]));
}

async function accessWaitSurvivesReopening() {
  const held = new Map();
  let config = { id: 'opus', display_name: 'Opus', backend: { kind: 'agent', tool: 'claude_code', model: null }, access: 'ask' };
  let turn = 100, fail = false, sheet = 0;
  const render = () => root.render(e(BotSheet, { key: 'sheet' + sheet, who: { id: 'opus', display_name: 'Opus', look: { seed: 'null', color: '#ff8200' } }, config, reported: [], apiModels: [],
    status: '', statusWarn: false, working: turn !== undefined, asking: false, turn, meters: [], shared: '', tokens: '', resets: null, offline: '', accessEditable: true,
    accessFrom: heldAccess(held, 'opus', turn), onAccessFrom: from => holdAccess(held, 'opus', turn, from),
    onSave: async change => { if (fail) throw Error('offline'); config = withPhoneChange(config, change, [], []); render(); }, onMention() {}, onStop() {}, onClose() {} }));
  const pick = text => [...document.querySelectorAll('[aria-label=Access] button')].find(b => b.textContent.trim() === text).click();
  const waits = () => document.body.innerText.includes('Applies after this reply');
  const reopen = async () => { root.render(null); await wait(() => !document.querySelector('[aria-label=Access]'), 'closed'); sheet++; render(); await wait(() => document.querySelector('[aria-label=Access]'), 'reopened'); };
  await reopen();
  check(!waits(), 'nothing waits yet');
  pick('Full');
  await wait(waits, 'the change waits');
  await reopen();
  check(waits(), 'reopening still says the reply uses the old access');
  fail = true; pick('Edit');
  await wait(() => document.body.innerText.includes("Couldn't save"), 'a failed change');
  check(waits(), 'the change saved before it still waits');
  fail = false; pick('Ask');
  await wait(() => !waits(), 'back to what the reply runs on');
  pick('Full');
  await wait(waits, 'waits again');
  turn = undefined; await reopen();
  check(!waits(), 'nothing waits once the reply ends');
  turn = 300; await reopen();
  pick(config.access === 'full' ? 'Ask' : 'Full');
  await wait(waits, 'a change during the next reply waits');
  turn = 301; render();
  await wait(() => !waits(), 'a queued reply that starts as the last ends has the new access');
  turn = 200; await reopen();
  check(!waits(), 'the next reply already has the new access');
}

(async () => {
  await resetsKeepTheirAccount(PhoneResets, '.ph-resets > .ph-srow', 'phone');
  await resetsKeepTheirAccount(QuickResets, '.quick-resets-trigger', 'desktop');
  await accessWaitSurvivesReopening();
  document.documentElement.dataset.scenario = 'pass';
})().catch(error => { document.documentElement.dataset.scenario = 'fail: ' + error.message; });
`;

test('a reset stays with the account it was shown for, and a waiting access change survives reopening the sheet', { timeout: 180000 }, async () => {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'deck-reset-account-'));
  const html = '<html><body><div class="ph-app"><div class="phone-frame"><div id="root"></div></div></div><script type="module" src="/reset-account-fixture.js"></script></body></html>';
  const server = await createServer({ cacheDir: path.join(temp, 'cache'), server: { host: '127.0.0.1', port: 0 }, logLevel: 'error', plugins: [{
    name: 'reset-account-fixture', enforce: 'pre',
    resolveId: id => id === '/reset-account-fixture.js' ? id : undefined,
    load: id => id === '/reset-account-fixture.js' ? fixture : undefined,
    configureServer(s) { s.middlewares.use('/reset-account', async (_req, res) => { res.setHeader('content-type', 'text/html'); res.end(await s.transformIndexHtml('/reset-account', html)); }); },
    transform(code, id) { if (id.endsWith('/src/phone/PhoneApp.tsx')) return code.replace('function BotSheet(props:', 'export function BotSheet(props:'); },
  }] });
  try {
    await server.listen();
    const url = `http://127.0.0.1:${server.httpServer.address().port}/reset-account`;
    const { default: electron } = await import('electron');
    const main = path.join(temp, 'main.cjs');
    await writeFile(main, `const {app,BrowserWindow}=require('electron');
app.whenReady().then(async()=>{try{
const win=new BrowserWindow({show:false,width:393,height:852,webPreferences:{backgroundThrottling:false}});
await win.loadURL(${JSON.stringify(url)});
for(let i=0;i<1600;i++){const status=await win.webContents.executeJavaScript('document.documentElement.dataset.scenario||""');if(status==='pass'){win.destroy();app.exit(0);return;}if(status)throw Error(status);await new Promise(r=>setTimeout(r,25));}
throw Error('The scenario did not finish');
}catch(error){console.error(error.stack);app.exit(1);}});`);
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); await rm(temp, { recursive: true, force: true }); }
});
