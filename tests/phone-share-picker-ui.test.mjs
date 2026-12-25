import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

test("SharePicker renders preview, warnings, Alfred, New thread, Recent + More search, and DraftFiles thumbnails", { timeout: 120_000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), "phone-share-picker-ui-"));
  const html = `<div id="root" class="ph-app"><div class="ph-sheet-body" id="mount"></div></div><script type="module">
    import React from 'react';
    import { createRoot } from 'react-dom/client';
    import { DraftFiles, SharePicker } from '/src/phone/SharePicker.tsx';
    const root = createRoot(document.getElementById('mount'));
    const f = window.fixture = { picks: [], removed: [] };
    const png = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);
    const now = 1_700_000_000_000;
    const workspaces = [
      { id: 'w1', name: 'apex-deck', path: '/repo/apex-deck', hostId: 'local' },
      { id: 'w2', name: 'website', path: '/repo/website', hostId: 'srv-1' },
    ];
    const threads = [
      { id: 't1', kind: 'chat', title: 'iPhone PR links', workspaceId: 'w1', activeAt: now - 60_000 },
      { id: 't2', kind: 'chat', title: 'Composer scroll jump', workspaceId: 'w1', activeAt: now - 120_000 },
      { id: 't3', kind: 'chat', title: 'Release notes', workspaceId: 'w1', activeAt: now - 180_000 },
      { id: 't4', kind: 'chat', title: 'Relay timeouts', workspaceId: 'w1', activeAt: now - 240_000 },
      { id: 't5', kind: 'chat', title: 'Pricing page', workspaceId: 'w2', activeAt: now - 86_400_000 },
      { id: 't6', kind: 'chat', title: 'Terminal colors', workspaceId: 'w1', activeAt: now - 172_800_000 },
    ];
    const files = [
      { id: 'share:b1:f0', name: 'bug.png', type: 'image/png', bytes: png, shareBatchId: 'b1' },
      { id: 'share:b1:f1', name: 'notes.txt', type: 'text/plain', bytes: new TextEncoder().encode('hi'), shareBatchId: 'b1' },
    ];
    root.render(React.createElement(React.Fragment, null,
      React.createElement(SharePicker, {
        note: { batchId: 'b1', text: 'Default is cramped.', files, warnings: ['clip.mov wasn’t attached (over 5 MB).'] },
        alfred: { name: 'Alfred', avatar: React.createElement('span', null, 'A'), detail: 'Your assistant on MacBook Pro', ready: true },
        fresh: { detail: 'apex-deck on MacBook Pro', ready: true },
        threads,
        workspaceOf: (pane) => workspaces.find((w) => w.id === pane.workspaceId),
        hostOf: (pane) => workspaces.find((w) => w.id === pane.workspaceId)?.hostId ?? 'local',
        hostName: (id) => id === 'local' ? 'MacBook Pro' : 'VPS',
        stateOf: () => ({ dot: '', words: '', tone: '' }),
        machineIcon: () => React.createElement('span', null, 'M'),
        now,
        onAlfred: () => f.picks.push('alfred'),
        onNew: () => f.picks.push('new'),
        onThread: (pane) => f.picks.push('thread:' + pane.id),
      }),
      React.createElement(DraftFiles, {
        files,
        onRemove: (id) => f.removed.push(id),
      }),
    ));
  </script>`;
  const server = await createServer({
    cacheDir: path.join(temp, "cache"),
    logLevel: "error",
    server: { port: 0 },
    plugins: [{
      name: "share-picker-ui",
      configureServer(vite) {
        vite.middlewares.use("/share-picker-ui", async (_req, res) => {
          res.setHeader("Content-Type", "text/html");
          res.end(await vite.transformIndexHtml("/share-picker-ui", html));
        });
      },
    }],
  });
  try {
    await server.listen();
    const url = new URL("/share-picker-ui", server.resolvedUrls.local[0]).href;
    const main = path.join(temp, "main.cjs");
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
        await win.loadURL(${JSON.stringify(url)});
        await wait(() => !!document.querySelector('.ph-share-note'));
        assert.equal(await run(() => document.querySelector('.ph-share-note p').textContent), 'Default is cramped.');
        assert.equal(await run(() => document.querySelector('.ph-share-picture b')?.textContent ?? ''), '+1');
        assert.equal(await run(() => document.querySelector('.ph-share-warn')?.textContent ?? ''), 'clip.mov wasn’t attached (over 5 MB).');
        assert.equal(await run(() => document.querySelectorAll('.ph-draft-files img').length), 1);
        assert.deepEqual(await run(() => [...document.querySelectorAll('.ph-draft-files .attachment-name')].map(el => el.textContent)), ['notes.txt']);

        await run(() => {
          const rows = [...document.querySelectorAll('.ph-share > .ph-srow')];
          rows[0].click();
          rows[1].click();
          document.querySelector('.ph-share-fold').click();
        });
        await wait(() => !!document.querySelector('.ph-share-threads'));
        assert.deepEqual(
          await run(() => [...document.querySelectorAll('.ph-share-threads > .ph-tl-thread .ph-tl-name')].map(el => el.textContent)),
          ['iPhone PR links', 'Composer scroll jump', 'Release notes', 'Relay timeouts'],
        );
        assert.equal(await run(() => document.querySelector('.ph-share-threads .ph-tl-count')?.textContent ?? ''), '2');

        await run(() => document.querySelector('.ph-share-threads .ph-tl-section').click());
        await wait(() => !!document.querySelector('.ph-share-threads .ph-search'));
        assert.deepEqual(
          await run(() => [...document.querySelectorAll('.ph-share-found .ph-tl-name')].map(el => el.textContent)),
          ['Pricing page', 'Terminal colors'],
        );

        await run(() => {
          const search = document.querySelector('.ph-share-threads .ph-search');
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(search, 'pricing');
          search.dispatchEvent(new Event('input', { bubbles: true }));
        });
        await wait(() => document.querySelectorAll('.ph-share-found .ph-tl-thread').length === 1);
        await run(() => document.querySelector('.ph-share-found .ph-tl-thread').click());

        await run(() => {
          const search = document.querySelector('.ph-share-threads .ph-search');
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(search, 'zzzz-missing');
          search.dispatchEvent(new Event('input', { bubbles: true }));
        });
        await wait(() => !!document.querySelector('.ph-share-none'));
        assert.equal(await run(() => document.querySelector('.ph-share-none').textContent), 'No threads match.');

        await run(() => document.querySelector('.ph-draft-files .attachment-remove').click());
        assert.deepEqual(await run(() => window.fixture.picks), ['alfred', 'new', 'thread:t5']);
        assert.deepEqual(await run(() => window.fixture.removed), ['share:b1:f0']);
        app.exit(0);
      } catch (error) { console.error(error); app.exit(1); } });
    `);
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true });
  }
});
