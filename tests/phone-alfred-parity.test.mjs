import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('Alfred shows queue copy and live steps from the Host turn on the phone', { timeout: 120_000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'phone-alfred-parity-'));
  const html = `<div id="root"></div><script type="module">
    import React from 'react';
    import { createRoot } from 'react-dom/client';
    import { ApexAgentAll } from '/src/ApexAgentAll.tsx';
    const root = createRoot(document.getElementById('root'));
    const f = window.fixture = { sent: [], listeners: new Set() };
    const subscribe = async callback => {
      f.listeners.add(callback);
      return () => f.listeners.delete(callback);
    };
    const working = { id: 'active', requestId: 'one', source: { kind: 'human' }, state: 'processing' };
    const queued = { id: 'queued', requestId: 'two', source: { kind: 'human' }, state: 'received' };
    f.render = (events, offline = false, phoneTab = true, taskContext) => root.render(React.createElement(ApexAgentAll, {
      phone: phoneTab, phoneTab, subscribeToAssistantSteps: offline ? undefined : subscribe,
      workspaces: [], monitors: [], taskContext,
      personal: {
        name: 'Alfred', hostName: 'Mac', offline,
        assistant: { id: 'alfred', hostId: 'mac', tasks: [], messages: [], events },
        send: async text => f.sent.push(text),
      },
      onReply: async () => {}, onMutate: async () => {}, onSetUp() {}, onClose() {},
    }));
    f.working = working;
    f.queued = queued;
    f.update = (assistantId, eventId, text, kind = 'work') => {
      for (const cb of f.listeners) cb({ assistantId, eventId, text, kind });
    };
    f.type = value => {
      const input = document.querySelector('textarea');
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, value);
      input.dispatchEvent(new Event('input', { bubbles: true }));
    };
    f.render([working, queued]);
  </script>`;
  const server = await createServer({
    cacheDir: path.join(temp, 'cache'), logLevel: 'error', server: { port: 0 },
    plugins: [{ name: 'alfred-parity', configureServer(server) {
      server.middlewares.use('/alfred-parity', async (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(await server.transformIndexHtml('/alfred-parity', html));
      });
    } }],
  });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    fs.writeFileSync(main, `
      const { app, BrowserWindow } = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => { try {
        const win = new BrowserWindow({ show: false, width: 393, height: 852, webPreferences: { backgroundThrottling: false } });
        const run = fn => win.webContents.executeJavaScript('(' + fn.toString() + ')()');
        const wait = async fn => {
          for (let i = 0; i < 400; i++) {
            if (await run(fn)) return;
            await new Promise(r => setTimeout(r, 25));
          }
          throw Error('Timed out ' + fn);
        };
        await win.loadURL(${JSON.stringify(new URL('/alfred-parity', server.resolvedUrls.local[0]).href)});
        await wait(() => !!document.querySelector('textarea'));
        assert.equal(await run(() => document.querySelector('textarea').placeholder), 'Queue for Alfred…');
        await run(() => window.fixture.type('/plan'));
        await wait(() => document.querySelector('.assistant-phone-send')?.getAttribute('aria-label') === 'Send');
        await run(() => window.fixture.type('Check the tests next'));
        await wait(() => document.querySelector('.assistant-phone-send')?.disabled === false);
        assert.equal(await run(() => document.querySelector('.assistant-phone-send').getAttribute('aria-label')), 'Queue for Alfred. It goes when Alfred finishes');
        await run(() => document.querySelector('.assistant-phone-send').click());
        await wait(() => window.fixture.sent.length === 1);
        assert.deepEqual(await run(() => window.fixture.sent), ['Check the tests next']);
        await wait(() => window.fixture.listeners.size === 1);
        await run(() => {
          const f = window.fixture;
          f.update('other', 'active', 'Wrong assistant');
          f.update('alfred', 'queued', 'Wrong turn');
          f.update('alfred', 'active', 'Partial reply', 'text');
          f.update('alfred', 'active', 'Opening the project');
          f.update('alfred', 'active', 'Opening the project');
          f.update('alfred', 'active', 'Checking the results');
          document.querySelector('.ph-working-toggle').click();
        });
        await wait(() => document.querySelectorAll('.ph-steps li').length === 2);
        assert.deepEqual(await run(() => [...document.querySelectorAll('.ph-steps li')].map(el => el.textContent)), ['Opening the project', 'Checking the results']);
        await run(() => window.fixture.render([window.fixture.queued]));
        await wait(() => document.querySelector('textarea').placeholder === 'Message Alfred…' && !document.querySelector('.ph-steps'));
        await run(() => window.fixture.render([window.fixture.working], true));
        await wait(() => document.querySelector('.ph-live').textContent.includes('Waiting for connection'));
        assert.equal(await run(() => document.querySelector('textarea').placeholder), 'Message Alfred…');
        assert.equal(await run(() => window.fixture.listeners.size), 0);
        await run(() => window.fixture.render([window.fixture.working], false, true, { id: 'x', project: 'Project', label: 'Task', send: async () => {} }));
        await wait(() => document.querySelector('textarea').placeholder === 'Reply to this task…');
        await run(() => window.fixture.render([window.fixture.working], false, false));
        await wait(() => !document.querySelector('.alfred-dot-header'));
        assert.equal(await run(() => document.querySelector('textarea').placeholder), 'Message Alfred…');
        app.exit(0);
      } catch (error) { console.error(error); app.exit(1); } });
    `);
    const result = await runElectronScenario(electron, main, temp, { attempts: 1 });
    assert.equal(result.code, 0, result.output);
  } finally {
    try { await server.close(); } finally { fs.rmSync(temp, { recursive: true, force: true }); }
  }
});
