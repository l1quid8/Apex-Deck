import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('desktop live activity window grows to four rows, pins newest at bottom, and expands on click', { timeout: 120000 }, async () => {
  const temp = await fs.mkdtemp(path.join(os.tmpdir(), 'apex-live-window-dom-'));
  const fixture = `<!doctype html><html><meta name="viewport" content="width=device-width,initial-scale=1"><body><div id="root"></div>
    <script type="module">
    import React, { useState } from 'react';
    import { createRoot } from 'react-dom/client';
    import '/src/styles.css';
    import { WorkSteps } from '/src/WorkSteps.tsx';

    const ALL = [
      { key: 's1', parent: null, kind: 'command', label: 'Checking git status', folder: null, detail: 'git status --short', output: 'M src/WorkSteps.tsx', status: 'running', exit_code: null, duration_ms: null },
      { key: 's2', parent: null, kind: 'read', label: 'Reading login.rs', folder: null, detail: 'cat crates/auth/src/login.rs', output: '40 lines', status: 'running', exit_code: null, duration_ms: null },
      { key: 's3', parent: null, kind: 'search', label: 'Finding failing test', folder: null, detail: 'rg login crates/auth', output: '5 matches', status: 'running', exit_code: null, duration_ms: null },
      { key: 's4', parent: null, kind: 'edit', label: 'Fixing stale fixture', folder: null, detail: 'apply_patch fixtures/users.json', output: 'updated', status: 'running', exit_code: null, duration_ms: null },
      { key: 's5', parent: null, kind: 'command', label: 'Running Rust tests', folder: null, detail: 'cargo test -p apex-auth', output: '12 passed', status: 'running', exit_code: null, duration_ms: null },
      { key: 's6', parent: null, kind: 'command', label: 'Typechecking TypeScript', folder: null, detail: 'npx tsc --noEmit', output: 'ok', status: 'running', exit_code: null, duration_ms: null },
    ];

    function Harness() {
      const [count, setCount] = useState(1);
      window.setStepCount = setCount;
      const steps = ALL.slice(0, count).map((s, idx) =>
        idx < count - 1 ? { ...s, status: 'done', exit_code: 0, duration_ms: 400 } : s
      );
      const turn = {
        steps,
        todo: [
          { text: 'Find the failing test', status: 'completed' },
          { text: 'Fix the stale fixture', status: 'in_progress' },
        ],
        structured: true,
        timeline: [
          { kind: 'text', text: 'Running the suite now.' },
          { kind: 'activity', keys: steps.map((s) => s.key) },
        ],
      };
      return React.createElement('div', { style: { width: '520px', padding: '16px' } },
        React.createElement('div', { className: 'bubble bot writing', id: 'bubble' },
          React.createElement('span', { className: 'speaker' }, 'Null'),
          React.createElement(WorkSteps, { turn, live: true, liveWindow: true }),
          React.createElement('div', { className: 'working-line working-line-compact' },
            React.createElement('span', { className: 'working-time' }, '42s'),
            React.createElement('button', { type: 'button', className: 'bubble-stop' }, 'Stop'),
          ),
        ),
        React.createElement('div', { id: 'below', style: { marginTop: '12px', height: '40px' } }, 'Composer below'),
      );
    }

    createRoot(document.getElementById('root')).render(React.createElement(Harness));
    </script></body></html>`;

  const server = await createServer({
    cacheDir: path.join(temp, 'cache'),
    logLevel: 'error',
    server: { port: 0 },
    plugins: [{
      name: 'live-window-dom-fixture',
      configureServer(vite) {
        vite.middlewares.use('/__live_window', async (_req, res) => {
          res.setHeader('Content-Type', 'text/html');
          res.end(await vite.transformIndexHtml('/__live_window', fixture));
        });
      },
    }],
  });

  try {
    await server.listen();
    const { port } = server.httpServer.address();
    const main = path.join(temp, 'main.mjs');
    await fs.writeFile(main, `
      import assert from 'node:assert/strict';
      import { app, BrowserWindow } from 'electron';

      app.whenReady().then(async () => {
        const win = new BrowserWindow({
          width: 700,
          height: 800,
          show: false,
          webPreferences: { contextIsolation: true, offscreen: true, backgroundThrottling: false },
        });
        const run = (fn, ...args) => win.webContents.executeJavaScript('(' + fn.toString() + ')(' + args.map((a) => JSON.stringify(a)).join(',') + ')');
        const tick = () => new Promise((r) => setTimeout(r, 40));
        const waitForAnimations = async () => {
          const deadline = Date.now() + 5000;
          while (Date.now() < deadline) {
            const done = await run(() => [...document.querySelectorAll('.work-steps-window .work-steps-item')]
              .every((el) => el.getAnimations().every((anim) => anim.playState === 'finished')));
            if (done) return;
            await new Promise((r) => setTimeout(r, 25));
          }
          throw new Error('Timed out waiting for live activity window animations to settle');
        };

        try {
          await win.loadURL('http://127.0.0.1:${port}/__live_window');
          await tick();

          const measure = () => run(() => {
            const bubble = document.getElementById('bubble').getBoundingClientRect();
            const below = document.getElementById('below').getBoundingClientRect();
            const list = document.querySelector('.work-steps-window');
            const listRect = list.getBoundingClientRect();
            const items = [...list.querySelectorAll('.work-steps-item')].map((li) => ({
              key: li.dataset.stepKey,
              visualTop: Math.round(li.getBoundingClientRect().top - listRect.top),
              layoutTop: li.offsetTop - list.offsetTop,
              label: li.querySelector('.work-steps-label')?.textContent,
              running: li.querySelector('.work-steps-step')?.classList.contains('work-steps-running'),
            }));
            const todoRect = document.querySelector('.work-steps-todo').getBoundingClientRect();
            return {
              bubbleHeight: Math.round(bubble.height),
              belowTop: Math.round(below.top),
              windowHeight: Math.round(listRect.height),
              footerGap: document.querySelector('.working-line').getBoundingClientRect().top - listRect.bottom,
              clipped: list.classList.contains('work-steps-window-clipped'),
              inspecting: list.classList.contains('work-steps-window-inspecting'),
              todoAboveWindow: todoRect.bottom <= listRect.top,
              items,
            };
          });

          const first = await measure();
          assert.equal(first.windowHeight, 22, 'one command occupies one row');
          assert.equal(first.todoAboveWindow, true, 'checklist stays above live activity window');
          assert.equal(first.clipped, false);
          assert.equal(first.items.length, 1);
          assert.equal(first.items[0].layoutTop, 0, 'no empty rows above the first step');

          for (const nextCount of [2, 3, 4, 5, 6]) {
            await run((n) => window.setStepCount(n), nextCount);
            await tick();
            const snap = await measure();
            const rows = Math.min(nextCount, 4);
            const growth = (rows - 1) * 22;
            assert.equal(snap.items.length, rows);
            assert.equal(snap.windowHeight, rows * 22, 'window grows to four rows then holds at 88px');
            assert.equal(snap.bubbleHeight, first.bubbleHeight + growth, 'bubble grows only for visible rows');
            assert.equal(snap.belowTop, first.belowTop + growth, 'content below stays put after row four');
            assert.equal(snap.footerGap, first.footerGap, 'footer follows the last row');
            assert.equal(snap.clipped, nextCount > 4, 'top fade clips only once more than 4 steps arrive');
            const last = snap.items[snap.items.length - 1];
            assert.equal(last.running, true, 'newest step sits at the bottom');
            assert.equal(last.key, 's' + nextCount);
            assert.equal(last.layoutTop, snap.windowHeight - 22, 'newest step stays pinned at bottom slot');
            if (snap.items.length >= 2) {
              assert.ok(snap.items[snap.items.length - 2].layoutTop < last.layoutTop, 'older step sits above newest step');
            }
          }

          // Wait for the glide/enter animations to settle, then verify exact slot visual coordinates.
          await waitForAnimations();
          const settled = await measure();
          assert.deepEqual(settled.items.map((item) => item.visualTop), [0, 22, 44, 66], 'rows settle cleanly into the 4 slots');

          // Click the bottom row to inspect its command, then click again to fold back to fixed height.
          await run(() => document.querySelectorAll('.work-steps-window .work-steps-step')[3].click());
          await tick();
          const opened = await measure();
          assert.equal(opened.inspecting, true);
          assert.ok(opened.windowHeight > 88, 'window expands while inspecting a row');

          await run(() => document.querySelectorAll('.work-steps-window .work-steps-step')[3].click());
          await tick();
          const folded = await measure();
          assert.equal(folded.inspecting, false);
          assert.equal(folded.windowHeight, 88, 'window folds back to fixed 88px');
          assert.equal(folded.bubbleHeight, settled.bubbleHeight, 'bubble height returns to the four-row baseline');

          await run(() => window.setStepCount(1));
          await tick();
          const single = await measure();
          assert.equal(single.windowHeight, 22, 'a shorter activity list releases the extra rows');
          assert.equal(single.bubbleHeight, first.bubbleHeight);
          assert.equal(single.footerGap, first.footerGap);

          win.destroy();
          app.exit(0);
        } catch (error) {
          console.error(error);
          app.exit(1);
        }
      });
    `);
    const result = await runElectronScenario(electron, main, temp, { attempts: 1 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    await fs.rm(temp, { recursive: true, force: true });
  }
});
