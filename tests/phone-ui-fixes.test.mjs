import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';
import {
  formatAppBuildLine,
  formatBuildStamp,
  formatDaemonBuildLine,
  formatDevServerLine,
} from '../src/phone/buildSummary.ts';
import { plainSnippetParts } from '../src/globalSearch.ts';

test('buildSummary formats app version, commit stamp, Dev HMR host, and daemon build', () => {
  assert.equal(formatBuildStamp({ commit: 'eaf10f23a', dirty: false }), 'eaf10f23a');
  assert.equal(formatBuildStamp({ commit: 'eaf10f23a01e31e6', dirty: true }), 'eaf10f23a-dirty');
  assert.equal(formatBuildStamp({ commit: 'unknown', dirty: false }), null);
  assert.equal(formatBuildStamp(null), null);

  assert.equal(formatAppBuildLine('0.9.20', { commit: 'eaf10f23a', dirty: false }), 'Apex Deck 0.9.20 (eaf10f23a)');
  assert.equal(formatAppBuildLine('0.9.20', { commit: 'unknown', dirty: false }), 'Apex Deck 0.9.20');

  assert.equal(formatDevServerLine(true, 'https://macbook-pro.tail47d5c7.ts.net:8443/'), 'Dev HMR · macbook-pro.tail47d5c7.ts.net:8443');
  assert.equal(formatDevServerLine(false, 'https://macbook-pro.tail47d5c7.ts.net:8443/'), null);
  assert.equal(formatDevServerLine(true, 'capacitor://localhost/'), null);

  assert.equal(formatDaemonBuildLine('0.9.20', { commit: '0a7b0fb34', dirty: false }), 'apex-daemon 0.9.20 (0a7b0fb34)');
  assert.equal(formatDaemonBuildLine('0.9.20', null), 'apex-daemon 0.9.20');
  assert.equal(formatDaemonBuildLine(null, { commit: '0a7b0fb34', dirty: true }), 'Daemon build 0a7b0fb34-dirty');
  assert.equal(formatDaemonBuildLine(null, null), null);
});

test('plainSnippetParts strips raw Markdown while preserving match highlights and snake_case identifiers', () => {
  const s1 = '…fix/resolve-pr-119-121-conflicts`, `fix/ruleset-checks-mobile-dock`, `main` is *not* in this list. **Safe …';
  const i1 = s1.indexOf('ruleset');
  const p1 = plainSnippetParts(s1, [[i1, i1 + 7]]);
  assert.equal(p1.map((p) => p.text).join(''), '…fix/resolve-pr-119-121-conflicts, fix/ruleset-checks-mobile-dock, main is not in this list. Safe …');
  assert.deepEqual(p1.filter((p) => p.hit).map((p) => p.text), ['ruleset']);

  const s2 = '…clean (`CLEAN`), no `REVIEW_REQUIRED` / `CHANGES_REQUESTED`, see [CodeReview.tsx](file:///src/CodeReview.tsx) for _details_';
  const i2 = s2.indexOf('REVIEW_REQUIRED');
  const p2 = plainSnippetParts(s2, [[i2, i2 + 15]]);
  assert.equal(p2.map((p) => p.text).join(''), '…clean (CLEAN), no REVIEW_REQUIRED / CHANGES_REQUESTED, see CodeReview.tsx for details');
  assert.deepEqual(p2.filter((p) => p.hit).map((p) => p.text), ['REVIEW_REQUIRED']);

  const s3 = '### Summary\n> Check [PR #142](https://example.com/ruleset) soon';
  const i3 = s3.indexOf('ruleset');
  const p3 = plainSnippetParts(s3, [[i3, i3 + 7]]);
  assert.equal(p3.map((p) => p.text).join(''), 'Summary Check PR #142 soon');
  assert.deepEqual(p3.filter((p) => p.hit).map((p) => p.text), ['PR #142']);
});

