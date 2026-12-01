import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

const fixture = `<meta name="viewport" content="width=device-width,initial-scale=1">
<div id="root"></div><script type="module">
  import React from 'react';
  import { createRoot } from 'react-dom/client';
  import { PhoneApp } from '/src/phone/PhoneApp.tsx';
  import { machinesKey } from '/src/phoneRules.ts';
  import '/src/styles.css';
  import '/src/phone/phone.css';
  const assistant = {
    id: 'alfred', name: 'Alfred', hostId: 'fixture-host', revision: 1,
    allowedFolders: [], projects: [], tasks: [], messages: [
      { id: 'first', role: 'assistant', kind: 'message', at: 1, text: 'Good morning.' },
    ],
  };
  assistant.facts = [{ id: 'note', text: 'Review the release notes first.', kind: 'preference', explicit: true, confidence: 100, source: { messageId: 'first' }, createdAt: 1 }];
  assistant.rules = [{ id: 'rule', text: 'Ask before sharing files.', class: 'send', mode: 'ask', createdAt: 1 }];
  const teammate = { ...assistant, id: 'maya', name: 'Maya', messages: [] };
  const pushListeners = new Map();
  window.Capacitor.Plugins.PushNotifications = {
    async addListener(name, listener) {
      pushListeners.set(name, listener);
      return { remove: async () => pushListeners.delete(name) };
    },
    requestPermissions: async () => ({ receive: 'denied' }),
  };
  window.openAssistantNotification = (assistantId) => pushListeners.get('pushNotificationActionPerformed')({
    notification: { data: { hostId: 'fixture-host', assistantId } },
  });
  const session = { version: 1, workspaces: [], panes: [], profiles: [], section: 'threads' };
  const machine = { id: 'local', name: 'Test Mac', kind: 'mac', url: 'ws://fixture', token: 'fixture' };
  const backup = { ...machine, id: 'backup', kind: 'server', name: 'Backup Server', url: 'ws://unreachable' };
  const replies = {
    hello: { protocol: 1, host_id: 'fixture-host', boot_id: 'boot', last_seq: 0, resumed: false, capabilities: ['assistant_permissions_v1'] },
    session_load: session, personal_list: [assistant, teammate], agents_detect: [], chat_list: [], personal_configure: { assistant }, monitor_list: [],
    personal_browser_session: { session: 'fixture-browser' },
    personal_browser_view: { title: 'Live browser fixture', url: 'https://example.test', width: 100, height: 100 },
  };
  window.WebSocket = class extends EventTarget {
    constructor(url) {
      super();
      queueMicrotask(() => this.dispatchEvent(new Event(url.includes('unreachable') ? 'close' : 'open')));
    }
    close() { this.dispatchEvent(new Event('close')); }
    send(line) {
      const { id, cmd, args } = JSON.parse(line);
      if (cmd === 'personal_pause') {
        assistant.paused = args.paused;
        assistant.revision++;
        window.pauseRequest = args;
      }
      queueMicrotask(() => this.dispatchEvent(new MessageEvent('message', {
        data: JSON.stringify({ id, ok: cmd === 'personal_pause' ? { assistant } : replies[cmd] ?? null }),
      })));
    }
  };
  localStorage.setItem(machinesKey(), new URLSearchParams(location.search).has('unpaired') ? '[]' : JSON.stringify([machine, backup]));
  createRoot(document.querySelector('#root')).render(React.createElement(PhoneApp));
</script>`;

