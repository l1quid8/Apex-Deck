import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('ending a running terminal from the phone asks first', { timeout: 180000 }, async () => {
  const temp = await mkdtemp(join(tmpdir(), 'phone-end-terminal-'));
  const route = '/__phone_end_terminal';
  const html = `<div id="root" class="phone-frame ph-app"></div><script type="module">
    import React, { useState } from 'react';
    import { createRoot } from 'react-dom/client';
    import { PhoneTerminal } from '/src/phone/PhoneTerminal.tsx';
    import { LOST } from '/src/daemon/client.ts';
    import '/src/styles.css';
    import '/src/phone/phone.css';

    const term = (id, name, more) => ({ id, name, project: 'app', tail: '', state: 'running', exitCode: null, lastActivity: Date.now() - 60000, cursor: 0, ...more });
    const long = 'dev server with a very long name that keeps going '.repeat(3).trim();
    const fake = window.fake = {
      long,
      calls: [], replies: [], status: { pc: 'connected', mac: 'connected' }, exits: {}, holdList: false, held: [],
      terms: {
        pc: [term('same', long), term('quiet', 'quiet shell', { tail: 'Continue? (y/n)' }), term('done', 'finished build', { state: 'exited', exitCode: 0 })],
        mac: [term('same', 'mac shell')],
      },
      lost: () => fake.replies.at(-1).reject(new Error(LOST)),
      exit: (machine, id) => { fake.terms[machine] = fake.terms[machine].map(t => t.id === id ? { ...t, state: 'exited', exitCode: 0 } : t); fake.exits[machine](id, 0); },
    };
    const names = { pc: 'Office PC in the room at the far end of the long corridor', mac: 'Mac' };
    const hosts = ['pc', 'mac'].map(id => ({
      machine: { id, name: names[id] },
      connection: { get: () => ({ status: { kind: fake.status[id], reason: 'Connection lost' } }) },
      backend: {
        ptyList: async (query) => {
          if (fake.holdList) await new Promise(resolve => fake.held.push(resolve));
          return fake.terms[id].filter(t => !query || t.name.includes(query));
        },
        ptyKill: (ptyId) => new Promise((resolve, reject) => { fake.calls.push([id, ptyId]); fake.replies.push({ resolve, reject }); }),
        onPtyData: async () => () => {},
        onPtyExit: async (cb) => { fake.exits[id] = cb; return () => {}; },
        onPtyRenamed: async () => () => {},
      },
    }));
    const cwdForMachine = () => '/projects/app';
    function Fixture() {
      const [machineId, onMachineChange] = useState('pc');
      return React.createElement(PhoneTerminal, { machineId, onMachineChange, hosts, cwdForMachine });
    }
    createRoot(document.getElementById('root')).render(React.createElement(Fixture));
  </script>`;

  const server = await createServer({
    cacheDir: join(temp, 'cache'),
    logLevel: 'error',
    server: { host: '127.0.0.1', port: 0 },
    plugins: [{ name: 'phone-end-terminal-test', configureServer(server) {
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
        const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
        const wait = async (fn, arg) => {
          for (let i = 0; i < 200; i++) {
            if (await run(fn, arg)) return;
            await pause(25);
          }
          throw Error('Timed out: ' + fn + ' (' + arg + ') ' + await run(() => document.body.innerText));
        };
        const menu = () => run(() => {
          const sheet = document.querySelector('.ph-sheet[aria-label$=" actions"]');
          return sheet && {
            ask: sheet.querySelector('.ph-term-ask')?.textContent ?? '',
            problem: sheet.querySelector('.ph-term-problem')?.textContent ?? '',
            buttons: [...sheet.querySelectorAll('.ph-term-action')].map(b => b.textContent + (b.disabled ? ' (off)' : '')),
          };
        });
        const notice = () => run(() => document.querySelector('.ph-term-notice')?.textContent ?? '');
        const dismiss = () => run(() => document.querySelector('.ph-term-notice')?.click());
        const calls = () => run(() => window.fake.calls);
        const hold = async (text) => {
          await run(text => [...document.querySelectorAll('.ph-term-row')].find(row => row.textContent.includes(text))
            .dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, pointerId: 1 })), text);
          await wait(() => !!document.querySelector('.ph-sheet[aria-label$=" actions"]'));
          await run(() => document.querySelector('.ph-term-row').dispatchEvent(new PointerEvent('pointerup', { bubbles: true, pointerId: 1 })));
        };
        const tap = label => run(label => [...document.querySelectorAll('.ph-sheet .ph-term-action')].find(b => b.textContent === label).click(), label);
        const close = async () => {
          await run(() => document.querySelector('.ph-sheet button[aria-label="Close"]').click());
          await wait(() => !document.querySelector('.ph-sheet'));
        };
        const until = async (check) => {
          for (let i = 0; i < 200; i++) {
            if (check(await menu())) return;
            await pause(25);
          }
          throw Error('Menu never matched ' + check + ': ' + JSON.stringify(await menu()));
        };
        const idle = ['Rename', 'Copy last output', 'End terminal'];
        const question = ['End terminal', 'Keep it running'];
        const ending = ['Ending… (off)', 'Keep it running (off)'];
        try {
          await win.loadURL('http://127.0.0.1:${server.httpServer.address().port}${route}');
          await wait(() => document.querySelectorAll('.ph-term-row').length === 3);
          const long = await run(() => window.fake.long);

          // A real double tap, with long names: the second tap lands on Keep it running.
          await hold('dev server');
          await pause(400);
          const point = await run(() => {
            const r = [...document.querySelectorAll('.ph-sheet .ph-term-action')].find(b => b.textContent === 'End terminal').getBoundingClientRect();
            window.clicks = [];
            document.addEventListener('click', e => window.clicks.push(e.target.textContent), true);
            return { x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2) };
          });
          for (const clickCount of [1, 2]) {
            for (const type of ['mouseDown', 'mouseUp']) win.webContents.sendInputEvent({ type, ...point, button: 'left', clickCount });
            await pause(60);
          }
          await wait(() => window.clicks.length === 2);
          assert.deepEqual(await run(() => window.clicks), ['End terminal', 'Keep it running']);
          assert.deepEqual(await calls(), []);
          assert.deepEqual((await menu()).buttons, idle);

          // The question names the terminal and computer, and fits the screen.
          await tap('End terminal');
          assert.deepEqual((await menu()).buttons, question);
          assert.equal((await menu()).ask, 'End ' + long + ' on Office PC in the room at the far end of the long corridor? Whatever is running in it will stop.');
          assert.ok(await run(p => {
            const keep = [...document.querySelectorAll('.ph-sheet .ph-term-action')].at(-1).getBoundingClientRect();
            const body = document.querySelector('.ph-sheet-body');
            return keep.top <= p.y && keep.bottom >= p.y && body.scrollWidth <= body.clientWidth;
          }, point), 'Keep it running is where the first tap was');

          // Closing the menu any way, or choosing another terminal, drops the question.
          await close();
          await hold('dev server');
          assert.deepEqual((await menu()).buttons, idle);
          await tap('End terminal');
          await run(() => document.querySelector('.ph-sheet').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })));
          await wait(() => !document.querySelector('.ph-sheet'));
          await hold('dev server');
          assert.deepEqual((await menu()).buttons, idle);
          await tap('End terminal');
          await run(() => document.querySelector('.ph-sheet-back').click());
          await hold('quiet shell');
          assert.deepEqual((await menu()).buttons, idle);

          // A quiet terminal waiting for an answer is still running, so it asks.
          await tap('End terminal');
          assert.match((await menu()).ask, /^End quiet shell on /);

          // Not connected at the confirm tap: nothing is sent.
          await run(() => { window.fake.status.pc = 'reconnecting'; });
          await tap('End terminal');
          await until(m => m.problem.includes("isn't connected. Nothing was sent."));
          assert.deepEqual(await calls(), []);
          await run(() => { window.fake.status.pc = 'connected'; });

          // A failure shows inside the menu.
          await tap('End terminal');
          assert.deepEqual((await menu()).buttons, ending);
          await run(() => window.fake.replies.at(-1).reject(new Error('Not allowed')));
          await until(m => m.problem === "Couldn't end quiet shell: Not allowed");
          assert.deepEqual((await menu()).buttons, question);

          // One request, however fast the taps and however often the menu is reopened.
          await run(() => {
            const confirm = [...document.querySelectorAll('.ph-sheet .ph-term-action')].find(b => b.textContent === 'End terminal');
            confirm.click(); confirm.click();
          });
          assert.equal((await calls()).length, 2);
          await close();
          await hold('quiet shell');
          assert.deepEqual((await menu()).buttons, ['Rename', 'Copy last output', 'Ending… (off)']);
          assert.equal((await calls()).length, 2);

          // A late failure leaves the newer menu alone and shows as the notice.
          await run(() => window.fake.replies.at(-1).reject(new Error('Too late')));
          await wait(() => document.querySelector('.ph-term-notice')?.textContent.includes('Too late'));
          assert.equal((await menu()).problem, '');
          assert.deepEqual((await menu()).buttons, idle);
          await dismiss();

          // A late success leaves a newer menu for another terminal open.
          await tap('End terminal');
          await tap('End terminal');
          await close();
          await hold('dev server');
          await tap('End terminal');
          await run(() => window.fake.replies.at(-1).resolve());
          await wait(() => document.querySelector('.ph-term-notice')?.textContent.includes('Ended quiet shell'));
          assert.deepEqual((await menu()).buttons, question);
          await dismiss();

          // The program finishing drops the question.
          await run(() => window.fake.exit('pc', 'same'));
          await until(m => !m.ask);
          assert.deepEqual((await menu()).buttons, idle);
          await close();

          // A finished terminal gets no question, and closes the menu once ended.
          await hold('finished build');
          await tap('End terminal');
          assert.deepEqual((await menu()).buttons, ['Rename', 'Copy last output', 'Ending… (off)']);
          assert.deepEqual((await calls()).at(-1), ['pc', 'done']);
          await run(() => window.fake.replies.at(-1).resolve());
          await wait(() => !document.querySelector('.ph-sheet'));
          await dismiss();

          // Found by search: the menu still follows the program.
          await run(() => { window.fake.terms.pc.push({ ...window.fake.terms.pc[1], id: 'found', name: 'needle server', state: 'running' }); });
          await run(() => document.querySelector('.ph-section-action').click());
          await run(() => {
            const input = document.querySelector('.ph-term-search');
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, 'needle');
            input.dispatchEvent(new Event('input', { bubbles: true }));
          });
          await wait(() => [...document.querySelectorAll('.ph-sheet .ph-term-row')].length === 1);
          await hold('needle server');
          await tap('End terminal');
          assert.match((await menu()).ask, /^End needle server on /);
          await run(() => window.fake.exit('pc', 'found'));
          await until(m => !m.ask);
          await close();

          // The program finishing during Ending… keeps the question until the reply.
          await hold('quiet shell');
          await tap('End terminal');
          await tap('End terminal');
          await run(() => window.fake.exit('pc', 'quiet'));
          await pause(100);
          assert.deepEqual((await menu()).buttons, ending);

          // The connection drops midway: no second try until the list is refreshed.
          await run(() => { window.fake.terms.pc.find(t => t.id === 'quiet').state = 'running'; window.fake.holdList = true; window.fake.lost(); });
          await until(m => m.problem === 'The connection dropped, so quiet shell may have ended.');
          await wait(() => window.fake.held.length > 0);
          assert.ok((await menu()).buttons.every(label => !label.startsWith('End terminal') || label.endsWith('(off)')));
          const sent = (await calls()).length;
          await run(() => { window.fake.holdList = false; window.fake.held.splice(0).forEach(done => done()); });
          await until(m => m.buttons.includes('End terminal'));
          assert.equal((await calls()).length, sent);
          await close();

          // The same terminal id on another computer is tracked on its own.
          await run(() => {
            const picker = document.querySelector('select[aria-label="Code machine"]');
            picker.value = 'mac';
            picker.dispatchEvent(new Event('change', { bubbles: true }));
          });
          await wait(() => document.querySelector('.ph-term-root .ph-term-row b')?.textContent === 'mac shell');
          await hold('mac shell');
          await tap('End terminal');
          await tap('End terminal');
          assert.deepEqual((await calls()).at(-1), ['mac', 'same']);

          // A dropped connection after the menu closed shows as the notice.
          await close();
          await run(() => window.fake.lost());
          await wait(() => document.querySelector('.ph-term-notice')?.textContent.includes('mac shell may have ended.'));
          app.exit(0);
        } catch (error) {
          console.error(error);
          app.exit(1);
        }
      });
    `);
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 60000 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    await rm(temp, { recursive: true, force: true });
  }
});