test('mobile UI fixes: assistant inset, machine detail margins, tasks heading, picker focus/CTA, More back nav, version info, and Deck asks scroll', { timeout: 120000 }, async () => {
  const temp = await fs.mkdtemp(path.join(os.tmpdir(), 'apex-phone-ui-fixes-'));
  const fixture = `<html><meta name="viewport" content="width=device-width,initial-scale=1"><div id="root"></div>
    <script type="module">
    import React from 'react';
    import { createRoot } from 'react-dom/client';
    import { machinesKey } from '/src/phoneRules.ts';
    import '/src/styles.css';
    import '/src/phone/phone.css';
    import '/src/codeReview.css';
    import { PhoneApp } from '/src/phone/PhoneApp.tsx';
    import { TriageReviewerPicker } from '/src/TriageReviewerPicker.tsx';
    import { PhoneTasks } from '/src/phone/PhoneTasks.tsx';
    import { ComposerPanel } from '/src/phone/ComposerPanel.tsx';
    import { ComposerMenu } from '/src/ComposerTools.tsx';
    import { WorkSteps } from '/src/WorkSteps.tsx';
    import { PhoneMore } from '/src/phone/PhoneMore.tsx';
    import { refreshReview } from '/src/reviewQueue.ts';

    const assistant = {
      id: 'alfred', name: 'Alfred Dev', hostId: 'fixture-host', revision: 1,
      allowedFolders: [], projects: [], tasks: [], messages: [
        { id: 'm1', role: 'user', kind: 'message', at: 1, text: 'Hello' },
        { id: 'm2', role: 'assistant', kind: 'message', at: 2, text: 'Hi there.' },
      ],
    };
    const longText = Array.from({ length: 30 }, (_, i) => 'Paragraph ' + (i + 1) + ' with enough detail to push the thread past one screen height.').join('\\n\\n');
    const pane = {
      id: 'room-asks', kind: 'chat', workspaceId: 'ws-1', hostId: 'local', title: 'Group chat',
      started: true, participants: [{ id: 'flash', display_name: 'Flash', backend: { kind: 'agent', tool: 'codex' } }], options: {},
    };
    const session = {
      version: 1,
      workspaces: [{ id: 'ws-1', name: 'apex-deck', path: '/repo', hostId: 'local' }],
      panes: [pane],
      profiles: [],
      section: 'threads',
    };
    const machine = { id: 'local', name: 'MacBook Pro', kind: 'mac', url: 'ws://fixture', token: 'fixture' };
    window.WebSocket = class extends EventTarget {
      constructor() {
        super();
        queueMicrotask(() => this.dispatchEvent(new Event('open')));
      }
      close() { this.dispatchEvent(new Event('close')); }
      send(line) {
        const { id, cmd } = JSON.parse(line);
        const respond = (ok) => this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify({ id, ok }) }));
        if (cmd === 'hello') return queueMicrotask(() => respond({
          protocol: 1, host_id: 'fixture-host', boot_id: 'boot', last_seq: 0, resumed: false,
          version: '0.9.20', build_commit: '0a7b0fb34', build_dirty: false,
          capabilities: ['assistant_permissions_v1', 'assistant_delegation', 'assistant_workspace_v4', 'reply_suggestions_v1'],
        }));
        if (cmd === 'session_load') return queueMicrotask(() => respond(session));
        if (cmd === 'personal_list') return queueMicrotask(() => respond([assistant]));
        if (cmd === 'room_targets') return queueMicrotask(() => respond([]));
        if (cmd === 'agents_detect') return queueMicrotask(() => respond([]));
        if (cmd === 'chat_list') return queueMicrotask(() => respond([]));
        if (cmd === 'monitor_list') return queueMicrotask(() => respond([]));
        if (cmd === 'settings_load') return queueMicrotask(() => respond({ apexCodeMode: 'auto' }));
        if (cmd === 'room_state') return queueMicrotask(() => respond({
          room: 'room-asks', approvals: [], active: [], votes: [], pins: [], cut: {}, questions: [],
          snapshot: {
            options: { policy: 'everyone' },
            participants: pane.participants,
            transcript: [
              { seq: 1, at: 1, speaker: { kind: 'human' }, text: 'Clean up branches' },
              { seq: 2, at: 2, speaker: { kind: 'bot', id: 'flash' }, text: longText },
            ],
          },
        }));
        if (cmd === 'room_reply_decision') {
          // Delay offer so it arrives after the initial thread scroll, reproducing the real race.
          setTimeout(() => respond({
            mode: 'decisions',
            replySeq: 2,
            checkout: null,
            decision: {
              kind: 'question',
              key: 'q-dry-run',
              question: 'Delete both local and remote merged branches now, or dry-run only?',
              primary: 'Dry-run only',
              dismissible: true,
              turns: 1,
            },
          }), 80);
          return;
        }
        queueMicrotask(() => respond(null));
      }
    };
    localStorage.setItem(machinesKey(), JSON.stringify([machine]));

    const mode = new URLSearchParams(location.search).get('mode');
    if (mode === 'picker') {
      const backend = {
        host: { name: 'MacBook Pro' },
        call: async (cmd) => cmd === 'project_triage_reviewers'
          ? { reviewers: [{ id: 'p1', name: 'Negron', provider: 'Antigravity', model: 'Gemini', access: 'full', linked: false, eligible: true, destination: 'PR #144 · Negron' }] }
          : null,
      };
      createRoot(document.getElementById('root')).render(
        React.createElement('div', { className: 'ph-app' },
          React.createElement('div', { className: 'phone-frame' },
            React.createElement('div', { className: 'code-review mobile' },
              React.createElement(TriageReviewerPicker, {
                backend, cwd: '/repo', repository: 'l1quid8/Apex-Deck',
                pr: { number: 144, title: 'Fix', head: 'd356c4ad', baseHead: '0a7b0fb3', branch: 'fix', base: 'main', checks: 'passed', needsAttention: false, mergeReady: true, description: '', review: '', mergeState: 'CLEAN', roomId: null, workflow: null, builderName: null, viewerIsAuthor: true, author: 'l1quid8', additions: 1, deletions: 1 },
                mobile: true, disabled: false, note: '', onNote: () => {}, onAccepted: () => {},
              }))))
      );
    } else if (mode === 'tasks') {
      createRoot(document.getElementById('root')).render(
        React.createElement('div', { className: 'ph-app' },
          React.createElement('div', { className: 'phone-frame' },
            React.createElement(PhoneTasks, {
              rows: [], problems: [], covered: false, backendForRow: () => null,
              profiles: [], panes: [], onOpenThread: () => {},
            })))
      );
    } else if (mode === 'a11y') {
      let queueCalls = 0;
      const reviewBackend = {
        host: { id: 'local', name: 'MacBook Pro' },
        call: async (cmd) => {
          if (cmd !== 'project_triage_queue') return null;
          queueCalls += 1;
          const openNums = queueCalls === 1 ? [1, 2, 3] : [1, 2];
          return {
            repository: 'l1quid8/Apex-Deck',
            truncated: false,
            items: openNums.map((number) => ({
              number, title: 'PR ' + number, needsAttention: true, checks: 'passed', mergeReady: true,
              head: 'abc', baseHead: 'def', branch: 'b', base: 'main', description: '', review: '',
              mergeState: 'CLEAN', roomId: null, workflow: null, builderName: null, viewerIsAuthor: true,
              author: 'l1quid8', additions: 1, deletions: 1,
            })),
          };
        },
      };
      const hosts = [{ machine: { id: 'local', name: 'MacBook Pro' }, backend: reviewBackend }];
      const workspaces = [{ id: 'ws-1', hostId: 'local', name: 'apex-deck', path: '/repo' }];
      const realNow = Date.now;
      let offsetMs = 0;
      Date.now = () => realNow() + offsetMs;
      window.advanceReviewClock = (ms) => { offsetMs += ms; };
      window.setMoreCovered = () => {};
      function A11yHarness() {
        const [covered, setCovered] = React.useState(false);
        window.setMoreCovered = setCovered;
        return React.createElement('div', { className: 'ph-app' },
          React.createElement(PhoneMore, { hosts, workspaces, covered, onOpen: () => {} }),
          React.createElement(ComposerMenu, { phone: true, participants: [], servers: [], mods: [], planOn: false, trigger: null, choose: () => {} }),
          React.createElement(WorkSteps, {
            live: false,
            turn: {
              steps: [{ key: 't1', kind: 'tool', label: 'Search files', detail: null, output: null, output_cut: false, status: 'done', exit_code: 0, duration_ms: 10, folder: null, parent: null }],
              todo: [],
              timeline: [{ kind: 'activity', keys: ['t1'] }],
            },
          }),
          React.createElement(ComposerPanel, {
            onClose: () => {}, onPick: () => {}, files: [], onRemoveFile: () => {}, onTools: () => {},
            project: 'apex-deck', machine: 'MacBook Pro', onLocation: () => {}, plan: false,
            planPending: false, planDisabledReason: null, onPlanChange: () => {}, planError: null,
            onRunner: () => {},
          })
        );
      }
      createRoot(document.getElementById('root')).render(React.createElement(A11yHarness));
    } else {
      createRoot(document.getElementById('root')).render(React.createElement(PhoneApp));
    }
    </script></html>`;

  const server = await createServer({
    cacheDir: path.join(temp, 'cache'),
    logLevel: 'error',
    server: { port: 0 },
    plugins: [{
      name: 'phone-ui-fixes-fixture',
      configureServer(vite) {
        vite.middlewares.use('/__ui_fixes', async (_req, res) => {
          res.setHeader('Content-Type', 'text/html');
          res.end(await vite.transformIndexHtml('/__ui_fixes', fixture));
        });
      },
    }],
  });

  try {
    await server.listen();
    const baseUrl = server.resolvedUrls.local[0] + '__ui_fixes';
    const main = path.join(temp, 'main.cjs');
    await fs.writeFile(main, `
      const { app, BrowserWindow } = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => {
        try {
          const win = new BrowserWindow({ width: 393, height: 852, useContentSize: true, show: false, webPreferences: { backgroundThrottling: false } });
          const run = fn => win.webContents.executeJavaScript('(' + fn.toString() + ')()');
          const wait = async (fn, label) => {
            for (let i = 0; i < 400; i++) {
              if (await run(fn)) return;
              await new Promise(r => setTimeout(r, 25));
            }
            throw Error('Timed out: ' + label + '\\n' + await run(() => document.body.innerText));
          };

          // 1. Full PhoneApp checks: More back nav, Agents row inset, Settings build info, Machines dot + detail margins, Deck asks scroll.
          await win.loadURL(${JSON.stringify(baseUrl)});
          await wait(() => document.querySelector('.ph-tl-thread'), 'threads loaded');

          // Open Group chat and verify late-mounting Deck asks buttons stay inside the visible scroll viewport.
          await run(() => document.querySelector('.ph-tl-thread').click());
          await wait(() => [...document.querySelectorAll('.reply-decision button')].some(b => b.textContent.includes('Dry-run only')), 'Deck asks card mounted');
          await new Promise(r => setTimeout(r, 80));
          const askBounds = await run(() => {
            const chat = document.querySelector('.ph-chat').getBoundingClientRect();
            const btn = [...document.querySelectorAll('.reply-decision button')].find(b => b.textContent.includes('Dry-run only')).getBoundingClientRect();
            return { chatBottom: chat.bottom, btnBottom: btn.bottom };
          });
          assert.ok(askBounds.btnBottom <= askBounds.chatBottom + 2, 'Deck asks action button is visible without manual scroll: ' + JSON.stringify(askBounds));

          // Return to Threads, verify thread rows have no aria-haspopup (iOS VoiceOver button semantics).
          await run(() => document.querySelector('.ph-nav-back').click());
          await wait(() => document.querySelector('.ph-tabs [aria-label^="More"]'), 'tabs visible');
          const threadButtons = await run(() => [...document.querySelectorAll('.ph-tl-thread, .ph-tl-p')].map(el => ({ tag: el.tagName, type: el.getAttribute('type'), hasPopup: el.getAttribute('aria-haspopup') })));
          assert.ok(threadButtons.length > 0, 'thread and project rows rendered');
          assert.ok(threadButtons.every(b => b.tag === 'BUTTON' && b.type === 'button' && b.hasPopup === null), 'thread and project rows expose clean button semantics: ' + JSON.stringify(threadButtons));

          // Open More -> Agents: verify < More back button + h1 and Alfred Dev left inset.
          await run(() => document.querySelector('.ph-tabs [aria-label^="More"]').click());
          await wait(() => document.querySelector('.ph-more-tile'), 'more grid');
          await run(() => [...document.querySelectorAll('.ph-more-tile')].find(t => t.querySelector('strong').textContent === 'Agents').click());
          await wait(() => document.querySelector('.ph-assistant-row .ph-srow'), 'agents assistant row');
          assert.equal(await run(() => document.querySelector('.ph-head .ph-back')?.textContent?.trim()), 'More');
          assert.equal(await run(() => document.querySelector('.ph-head h1')?.textContent), 'Agents');
          const rowAlignment = await run(() => {
            const alfred = document.querySelector('.ph-assistant-row .ph-srow strong').getBoundingClientRect();
            const sibling = [...document.querySelectorAll('.ph-list > .ph-srow strong')].find(el => el.textContent.includes('Add assistant')).getBoundingClientRect();
            return { alfredLeft: alfred.left, siblingLeft: sibling.left };
          });
          assert.ok(rowAlignment.alfredLeft >= 18, 'Alfred Dev row is inset from the left screen edge: ' + JSON.stringify(rowAlignment));
          assert.ok(Math.abs(rowAlignment.alfredLeft - rowAlignment.siblingLeft) <= 1, 'Alfred Dev text aligns with sibling rows: ' + JSON.stringify(rowAlignment));

          // Back to More via < More button, then check Library and Code all show < More.
          await run(() => document.querySelector('.ph-head .ph-back').click());
          await wait(() => document.querySelector('.ph-more-tile'), 'back on More');
          for (const title of ['Library', 'Code']) {
            await win.webContents.executeJavaScript(\`[...document.querySelectorAll('.ph-more-tile')].find(t => t.querySelector('strong').textContent === \${JSON.stringify(title)}).click()\`);
            for (let i = 0; i < 400; i++) {
              if (await run(() => document.querySelector('.ph-head h1')?.textContent) === title) break;
              await new Promise(r => setTimeout(r, 25));
            }
            assert.equal(await run(() => document.querySelector('.ph-head h1')?.textContent), title, title + ' header');
            assert.equal(await run(() => document.querySelector('.ph-head .ph-back')?.textContent?.trim()), 'More', title + ' has < More back button');
            await run(() => document.querySelector('.ph-head .ph-back').click());
            await wait(() => document.querySelector('.ph-more-tile'), 'returned to More from ' + title);
          }

          // Open Settings: verify app version/commit and Dev HMR indicator.
          await run(() => document.querySelector('[aria-label="Settings"]').click());
          await wait(() => document.querySelector('.ph-foot'), 'settings footer');
          const settingsFoot = await run(() => document.querySelector('.ph-foot').textContent);
          assert.match(settingsFoot, /Apex Deck \\d+\\.\\d+\\.\\d+/, 'Settings shows app version: ' + settingsFoot);
          assert.match(settingsFoot, /Dev HMR · /, 'Settings shows Dev HMR server in dev mode: ' + settingsFoot);

          // Open Machines: verify dot spacing and then open MacBook Pro detail.
          await run(() => [...document.querySelectorAll('.ph-srow')].find(b => b.textContent.includes('Machines')).click());
          await wait(() => document.querySelector('.ph-group .ph-srow .ph-dot'), 'machines dot');
          const dotMargin = await run(() => parseFloat(getComputedStyle(document.querySelector('.ph-group .ph-srow small .ph-dot')).marginRight));
          assert.ok(dotMargin >= 5, 'Machines status dot has right spacing: ' + dotMargin);
          await run(() => document.querySelector('.ph-group .ph-srow').click());
          await wait(() => [...document.querySelectorAll('button')].some(b => b.textContent === 'Unpair…'), 'machine detail');
          const detailMetrics = await run(() => {
            const row = [...document.querySelectorAll('button')].find(b => b.textContent === 'Unpair…');
            const btn = { left: row.querySelector('strong').getBoundingClientRect().left, right: row.getBoundingClientRect().right - parseFloat(getComputedStyle(row).paddingRight) };
            const foot = document.querySelector('.ph-foot')?.textContent ?? '';
            return { left: btn.left, rightGap: innerWidth - btn.right, foot };
          });
          assert.ok(detailMetrics.left >= 12 && detailMetrics.rightGap >= 12, 'Unpair… has horizontal inset: ' + JSON.stringify(detailMetrics));
          assert.match(detailMetrics.foot, /apex-daemon 0\\.9\\.20 \\(0a7b0fb34\\)/, 'Machine Detail shows host daemon version and commit: ' + detailMetrics.foot);

          // 2. Tasks standalone check: no duplicate <h2>Tasks</h2> in toolbar, Select mode keeps compact heading.
          await win.loadURL(${JSON.stringify(baseUrl + '?mode=tasks')});
          await wait(() => document.querySelector('.workspace-tasks-toolbar'), 'tasks toolbar');
          assert.equal(await run(() => document.querySelector('.workspace-tasks-toolbar h2')), null, 'Tasks hides duplicate h2 on phone');
          await run(() => document.querySelector('[aria-label="Select tasks"]').click());
          await wait(() => document.querySelector('.workspace-tasks-toolbar h2')?.textContent === 'Select tasks', 'select mode heading');
          assert.equal(await run(() => getComputedStyle(document.querySelector('.workspace-tasks-toolbar h2')).fontSize), '15px');

          // 3. Ask an Agent picker checks: button semantics, focus on dialog instead of X, muted disabled CTA.
          await win.loadURL(${JSON.stringify(baseUrl + '?mode=picker')});
          await wait(() => document.querySelector('.cr-ask-review'), 'ask agent trigger');
          const triggerAttrs = await run(() => {
            const b = document.querySelector('.cr-ask-review');
            return { type: b.getAttribute('type'), hasPopup: b.getAttribute('aria-haspopup') };
          });
          assert.deepEqual(triggerAttrs, { type: 'button', hasPopup: null });
          await run(() => document.querySelector('.cr-ask-review').click());
          await wait(() => document.querySelector('.cr-reviewer-picker[open] .cr-reviewer-row'), 'picker open');
          const pickerState = await run(() => {
            const dialog = document.querySelector('.cr-reviewer-picker');
            const closeBtn = dialog.querySelector('header button');
            const sendBtn = dialog.querySelector('.cr-review-send');
            return {
              closeFocused: document.activeElement === closeBtn,
              dialogFocused: document.activeElement === dialog,
              sendDisabled: sendBtn.disabled,
              sendBg: getComputedStyle(sendBtn).backgroundColor,
              sendOpacity: getComputedStyle(sendBtn).opacity,
            };
          });
          assert.equal(pickerState.closeFocused, false, 'Close button does not steal initial focus on open');
          assert.equal(pickerState.dialogFocused, true, 'Dialog container receives initial focus');
          assert.equal(pickerState.sendDisabled, true);
          assert.equal(pickerState.sendBg, 'rgb(35, 35, 35)', 'Disabled Choose an agent CTA uses muted dark fill');
          assert.equal(pickerState.sendOpacity, '1');

          // 4. VoiceOver & background Code Review refresh checks (Opussy items 2 & 4).
          await win.loadURL(${JSON.stringify(baseUrl + '?mode=a11y')});
          await wait(() => document.querySelector('[aria-label="Code Review. 3 awaiting review"]'), 'initial 3 awaiting review');
          // Advance clock past 5s stale window and reveal PhoneMore: background refresh should update to 2 awaiting review.
          await run(() => { window.setMoreCovered(true); window.advanceReviewClock(6000); });
          await run(() => window.setMoreCovered(false));
          await wait(() => document.querySelector('[aria-label="Code Review. 2 awaiting review"]'), 'refreshed 2 awaiting review');

          const a11yChecks = await run(() => {
            const plus = document.querySelector('.composer-plus.ph-add');
            const summary = document.querySelector('.work-steps-activity > summary');
            const summarySpan = summary?.querySelector('span');
            const runnerIcons = [...document.querySelectorAll('.ph-composer-row .ph-composer-icon')].map((el) => el.getAttribute('aria-hidden'));
            return {
              plusHasPopup: plus?.getAttribute('aria-haspopup'),
              summaryAriaLabel: summary?.getAttribute('aria-label'),
              summarySpanHidden: summarySpan?.getAttribute('aria-hidden'),
              summarySpanText: summarySpan?.textContent,
              allIconsHidden: runnerIcons.length > 0 && runnerIcons.every((v) => v === 'true'),
            };
          });
          assert.equal(a11yChecks.plusHasPopup, null, 'Alfred + button omits aria-haspopup on phone');
          assert.equal(a11yChecks.summaryAriaLabel, 'Used 1 tool', 'WorkSteps summary sets explicit aria-label');
          assert.equal(a11yChecks.summarySpanHidden, 'true', 'WorkSteps summary hides duplicate visual text from VoiceOver');
          assert.equal(a11yChecks.summarySpanText, 'Used 1 tool');
          assert.equal(a11yChecks.allIconsHidden, true, 'ComposerPanel decorative icons (including Goal/Loop glyphs) are aria-hidden');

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