async function scenario(url) {
  const { app, BrowserWindow } = require('electron');
  const assert = require('node:assert/strict');
  await app.whenReady();
  const win = new BrowserWindow({ show: false, width: 320, height: 700, webPreferences: { backgroundThrottling: false } });
  const run = fn => win.webContents.executeJavaScript('(' + fn.toString() + ')()');
  async function wait(fn) {
    for (let i = 0; i < 400; i++) {
      if (await run(fn)) return;
      await new Promise(resolve => setTimeout(resolve, 25));
    }
    throw Error('Timed out on ' + fn + '\n' + await run(() => document.body.innerText));
  }
  async function openFromMore(name) {
    await run(() => [...document.querySelectorAll('.ph-tabs button')].find(button => button.textContent === 'More').click());
    await wait(() => document.querySelector('.ph-more-tile'));
    await win.webContents.executeJavaScript(`[...document.querySelectorAll('.ph-more-tile')].find(tile => tile.querySelector('strong').textContent === ${JSON.stringify(name)}).click()`);
  }
  try {
    await win.loadURL(url);
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.textContent === 'Threads');
    assert.equal(await run(() => [...document.querySelectorAll('.ph-tabs button')].some(button => button.textContent === 'Alfred')), true, 'Alfred is a bottom tab');
    assert.deepEqual(await run(() => [...document.querySelectorAll('.ph-tabs button')].map(button => button.textContent)), ['Alfred', 'Threads', 'More'], 'three bottom buttons, as in v39');

    await run(() => [...document.querySelectorAll('.ph-tabs button')].find(button => button.textContent === 'Alfred').click());
    await wait(() => document.querySelector('.ph-alfred [aria-label="Message Alfred"]'));
    assert.equal(await run(() => document.querySelector('.ph-tabs [aria-current="page"]').textContent), 'Alfred');
    assert.equal(await run(() => Boolean(document.querySelector('.ph-alfred')?.closest('.apex-agent-backdrop'))), false);
    assert.equal(await run(() => Boolean(document.querySelector('.ph-tabs').closest('[inert]'))), false);

    await run(() => {
      const input = document.querySelector('[aria-label="Message Alfred"]');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, 'Keep this draft');
      input.dispatchEvent(new Event('input', { bubbles: true }));
      document.documentElement.toggleAttribute('data-keyboard', true);
      document.documentElement.style.setProperty('--ph-height', '390px');
    });
    assert.equal(await run(() => getComputedStyle(document.querySelector('.ph-tabs')).display), 'none');
    assert.ok(await run(() => document.querySelector('.ph-alfred form').getBoundingClientRect().bottom <= 391), 'Alfred composer fits above the keyboard');

    await run(() => {
      document.documentElement.removeAttribute('data-keyboard');
      document.documentElement.style.removeProperty('--ph-height');
    });
    await run(() => {
      const menu = document.querySelector('.alfred-dot-header .apex-agent-more');
      menu.open = true;
      [...menu.querySelectorAll('button')].find(button => button.textContent === 'Memory').click();
    });
    await wait(() => document.querySelector('dialog[open] [aria-label="Search notes"]'));
    assert.equal(await run(() => document.querySelector('dialog .assistant-memory-text').textContent), 'Review the release notes first.');
    assert.equal(await run(() => document.querySelector('dialog [aria-selected="true"]').textContent), 'What he remembers');
    await run(() => [...document.querySelectorAll('dialog [role="tab"]')].find(button => button.textContent === 'How he handles work').click());
    await wait(() => document.querySelector('dialog [role=tabpanel]').textContent.includes('Ask before sharing files.'));
    assert.equal(await run(() => document.querySelector('.alfred-memory-permissions').open), false);
    await run(() => document.querySelector('.alfred-memory-permissions > summary').click());
    await wait(() => Boolean(document.querySelector('.alfred-memory-permissions[open] [aria-label="Read conversations permission"]')));
    await run(() => document.querySelector('dialog [aria-label="Back to Alfred"]').click());
    await wait(() => !document.querySelector('dialog[open]'));
    assert.equal(await run(() => document.querySelector('[aria-label="Message Alfred"]').value), 'Keep this draft');

    await openFromMore('Agents');
    await wait(() => document.querySelector('.ph-assistant-row .ph-srow:not(:disabled)'));
    await run(() => document.querySelector('.ph-assistant-row .ph-srow').click());
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.textContent === 'Alfred');
    assert.equal(await run(() => document.querySelector('[aria-label="Message Alfred"]').value), 'Keep this draft');
    await run(() => document.querySelector('[aria-label="Message Alfred"]').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })));
    await wait(() => document.querySelector('.ph-head h1')?.textContent === 'Agents');
    assert.equal(await run(() => document.querySelector('.ph-tabs button.on')?.textContent), 'More', 'More stays lit on screens it opens');

    await openFromMore('Tasks');
    await wait(() => document.querySelector('[aria-label="Open Alfred"]'));
    await run(() => document.querySelector('[aria-label="Open Alfred"]').click());
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.textContent === 'Alfred');

    await openFromMore('Library');
    await wait(() => document.querySelector('.ph-head h1')?.textContent === 'Library');
    await run(() => window.openAssistantNotification('maya'));
    await wait(() => document.querySelector('.ph-alfred [aria-label="Message Maya"]'));
    assert.equal(await run(() => document.querySelector('[aria-label="Message Maya"]').value), '', 'a notification selects the exact assistant with its own draft');

    await run(() => window.openAssistantNotification('alfred'));
    await wait(() => document.querySelector('[aria-label="Alfred options"]'));
    const openAvatar = () => run(() => document.querySelector('[aria-label="Alfred options"]').click());
    const selectOption = label => win.webContents.executeJavaScript(`[...document.querySelectorAll('.alfred-avatar-menu button')].find(button => button.textContent.trim() === ${JSON.stringify(label)}).click()`);
    await openAvatar();
    assert.equal(await run(() => document.querySelector('.alfred-avatar-menu').innerText.includes('Backup Server')), false);
    assert.ok(await run(() => {
      const bounds = document.querySelector('.alfred-avatar-menu').getBoundingClientRect();
      return bounds.width >= 230 && bounds.left >= 0 && bounds.right <= innerWidth;
    }), 'the glass dropdown fits a narrow phone');
    await selectOption('Computers');
    assert.match(await run(() => document.querySelector('.alfred-avatar-menu').textContent), /Alfred runs on\s*Test Mac\s*Online/);
    assert.match(await run(() => document.querySelector('.alfred-avatar-menu').textContent), /Backup Server\s*(?:Offline|Connecting)/);
    assert.equal(await run(() => document.querySelector('.alfred-avatar-menu').textContent.includes('Delete')), false);
    await run(() => document.querySelector('[aria-label="Alfred options"]').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })));
    assert.equal(await run(() => document.querySelector('.alfred-avatar-menu').hidden === false), false);

    await openAvatar();
    await run(() => document.querySelector('.apex-agent-tabpanel').dispatchEvent(new PointerEvent('pointerdown', { bubbles: true })));
    assert.equal(await run(() => document.querySelector('.alfred-avatar-menu').hidden), true);

    await openAvatar();
    await selectOption("Alfred's memory");
    await wait(() => document.querySelector('dialog[open][aria-label="Alfred’s memory"]'));
    assert.equal(await run(() => document.querySelector('.alfred-avatar-menu').hidden), true);
    await run(() => document.querySelector('dialog [aria-label="Back to Alfred"]').click());

    await openAvatar();
    await selectOption("Alfred's browser");
    await wait(() => document.querySelector('.personal-browser')?.textContent.includes('Live browser fixture'));
    assert.match(await run(() => document.querySelector('.personal-browser-page').textContent), /No page preview is available/);
    await run(() => document.querySelector('.personal-browser-close').click());
    await openAvatar();
    await selectOption('Edit Alfred');
    await wait(() => document.querySelector('dialog.assistant-creation[open] [aria-label="Assistant name"]'));
    await run(() => document.querySelector('[aria-label="Close assistant settings"]').click());
    await openAvatar();
    await selectOption('Pause');
    await wait(() => window.pauseRequest?.paused === true && window.pauseRequest?.assistantId === 'alfred');
    await openAvatar();
    await wait(() => document.querySelector('.alfred-avatar-menu')?.textContent.includes('Resume'));
    await selectOption('Resume');
    await wait(() => window.pauseRequest?.paused === false);
    await openAvatar();
    await selectOption('Set as start screen');
    await win.reload();
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.textContent === 'Alfred');
    await wait(() => document.querySelector('[aria-label="Alfred options"]'));
    await openAvatar();
    await selectOption('Remove as start screen');
    await win.reload();
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.textContent === 'Threads');

    await win.loadURL(url + '?unpaired');
    await wait(() => document.querySelector('.ph-tabs [aria-current="page"]')?.textContent === 'Threads');
    await run(() => [...document.querySelectorAll('.ph-tabs button')].find(button => button.textContent === 'Alfred').click());
    await wait(() => [...document.querySelectorAll('button')].some(button => button.textContent === 'Pair a machine'));
    await run(() => [...document.querySelectorAll('button')].find(button => button.textContent === 'Pair a machine').click());
    await wait(() => document.querySelector('[aria-label="Back to Alfred"]'));
    app.exit(0);
  } catch (error) {
    console.error(error);
    app.exit(1);
  }
}

test('the phone Alfred tab owns its conversation and opens from Agents and Tasks', { timeout: 120000 }, async () => {
  const temp = await mkdtemp(path.join(os.tmpdir(), 'phone-alfred-tab-'));
  const server = await createServer({
    cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error',
    plugins: [{ name: 'phone-alfred-tab-fixture', configureServer(vite) {
      vite.middlewares.use('/__phone_alfred', async (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(await vite.transformIndexHtml('/__phone_alfred', fixture));
      });
    } }],
  });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    await writeFile(main, '(' + scenario.toString() + ')(' + JSON.stringify('http://localhost:' + server.httpServer.address().port + '/__phone_alfred') + ')');
    const result = await runElectronScenario(electron, main, temp, { attempts: 1 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    await rm(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
