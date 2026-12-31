import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('the Code machine picker scopes the home list and routes new shells to the chosen host', { timeout: 120000 }, async () => {
  const temp = await mkdtemp(join(tmpdir(), 'phone-code-machine-'));
  const route = '/__phone_code_machine';
  const html = `<div id="root" class="phone-frame"></div><script type="module">
    import React, { useState } from 'react';
    import { createRoot } from 'react-dom/client';
    import { PhoneTerminal } from '/src/phone/PhoneTerminal.tsx';
    import '/src/phone/phone.css';

    const calls = window.calls = [];
    const hosts = [['mac', 'Mac'], ['pc', 'PC'], ['idle', 'Offline host']].map(([id, name]) => ({
      machine: { id, name },
      connection: { get: () => ({ status: { kind: id === 'idle' ? 'reconnecting' : 'connected', reason: 'Connection lost' } }) },
      backend: {
        ptyList: async () => [{ id: 'same-id', name: name + ' shell', tail: '', state: 'exited', lastActivity: Date.now(), cursor: 0 }],
        onPtyData: async () => () => {},
        onPtyExit: async () => () => {},
        onPtyRenamed: async () => () => {},
        ptySpawn: async ({ cwd }) => {
          if (id === 'mac') throw new Error('Shell unavailable');
          calls.push({ machineId: id, cwd });
          await new Promise(resolve => { window.finishSpawn = resolve; });
        },
      },
    }));
    const cwdForMachine = id => ({ mac: '/projects/mac-project', pc: 'C:/work/pc-project' })[id] ?? null;
    function Fixture() {
      const [machineId, onMachineChange] = useState('mac');
      return React.createElement(PhoneTerminal, { machineId, onMachineChange, hosts, cwdForMachine });
    }
    createRoot(document.getElementById('root')).render(React.createElement(Fixture));
  </script>`;

  const server = await createServer({
    cacheDir: join(temp, 'cache'),
    logLevel: 'error',
    server: { host: '127.0.0.1', port: 0 },
    plugins: [{ name: 'phone-code-machine-test', configureServer(server) {
      server.middlewares.use(route, async (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(await server.transformIndexHtml(route, html));
      });
    } }],
  });
  try {
    await server.listen();
    const main = join(temp, 'main.cjs');
    await writeFile(main, `
      const { app, BrowserWindow } = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => {
        const win = new BrowserWindow({ show: false, width: 390, height: 844, webPreferences: { backgroundThrottling: false } });
        const run = (fn, arg) => win.webContents.executeJavaScript('(' + fn + ')(' + JSON.stringify(arg) + ')');
        const wait = async (fn, arg) => {
          for (let i = 0; i < 200; i++) {
            if (await run(fn, arg)) return;
            await new Promise(resolve => setTimeout(resolve, 25));
          }
          throw Error('Timed out: ' + fn + ' (' + arg + ')');
        };
        const choose = id => run(value => {
          const picker = document.querySelector('select[aria-label="Code machine"]');
          picker.value = value;
          picker.dispatchEvent(new Event('change', { bubbles: true }));
        }, id);
        const homeRow = name => wait(text => document.querySelector('.ph-term-root .ph-term-row b')?.textContent === text, name);
        try {
          await win.loadURL('http://127.0.0.1:${server.httpServer.address().port}${route}');
          await homeRow('Mac shell');
          await run(() => document.querySelector('.ph-list-add').click());
          await wait(() => document.querySelector('.ph-term-notice')?.textContent.includes('Shell unavailable'));
          assert.ok(await run(() => document.querySelector('.ph-term-notice').getBoundingClientRect().bottom <=
            document.querySelector('.ph-term-root').getBoundingClientRect().top), 'terminal error precedes the terminal controls');
          await run(() => document.querySelector('.ph-term-notice').click());
          await wait(() => !document.querySelector('.ph-term-notice'));
          await choose('pc');
          await homeRow('PC shell');
          assert.equal(await run(() => document.querySelectorAll('.ph-term-root .ph-term-row').length), 1);
          assert.match(await run(() => document.querySelector('.ph-intro').textContent), /pc-project/);
          await run(() => document.querySelector('.ph-term-root .ph-list-add').click());
          await wait(() => typeof window.finishSpawn === 'function');
          assert.deepEqual(await run(() => window.calls), [{ machineId: 'pc', cwd: 'C:/work/pc-project' }]);

          await choose('idle');
          await wait(() => document.querySelector('[role="status"]')?.textContent.includes('Connection lost'));
          assert.equal(await run(() => !!document.querySelector('.ph-term-root .ph-list-add')), false);
          await run(() => window.finishSpawn());
          await choose('mac');
          await homeRow('Mac shell');
          await choose('pc');
          await wait(() => [...document.querySelectorAll('.ph-term-root .ph-term-row')].some(row => row.textContent.includes('from this phone')));
          assert.equal(await run(() => !!document.querySelector('.ph-term-root.viewing')), false);
          app.exit(0);
        } catch (error) {
          console.error(error);
          app.exit(1);
        }
      });
    `);
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 30000 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    await rm(temp, { recursive: true, force: true });
  }
});
