import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { pullUrl, pullWords, readPull } from '../src/pullRequest.ts';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('a pull request is read only when it can be nothing else', () => {
  assert.deepEqual(readPull({ repo: 'l1quid8/Apex-Deck', number: 388, state: 'merged' }), { repo: 'l1quid8/Apex-Deck', number: 388, state: 'merged' });
  // Not asked yet, or a state from a newer machine: still a pull request, without a colour.
  assert.deepEqual(readPull({ repo: 'o/r.js', number: 1 }), { repo: 'o/r.js', number: 1 });
  assert.deepEqual(readPull({ repo: 'o/r', number: 1, state: 'queued' }), { repo: 'o/r', number: 1 });
  for (const raw of [undefined, null, true, 'o/r#1', {}, { repo: 'o/r' }, { repo: 'o/r', number: 0 }, { repo: 'o/r', number: 1.5 }, { repo: 'o/r', number: '1' },
    { repo: 'r', number: 1 }, { repo: 'o/r/x', number: 1 }, { repo: '../..', number: 1 }, { repo: 'o/..', number: 1 }, { repo: '-o/r', number: 1 }, { repo: 'o/r?x', number: 1 }]) {
    assert.equal(readPull(raw), undefined, JSON.stringify(raw));
  }
  assert.equal(pullUrl({ repo: 'o/r', number: 9 }), 'https://github.com/o/r/pull/9');
  assert.equal(pullWords({ repo: 'o/r', number: 9, state: 'merged' }), 'Pull request #9, merged');
  assert.equal(pullWords({ repo: 'o/r', number: 9 }), 'Pull request #9');
});

// The real desktop rail and the real phone list, with the same threads.
const HTML = `<!doctype html><html><head><meta name="viewport" content="width=device-width,initial-scale=1"></head><body><div id="root"></div><script type="module">
  import React from 'react';
  import { createRoot } from 'react-dom/client';
  import '/src/styles.css'; import '/src/glass-theme.css'; import '/src/clay-theme.css';
  import '/src/phone/phone.css'; import '/src/phone/phone-themes.css';
  import { ProjectSidebar } from '/src/Sidebar.tsx';
  import { ThreadList } from '/src/phone/ThreadList.tsx';
  import { sidebarSections } from '/src/sidebarModel.ts';
  import { machineThreadKey } from '/src/phone/chatRoutes.ts';
  const now = Date.now(), min = 60000, noop = () => {};
  const f = window.fixture = { opened: [], links: [] };
  window.open = (url) => { f.links.push(url); return null; };
  const workspaces = [{ id: 'w1', name: 'Apex Deck', path: '/repo/apex-deck', hostId: 'local' }];
  const pr = (number, state) => ({ repo: 'org/repo', number, ...(state && { state }) });
  const pane = (id, title, ago, extra) => ({ id, workspaceId: 'w1', kind: 'chat', title, activeAt: now - ago, ...extra });
  const panes = [
    pane('pinned', 'Pinned thread', 4 * min, { pinned: true, pr: pr(392, 'open') }),
    pane('plain', 'No pull request here', 12 * min),
    pane('open', 'Keep each thread\\u2019s reading place on every screen', 28 * min, { pr: pr(389, 'open') }),
    pane('draft', 'Android pairing', 59 * min, { pr: pr(391, 'draft') }),
    pane('merged', 'Sidebar icon', 5 * 60 * min, { pr: pr(388, 'merged') }),
    pane('closed', 'Drawer layout', 48 * 60 * min, { pr: pr(37, 'closed') }),
    pane('unknown', 'Just sent', 0, { pr: pr(1394) }),
    pane('child', 'A sub-thread', 90 * min, { parentId: 'merged', pr: pr(390, 'merged') }),
  ];
  const root = createRoot(document.getElementById('root'));
  const onOpen = (id) => f.opened.push(id);
  f.desktop = (section = 'threads') => root.render(React.createElement(ProjectSidebar, {
    backend: {}, section, workspaces, panes: section === 'code' ? [{ id: 'term', workspaceId: 'w1', kind: 'terminal', title: 'Shell', pr: pr(1, 'open') }] : panes,
    deleting: new Set(), activeWorkspace: 'w1', focusedPane: 'open', hosts: [], attention: {}, threadStatus: {},
    statusOf: (p) => p.id === 'merged' ? 'working' : p.id === 'draft' ? 'needs_input' : 'idle', programOf: () => '', paneRename: {}, workspaceRename: {},
    paneMenu: () => [], projectMenu: () => [], onOpenPane: (p) => onOpen(p.id), onOpenPull: (p) => f.links.push(p.repo + '#' + p.number),
    onTogglePin: noop, onRenamePane: noop, onRenameWorkspace: noop, onProjectClick: noop, onProjectPin: noop, onReorderProject: noop, onNewIn: noop,
    onAddWorkspace: async () => {}, onManageHosts: noop, appearanceOpen: false, settingsOpen: false, onOpenAppearance: noop, onOpenSettings: noop, onRestore: noop,
    style: { height: 800, width: 240 },
  }));
  f.phone = () => root.render(React.createElement('div', { className: 'ph-app' }, React.createElement('div', { className: 'phone-frame' }, React.createElement(ThreadList, {
    sections: sidebarSections(panes, workspaces, 'threads', new Set()), workspaces, links: [{ id: 'local', name: 'MacBook Pro', kind: 'mac', status: 'online' }],
    folded: {}, draft: null, waiting: {}, busy: { [machineThreadKey('local', 'merged')]: ['a'] }, nameOf: () => 'Opussy', loaded: true, covered: false, now, machineIcon: () => null,
    onToggle: noop, onOpen, onThreadMenu: noop, onProjectMenu: noop, onMachines: noop, onRetry: noop, archived: 0,
  }))));
  f.desktop();
</script></body></html>`;

