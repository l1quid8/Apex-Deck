import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('sidebar replaces the left bubble with a PR icon when a PR is sent from a thread', async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'sidebar-pr-icon-'));
  const html = `<div id="root"></div><script type="module">
    import React from 'react';
    import { createRoot } from 'react-dom/client';
    import { ProjectSidebar } from '/src/Sidebar.tsx';
    import '/src/styles.css';
    import '/src/glass-theme.css';
    import '/src/clay-theme.css';

    const workspaces = [{ id: 'w1', name: 'Apex Deck', path: '/repo/apex-deck' }];
    const panes = [
      { id: 't-plain', workspaceId: 'w1', kind: 'chat', title: 'Plain thread', activeAt: 100 },
      { id: 't-pr-idle', workspaceId: 'w1', kind: 'chat', title: 'PR idle thread', activeAt: 200, hasPr: true },
      { id: 't-pr-work', workspaceId: 'w1', kind: 'chat', title: 'PR working thread', activeAt: 300, hasPr: true },
      { id: 't-pr-pin', workspaceId: 'w1', kind: 'chat', title: 'PR pinned thread', pinned: true, activeAt: 400, hasPr: true },
    ];
    const statuses = { 't-plain': 'idle', 't-pr-idle': 'idle', 't-pr-work': 'working', 't-pr-pin': 'needs_input' };
    const noop = () => {};
    const root = createRoot(document.getElementById('root'));
    window.renderSection = (section) => {
      root.render(React.createElement(ProjectSidebar, {
        backend: {},
        section,
        panes: section === 'code'
          ? [{ id: 'term-1', workspaceId: 'w1', kind: 'terminal', title: 'Shell', hasPr: true }]
          : panes,
        workspaces,
        deleting: new Set(),
        activeWorkspace: 'w1',
        focusedPane: 't-pr-idle',
        hosts: [],
        attention: {},
        threadStatus: {},
        statusOf: (pane) => statuses[pane.id] ?? 'idle',
        programOf: () => '',
        paneRename: {},
        workspaceRename: {},
        paneMenu: () => [],
        projectMenu: () => [],
        onOpenPane: noop,
        onTogglePin: noop,
        onRenamePane: noop,
        onRenameWorkspace: noop,
        onProjectClick: noop,
        onProjectPin: noop,
        onReorderProject: noop,
        onNewIn: noop,
        onAddWorkspace: async () => {},
        onManageHosts: noop,
        appearanceOpen: false,
        settingsOpen: false,
        onOpenAppearance: noop,
        onOpenSettings: noop,
        onRestore: noop,
        style: { height: 480, width: 240 },
      }));
    };
    renderSection('threads');
  </script>`;
  const server = await createServer({
    cacheDir: path.join(temp, 'cache'),
    server: { port: 0 },
    logLevel: 'error',
    plugins: [{
      name: 'sidebar-pr-icon',
      configureServer(s) {
        s.middlewares.use('/__sidebar_pr', async (_req, res) => {
          res.setHeader('Content-Type', 'text/html');
          res.end(await s.transformIndexHtml('/__sidebar_pr', html));
        });
      },
    }],
  });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    fs.writeFileSync(main, `
      const { app, BrowserWindow } = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => {
        const win = new BrowserWindow({ show: false, width: 400, height: 560, webPreferences: { offscreen: true } });
        const run = (fn) => win.webContents.executeJavaScript('(' + fn + ')()');
        const wait = async (fn) => {
          for (let i = 0; i < 400; i++) {
            if (await run(fn)) return;
            await new Promise((r) => setTimeout(r, 25));
          }
          throw Error('Timed out: ' + fn);
        };
        try {
          await win.loadURL('http://localhost:${server.httpServer.address().port}/__sidebar_pr');
          await wait(() => !!document.querySelector('[data-pane-row="t-pr-idle"]'));
          const check = await run(() => {
            const inspect = (id) => {
              const rows = [...document.querySelectorAll('[data-pane-row="' + id + '"]')];
              return rows.map((row) => ({
                flat: row.classList.contains('flat'),
                hasDot: !!row.querySelector(':scope > .dot'),
                hasPr: !!row.querySelector(':scope > .pane-row-pr > svg'),
                prClasses: row.querySelector(':scope > .pane-row-pr')?.className ?? '',
                prLabel: row.querySelector(':scope > .pane-row-pr')?.getAttribute('aria-label') ?? '',
                titleLeft: Math.round(row.querySelector('.pane-row-title').getBoundingClientRect().left),
              }));
            };
            const themes = {};
            for (const theme of ['classic', 'glass', 'clay']) {
              document.documentElement.dataset.deckTheme = theme;
              const plain = inspect('t-plain').find((r) => !r.flat);
              const prIdle = inspect('t-pr-idle').find((r) => !r.flat);
              themes[theme] = { plainLeft: plain.titleLeft, prLeft: prIdle.titleLeft };
            }
            return {
              plain: inspect('t-plain'),
              prIdle: inspect('t-pr-idle'),
              prWork: inspect('t-pr-work'),
              prPin: inspect('t-pr-pin'),
              themes,
            };
          });
          // Plain thread keeps the dot everywhere (Projects + Recents).
          assert.equal(check.plain.length, 2);
          for (const row of check.plain) {
            assert.equal(row.hasDot, true);
            assert.equal(row.hasPr, false);
          }
          // PR threads replace the dot with the PR icon in Projects, Pinned, and Recents.
          assert.equal(check.prIdle.length, 2);
          for (const row of check.prIdle) {
            assert.equal(row.hasDot, false);
            assert.equal(row.hasPr, true);
            assert.equal(row.prLabel, 'Pull request');
          }
          assert.equal(check.prWork.length, 2);
          for (const row of check.prWork) {
            assert.equal(row.hasDot, false);
            assert.equal(row.hasPr, true);
            assert.match(row.prClasses, /\\bworking\\b/);
            assert.equal(row.prLabel, 'Pull request · working');
          }
          assert.equal(check.prPin.length, 2);
          for (const row of check.prPin) {
            assert.equal(row.hasDot, false);
            assert.equal(row.hasPr, true);
            assert.match(row.prClasses, /\\bneeds_input\\b/);
          }
          // Title left edge stays aligned with dot rows across themes.
          for (const [theme, pos] of Object.entries(check.themes)) {
            assert.ok(Math.abs(pos.plainLeft - pos.prLeft) <= 1, theme + ': ' + JSON.stringify(pos));
          }
          // Terminals keep their dot even if hasPr were set.
          await run(() => renderSection('code'));
          await wait(() => !!document.querySelector('[data-pane-row="term-1"]'));
          const term = await run(() => {
            const row = document.querySelector('[data-pane-row="term-1"]');
            return { hasDot: !!row.querySelector(':scope > .dot'), hasPr: !!row.querySelector(':scope > .pane-row-pr') };
          });
          assert.deepEqual(term, { hasDot: true, hasPr: false });
          app.exit(0);
        } catch (error) {
          console.error(error.stack);
          app.exit(1);
        }
      });
    `);
    const result = await runElectronScenario(electron, main, temp, { attempts: 1, timeoutMs: 30000 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5 });
  }
});
