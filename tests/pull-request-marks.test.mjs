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
  f.desktop = (section = 'threads', showPulls = true) => root.render(React.createElement(ProjectSidebar, {
    backend: {}, showPulls, section, workspaces, panes: section === 'code' ? [{ id: 'term', workspaceId: 'w1', kind: 'terminal', title: 'Shell', pr: pr(1, 'open') }] : panes,
    deleting: new Set(), activeWorkspace: 'w1', focusedPane: 'open', hosts: [], attention: { draft: { kind: 'needs_input', note: 'Waiting for you' } }, threadStatus: {},
    statusOf: (p) => p.id === 'merged' ? 'working' : p.id === 'draft' ? 'needs_input' : 'idle', programOf: () => '', paneRename: {}, workspaceRename: {},
    paneMenu: () => [], projectMenu: () => [], onOpenPane: (p) => onOpen(p.id), onOpenPull: (p) => f.links.push(p.repo + '#' + p.number),
    onTogglePin: noop, onRenamePane: noop, onRenameWorkspace: noop, onProjectClick: noop, onProjectPin: noop, onReorderProject: noop, onNewIn: noop,
    onAddWorkspace: async () => {}, onManageHosts: noop, appearanceOpen: false, settingsOpen: false, onOpenAppearance: noop, onOpenSettings: noop, onRestore: noop,
    style: { height: 800, width: 240 },
  }));
  const phoneWorkspaces = [...workspaces, { id: 'w2', name: 'A project with a name too long for any phone to show', path: '/repo/long', hostId: 'local' }];
  const phonePanes = [...panes, { ...pane('long', 'Long project', 2 * min, { pr: pr(1395, 'open') }), workspaceId: 'w2' }];
  f.phone = (showPulls = true) => root.render(React.createElement('div', { className: 'ph-app' }, React.createElement('div', { className: 'phone-frame' }, React.createElement(ThreadList, {
    showPulls,
    sections: sidebarSections(phonePanes, phoneWorkspaces, 'threads', new Set()), workspaces: phoneWorkspaces, links: [{ id: 'local', name: 'MacBook Pro', kind: 'mac', status: 'online' }],
    folded: {}, draft: null, waiting: {}, busy: { [machineThreadKey('local', 'merged')]: ['a'], [machineThreadKey('local', 'long')]: ['a'], [machineThreadKey('local', 'child')]: ['b', 'b'] }, nameOf: (id) => id === 'a' ? 'Opussy' : 'Gemini Flash Thinking', loaded: true, covered: false, now, machineIcon: () => null,
    onToggle: noop, onOpen, onThreadMenu: noop, onProjectMenu: noop, onMachines: noop, onRetry: noop, archived: 0,
  }))));
  f.desktop();