test('desktop and phone show a pull request in GitHub\'s colours, right of the title, as its own link', { timeout: 120000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'pull-marks-'));
  const server = await createServer({
    cacheDir: path.join(temp, 'cache'), server: { port: 0 }, logLevel: 'error',
    plugins: [{ name: 'pull-marks', configureServer(s) { s.middlewares.use('/__pull_marks', async (_req, res) => {
      res.setHeader('Content-Type', 'text/html');
      res.end(await s.transformIndexHtml('/__pull_marks', HTML));
    }); } }],
  });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    fs.writeFileSync(main, `
      const { app, BrowserWindow } = require('electron');
      const assert = require('node:assert/strict');
      // Primer's own values for each state, dark then light.
      const GITHUB = {
        dark: { open: 'rgb(63, 185, 80)', draft: 'rgb(145, 152, 161)', merged: 'rgb(171, 125, 248)', closed: 'rgb(248, 81, 73)' },
        light: { open: 'rgb(26, 127, 55)', draft: 'rgb(89, 99, 110)', merged: 'rgb(130, 80, 223)', closed: 'rgb(209, 36, 47)' },
      };
      app.whenReady().then(async () => { try {
        const win = new BrowserWindow({ show: false, width: 393, height: 1100, webPreferences: { backgroundThrottling: false } });
        const run = (fn, ...args) => win.webContents.executeJavaScript('(' + fn + ')(...' + JSON.stringify(args) + ')');
        const wait = async (fn, ...args) => { for (let i = 0; i < 400; i++) { if (await run(fn, ...args)) return; await new Promise((r) => setTimeout(r, 25)); } throw Error('Timed out: ' + fn); };
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__pull_marks');
        const colours = (scope) => run((scope) => Object.fromEntries([true, false].map((light) => {
          document.documentElement.dataset.deckLight = String(light);
          const of = (state) => [...new Set([...document.querySelectorAll(scope + ' .pull-mark.' + state + ' svg')].map((el) => getComputedStyle(el).color))].join();
          return [light ? 'light' : 'dark', { open: of('open'), draft: of('draft'), merged: of('merged'), closed: of('closed') }];
        })), scope);
        const box = 'const box = (el) => { const b = el.getBoundingClientRect(); return { l: b.left, r: b.right, t: b.top, b: b.bottom, w: b.width, h: b.height }; };';

        // The number stays plain text under the pointer, and after a tap: iOS leaves the last button touched
        // hovered, and every theme fills a hovered button.
        const debug = win.webContents.debugger;
        debug.attach();
        await debug.sendCommand('DOM.enable');
        await debug.sendCommand('CSS.enable');
        const hovered = async (selector) => {
          const { root } = await debug.sendCommand('DOM.getDocument');
          const { nodeId } = await debug.sendCommand('DOM.querySelector', { nodeId: root.nodeId, selector });
          const force = (forcedPseudoClasses) => debug.sendCommand('CSS.forcePseudoState', { nodeId, forcedPseudoClasses });
          await force(['hover']);
          assert.ok(await run((s) => document.querySelector(s).matches(':hover'), selector), selector + ' is not hovered');
          for (const theme of ['classic', 'glass', 'clay']) {
            await run((theme) => { document.documentElement.dataset.deckTheme = theme; }, theme);
            await new Promise((r) => setTimeout(r, 250));
            assert.deepEqual(await run((s) => { const c = getComputedStyle(document.querySelector(s)); return [c.backgroundColor, c.borderTopWidth, c.boxShadow]; }, selector), ['rgba(0, 0, 0, 0)', '0px', 'none'], selector + ' in ' + theme);
          }
          await force([]);
        };

        // Desktop.
        await wait(() => !!document.querySelector('[data-pane-row="merged"] .pull-mark'));
        for (const theme of ['classic', 'glass', 'clay']) {
          await run((theme) => { document.documentElement.dataset.deckTheme = theme; }, theme);
          assert.deepEqual(await colours('.pane-row'), GITHUB, theme);
        }
        const rows = await run('() => { ' + box + ' return [...document.querySelectorAll("[data-pane-row]")].map((row) => { const mark = row.querySelector(".pull-mark"); return { id: row.dataset.paneRow, flat: row.classList.contains("flat"), dot: row.querySelector(":scope > .dot")?.className, title: box(row.querySelector(".pane-row-clip")), row: box(row), mark: mark && box(mark), said: mark && mark.parentElement.getAttribute("aria-label"), text: mark && mark.textContent.trim() }; }); }');
        const row = (id) => rows.find((r) => r.id === id && !r.flat);
        assert.equal(row('merged').dot, 'dot working', 'the dot is still the agents');
        assert.equal(row('draft').dot, 'dot needs_input');
        assert.equal(row('open').dot, 'dot idle');
        assert.equal(row('plain').mark, null);
        assert.equal(row('merged').said, 'Open Pull request #388, merged');
        assert.equal(row('unknown').said, 'Open Pull request #1394');
        assert.equal(row('open').text, '#389');
        for (const r of rows) {
          if (r.id !== 'child') assert.ok(Math.abs(r.title.l - rows.find((o) => o.id === 'plain' && o.flat === r.flat).title.l) <= 1, r.id + ' title moved');
          if (r.mark) assert.ok(r.mark.l >= r.title.r && r.mark.r <= r.row.r - 8, JSON.stringify(r));
          if (r.mark) assert.ok(Math.abs((r.mark.t + r.mark.b) - (r.title.t + r.title.b)) <= 2.5, r.id + ' mark sits off the title line ' + JSON.stringify(r));
          assert.ok(Math.abs(r.row.h - rows.find((o) => o.id === 'plain').row.h) <= 1, r.id + ' row grew ' + JSON.stringify(r));
        }
        await hovered('[data-pane-row="merged"] .pane-row-pull');
        await run(() => document.querySelector('[data-pane-row="merged"] .pane-row-pull').click());
        assert.deepEqual(await run(() => [fixture.opened, fixture.links]), [[], ['org/repo#388']], 'the link leaves the thread alone');
        await run(() => document.querySelector('[data-pane-row="merged"]').click());
        assert.deepEqual(await run(() => fixture.opened.splice(0)), ['merged']);
        await run(() => fixture.desktop('code'));
        await wait(() => !!document.querySelector('[data-pane-row="term"]'));
        assert.equal(await run(() => document.querySelectorAll('.pull-mark').length), 0, 'a terminal has no pull request');

        // Phone, at an iPhone's width and at the narrowest one.
        await run(() => { fixture.links.length = 0; fixture.phone(); });
        await wait(() => !!document.querySelector('.ph-tl-in .pull-mark'));
        assert.deepEqual(await colours('.ph-tl-thread'), GITHUB);
        for (const width of [393, 320]) {
          win.setContentSize(width, 1100);
          await wait((width) => innerWidth === width, width);
          const list = await run('() => { ' + box + ' const words = (el) => { const r = document.createRange(), t = [...el.childNodes].filter((n) => n.nodeType === 3); r.setStartBefore(t[0]); r.setEndAfter(t.at(-1)); return box(r); }; return [...document.querySelectorAll(".ph-tl-thread")].map((row) => { const mark = row.querySelector(".pull-mark"), tap = row.parentElement.querySelector(":scope > .ph-tl-pull"); return { title: row.querySelector(".ph-tl-name").textContent, name: box(row.querySelector(".ph-tl-name")), age: box(row.querySelector(".ph-tl-age")), row: box(row), mark: mark && box(mark), number: mark && words(mark), time: words(row.querySelector(".ph-tl-age")), tap: tap && box(tap), said: tap && tap.getAttribute("aria-label") }; }); }');
          assert.ok(list.filter((r) => r.mark).length >= 8, 'in Pinned, Recent and the project');
          const right = list.find((r) => !r.mark).age.r;
          for (const r of list) {
            assert.ok(Math.abs(r.age.r - right) <= 1, r.title + ' age moved');
            assert.equal(!!r.mark, !!r.tap, r.title);
            if (!r.mark) continue;
            assert.ok(r.mark.l >= r.name.r + 8 && r.mark.r <= r.age.l - 8, r.title + ' overlaps ' + JSON.stringify(r));
            // The number and the time are both small and grey: they need room, the widest time included, and one baseline.
            assert.ok(r.time.l - r.number.r >= 18, r.title + ' number crowds the time ' + JSON.stringify(r));
            assert.ok(Math.abs(r.number.b - r.time.b) <= 0.5, r.title + ' number sits off the line of the time ' + JSON.stringify(r));
            assert.ok(Math.abs(r.time.r - right) <= 1, r.title + ' time leaves the right edge ' + JSON.stringify(r));
            assert.ok(r.tap.l <= r.mark.l && r.tap.r >= r.mark.r && r.tap.t <= r.mark.t && r.tap.b >= r.mark.b, r.title + ' tap misses the mark ' + JSON.stringify(r));
            assert.ok(r.tap.w >= 44 && r.tap.b <= r.row.b + 0.5 && r.tap.r <= r.age.l + 2, r.title + ' tap ' + JSON.stringify(r));
          }
        }
        assert.equal(await run(() => document.documentElement.scrollWidth <= innerWidth), true);
        assert.ok(await run(() => !!document.querySelector('.ph-tl-in .ph-tl-dot.work')), 'the dot still says an agent is working');
        await debug.sendCommand('Emulation.setDeviceMetricsOverride', { width: 393, height: 852, deviceScaleFactor: 1, mobile: true });
        await debug.sendCommand('Emulation.setTouchEmulationEnabled', { enabled: true });
        assert.ok(await run(() => matchMedia('(hover: none)').matches), 'a touch screen');
        await hovered('.ph-tl-pull');
        await run(() => document.querySelector('.ph-tl-pull[aria-label="Open Pull request #388, merged"]').click());
        assert.deepEqual(await run(() => [fixture.opened, fixture.links]), [[], ['https://github.com/org/repo/pull/388']]);
        app.exit(0);
      } catch (error) { console.error(error.stack); app.exit(1); } });
    `);
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5 });
  }
});