</script></body></html>`;

test('desktop and phone show a pull request under the title, in GitHub\'s colours, as its own link', { timeout: 120000 }, async () => {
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
        // Every row at rest and again with its buttons out, as under the pointer.
        const measure = () => run(() => {
          const box = (el) => { const b = el.getBoundingClientRect(); return { l: b.left, r: b.right, t: b.top, b: b.bottom, w: b.width, h: b.height, y: (b.top + b.bottom) / 2 }; };
          const at = (x, y) => { const hit = document.elementFromPoint(x, y); return hit?.closest('.pane-row-pull') ? 'pull' : hit?.closest('[data-pane-row]')?.dataset.paneRow ?? String(hit?.className); };
          return [...document.querySelectorAll('[data-pane-row]')].map((row) => {
            row.scrollIntoView({ block: 'center' });
            const mark = row.querySelector('.pull-mark'), tap = row.querySelector('.pane-row-pull'), t = box(row.querySelector('.pane-row-clip')), m = mark && box(mark);
            // Everything else the row can show, which stays on the title's line.
            const beside = ['.dot', '.sub-thread-toggle', '.sub-thread-mark', '.flag', '.unread-mark', '.row-acts'].map((s) => [s, row.querySelector(':scope > ' + s)]).filter(([, el]) => el?.getClientRects().length).map(([s, el]) => [s, box(el).y]);
            return { id: row.dataset.paneRow, flat: row.classList.contains('flat'), dot: row.querySelector(':scope > .dot')?.className, title: t, row: box(row), mark: m, icon: mark && box(mark.querySelector('svg')), beside,
              hits: mark && [at(m.l + 1, m.y), at(m.r - 1, m.y), at(t.l + 2, t.y), at(t.l + 2, t.b - 2)], said: tap?.getAttribute('aria-label'), text: mark?.textContent.trim() };
          });
        });
        const rows = await measure();
        const row = (id) => rows.find((r) => r.id === id && !r.flat);
        assert.equal(row('merged').dot, 'dot working', 'the dot is still the agents');
        assert.equal(row('draft').dot, 'dot needs_input');
        assert.equal(row('open').dot, 'dot idle');
        assert.equal(row('plain').mark, null);
        assert.equal(row('merged').said, 'Open Pull request #388, merged');
        assert.equal(row('unknown').said, 'Open Pull request #1394');
        assert.equal(row('open').text, '#389');
        assert.ok(row('draft').beside.some(([s]) => s === '.flag') && row('merged').beside.some(([s]) => s === '.sub-thread-toggle') && row('child').beside.some(([s]) => s === '.sub-thread-mark'), 'the rows show what they must line up');
        const plain = (list, r) => list.find((o) => o.id === 'plain' && o.flat === r.flat);
        for (const theme of ['classic', 'glass', 'clay']) {
          await run((theme) => { document.documentElement.dataset.deckTheme = theme; }, theme);
          const rest = await measure();
          await run(() => document.head.insertAdjacentHTML('beforeend', '<style id="acts">.pane-row > .row-acts { display: inline-flex !important; }</style>'));
          const lit = await measure();
          await run(() => document.getElementById('acts').remove());
          for (const list of [rest, lit]) for (const r of list) {
            const said = r.id + ' in ' + theme + ' ' + JSON.stringify(r);
            if (r.id !== 'child') assert.ok(Math.abs(r.title.l - plain(list, r).title.l) <= 1, 'title moved: ' + said);
            for (const [what, y] of r.beside) assert.ok(Math.abs(y - r.title.y) <= 1.5, what + ' left the title line: ' + said);
            assert.ok(Math.abs((r.title.y - r.row.t) - (plain(list, r).title.y - plain(list, r).row.t)) <= 0.5, 'the title sits lower than its neighbours: ' + said);
            if (!r.mark) continue;
            // Under the title, where titles start, inside a row that grew by about one small line.
            assert.ok(r.icon.t >= r.title.b - 1 && r.mark.b <= r.row.b - 4, 'not under the title: ' + said);
            assert.ok(Math.abs(r.icon.l - r.title.l) <= 1, 'not where titles start: ' + said);
            assert.ok(r.row.h - plain(list, r).row.h >= 12 && r.row.h - plain(list, r).row.h <= 20, 'row height: ' + said);
            assert.deepEqual(r.hits, ['pull', 'pull', r.id, r.id], 'the number opens GitHub and the title the thread: ' + said);
          }
          // The title has its line to itself again, and the number holds still when the buttons appear.
          for (const r of rest) if (r.beside.length === 1) assert.ok(Math.abs(r.title.r - plain(rest, r).title.r) <= 1, 'title cut short: ' + r.id + ' in ' + theme);
          rest.forEach((r, i) => { if (r.mark) assert.ok(Math.abs(r.mark.l - lit[i].mark.l) <= 0.5 && Math.abs((r.mark.t - r.row.t) - (lit[i].mark.t - lit[i].row.t)) <= 0.5 + Math.max(0, plain(lit, r).row.h - plain(rest, r).row.h), 'the number jumps: ' + r.id + ' in ' + theme); });
        }
        await hovered('[data-pane-row="merged"] .pane-row-pull');
        await run(() => document.querySelector('[data-pane-row="merged"] .pane-row-pull').click());
        assert.deepEqual(await run(() => [fixture.opened, fixture.links]), [[], ['org/repo#388']], 'the link leaves the thread alone');
        await run(() => document.querySelector('[data-pane-row="merged"]').click());
        assert.deepEqual(await run(() => fixture.opened.splice(0)), ['merged']);
        // Turned off in Settings: no number, nothing left to click there, and a row as short as any other.
        await run(() => fixture.desktop('threads', false));
        await wait(() => !document.querySelector('.pull-mark'));
        const off = await measure();
        assert.equal(await run(() => document.querySelectorAll('.pane-row-pull, .has-pull').length), 0);
        for (const r of off) if (r.id !== 'draft' && r.id !== 'merged') assert.ok(Math.abs(r.row.h - plain(off, r).row.h) <= 1, 'still leaves room for the number: ' + JSON.stringify(r));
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
          const list = await run(() => {
            const box = (el) => { const b = el.getBoundingClientRect(); return { l: b.left, r: b.right, t: b.top, b: b.bottom, w: b.width, h: b.height }; };
            const words = (el) => { const r = document.createRange(), t = [...el.childNodes].filter((n) => n.nodeType === 3); r.setStartBefore(t[0]); r.setEndAfter(t.at(-1)); return box(r); };
            // What a finger lands on there: the pull request, the thread, or something else.
            const at = (x, y) => { const hit = document.elementFromPoint(x, y); return hit?.closest('.ph-tl-pull') ? 'pull' : hit?.closest('.ph-tl-thread') ? 'thread' : String(hit?.className); };
            return [...document.querySelectorAll('.ph-tl-thread')].map((row) => {
              row.scrollIntoView({ block: 'center' });
              const mark = row.querySelector('.pull-mark'), tap = row.parentElement.querySelector(':scope > .ph-tl-pull'), name = row.querySelector('.ph-tl-name'), l2 = row.querySelector('.ph-tl-l2'), work = row.querySelector('.ph-tl-work'), where = row.querySelector('.ph-tl-where');
              const n = words(name), m = mark && box(mark);
              return { title: name.textContent, name: box(name), text: n, age: box(row.querySelector('.ph-tl-age')), row: box(row),
                status: l2 && { ...box(l2), text: words(l2.lastElementChild), cut: l2.lastElementChild.scrollWidth > l2.lastElementChild.clientWidth, end: Math.max(...[...l2.children].map((el) => box(el).r)),
                  whole: work && words(work).w <= box(work).w + 0.01, where: where ? box(where).w : null },
                mark: m, icon: mark && box(mark.querySelector('svg')), number: mark && words(mark), tap: tap && box(tap),
                hits: mark && { mark: [at(m.l + 1, m.t + 1), at(m.r - 1, m.b - 1)], title: [at(n.l + 2, (n.t + n.b) / 2), at(n.l + 30, (n.t + n.b) / 2)], status: l2 && at(box(l2).l + 2, box(l2).b - 4) },
                dotted: !!mark && getComputedStyle(mark, '::after').content === '"·"' && getComputedStyle(mark, '::after').visibility === 'visible' };
            });
          });
          assert.ok(list.filter((r) => r.mark).length >= 8, 'in Pinned, Recent and the project');
          const right = list.find((r) => !r.mark).age.r;
          for (const r of list) {
            const said = r.title + ' at ' + width + ' ' + JSON.stringify(r);
            assert.ok(Math.abs(r.age.r - right) <= 1, 'age moved: ' + said);
            assert.equal(!!r.mark, !!r.tap, said);
            // The title has its line to itself, up to the age.
            assert.ok(Math.abs(r.age.l - r.name.r - 12) <= 1, 'title cut short: ' + said);
            if (r.status) assert.ok(r.status.end <= r.status.r + 0.5, 'status cut without an ellipsis: ' + said);
            if (!r.mark) continue;
            // The mark sits under it, always where titles start; whatever else the line says follows it.
            assert.ok(r.icon.t >= r.name.b - 1 && r.number.b <= r.row.b - 5, 'not under the title: ' + said);
            assert.ok(Math.abs(r.icon.l - r.name.l) <= 1, 'not where titles start: ' + said);
            if (r.status) {
              assert.ok(r.status.l - r.number.r >= 8 && r.status.l - r.number.r <= 18, 'the status does not follow the number: ' + said);
              assert.ok(Math.abs(r.number.b - r.status.text.b) <= 0.5, 'off the line of the status: ' + said);
              assert.equal(r.hits.status, 'thread', 'the status opens the thread: ' + said);
            }
            assert.equal(r.dotted, !!r.status, 'a separator only between two things: ' + said);
            assert.ok(r.mark.r <= right, 'runs off the row: ' + said);
            assert.deepEqual([r.hits.mark, r.hits.title], [['pull', 'pull'], ['thread', 'thread']], said);
            assert.ok(r.tap.w >= 44 && r.tap.h >= 28 && r.tap.b <= r.row.b + 0.5, 'hard to tap: ' + said);
          }
          const long = list.filter((r) => r.title === 'Long project' && r.status.cut);
          assert.ok(long.length, 'a long project name gives way to the number');
          assert.ok(long.every((r) => r.status.whole), 'and before the agents do ' + JSON.stringify(long));
          assert.ok(list.every((r) => r.status?.where == null || r.status.where >= 20), 'but never down to a bare "in" ' + JSON.stringify(list.map((r) => r.status)));
        }
        assert.equal(await run(() => document.documentElement.scrollWidth <= innerWidth), true);
        assert.ok(await run(() => !!document.querySelector('.ph-tl-in .ph-tl-dot.work')), 'the dot still says an agent is working');
        await debug.sendCommand('Emulation.setDeviceMetricsOverride', { width: 393, height: 852, deviceScaleFactor: 1, mobile: true });
        await debug.sendCommand('Emulation.setTouchEmulationEnabled', { enabled: true });
        assert.ok(await run(() => matchMedia('(hover: none)').matches), 'a touch screen');
        await hovered('.ph-tl-pull');
        await run(() => document.querySelector('.ph-tl-pull[aria-label="Open Pull request #388, merged"]').click());
        assert.deepEqual(await run(() => [fixture.opened, fixture.links]), [[], ['https://github.com/org/repo/pull/388']]);
        // Turned off in Settings: a tap where the number was opens the thread, like the rest of the row.
        const spot = await run(() => { fixture.links.length = 0; const b = document.querySelector('.ph-tl-pull[aria-label="Open Pull request #388, merged"]').getBoundingClientRect(); return [b.left + b.width / 2, b.top + b.height / 2]; });
        await run(() => fixture.phone(false));
        await wait(() => !document.querySelector('.pull-mark'));
        assert.equal(await run(() => document.querySelectorAll('.ph-tl-pull, .ph-tl-row').length), 0);
        await run((x, y) => document.elementFromPoint(x, y).closest('button').click(), ...spot);
        assert.deepEqual(await run(() => [fixture.opened.length, fixture.links]), [1, []], 'the thread opens, not GitHub');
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
