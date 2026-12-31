import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";
import {
  EMPTY_FEEDBACK_NOTICE,
  FEEDBACK_NOTICE_MS,
  expireFeedbackNotice,
  nextFeedbackNotice,
} from "../src/phone/feedbackNotice.ts";

test("feedback notice state uses a 15-30s default timeout and monotonic ids", () => {
  assert.ok(FEEDBACK_NOTICE_MS >= 15_000 && FEEDBACK_NOTICE_MS <= 30_000, `expected 15-30s timeout, got ${FEEDBACK_NOTICE_MS}`);
  assert.equal(FEEDBACK_NOTICE_MS, 20_000);

  // Clearing an already-empty notice is a referential no-op.
  assert.equal(nextFeedbackNotice(EMPTY_FEEDBACK_NOTICE, ""), EMPTY_FEEDBACK_NOTICE);

  // Repeating the exact same alert text gets a new id so its countdown resets.
  const first = nextFeedbackNotice(EMPTY_FEEDBACK_NOTICE, "Compacting: an agent is summing up the chat…");
  assert.deepEqual(first, { id: 1, text: "Compacting: an agent is summing up the chat…" });

  const repeated = nextFeedbackNotice(first, "Compacting: an agent is summing up the chat…");
  assert.deepEqual(repeated, { id: 2, text: "Compacting: an agent is summing up the chat…" });

  // An expired timer from an earlier alert must never clear a newer alert.
  assert.equal(expireFeedbackNotice(repeated, first.id), repeated);

  // The active alert's own timer clears the text while keeping the id monotonic.
  const expired = expireFeedbackNotice(repeated, repeated.id);
  assert.deepEqual(expired, { id: 2, text: "" });

  // A subsequent alert after clearing never reuses a prior id.
  const afterClear = nextFeedbackNotice(expired, "Could not fork.");
  assert.deepEqual(afterClear, { id: 3, text: "Could not fork." });

  // Manual dismissal clears text and keeps id monotonic.
  const dismissed = nextFeedbackNotice(afterClear, "");
  assert.deepEqual(dismissed, { id: 3, text: "" });
  assert.equal(expireFeedbackNotice(dismissed, afterClear.id), dismissed);
});

test("phone feedback stays near the header in threads and across tabs and auto-dismisses", async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), "deck-phone-feedback-"));
  const html = `<div id="root"></div><script type="module">
    import React from 'react';
    import { createRoot } from 'react-dom/client';

    // Capture only the notice auto-dismiss timers so the test verifies the exact delay and fires them deterministically.
    const realSetTimeout = window.setTimeout.bind(window);
    const realClearTimeout = window.clearTimeout.bind(window);
    const tracked = new Map();
    const history = [];
    let nextHandle = 900000;
    window.__noticeTimers = {
      tracked,
      history,
      active() { return [...tracked.values()].map(({ handle, delay }) => ({ handle, delay })); },
      fireLatest() {
        const entry = [...tracked.values()].at(-1);
        if (!entry) return false;
        tracked.delete(entry.handle);
        entry.fn();
        return true;
      },
    };
    const { FEEDBACK_NOTICE_MS } = await import('/src/phone/feedbackNotice.ts');
    window.setTimeout = (fn, delay, ...args) => {
      if (delay === FEEDBACK_NOTICE_MS) {
        const handle = ++nextHandle;
        const entry = { handle, delay, fn: () => fn(...args), cleared: false };
        tracked.set(handle, entry);
        history.push({ event: 'set', handle, delay });
        return handle;
      }
      return realSetTimeout(fn, delay, ...args);
    };
    window.clearTimeout = (handle) => {
      if (tracked.has(handle)) {
        tracked.delete(handle);
        history.push({ event: 'clear', handle });
        return;
      }
      return realClearTimeout(handle);
    };

    const { PhoneApp } = await import('/src/phone/PhoneApp.tsx');
    const { machinesKey } = await import('/src/phoneRules.ts');
    await import('/src/styles.css');
    await import('/src/bot-chip-styles.css');
    await import('/src/phone/phone.css');
    await import('/src/phone/phone-themes.css');

    const bot = { id: 'bot', display_name: 'Negron', persona: '', access: 'read', effort: null, backend: { kind: 'scripted', lines: ['[pass]'] } };
    const session = {
      version: 1,
      workspaces: [{ id: 'w', name: 'Project', path: '/tmp/project' }],
      panes: [{ id: 'r', workspaceId: 'w', kind: 'chat', title: 'Test thread', activeAt: Date.now() }],
      profiles: [bot],
      activeWorkspace: 'w',
      focusedPane: 'r',
      section: 'threads',
      gridLayout: null,
    };
    let resolveCompact = null;
    window.__finishCompact = () => { if (resolveCompact) { const fn = resolveCompact; resolveCompact = null; fn(); } };
    const sockets = [];
    let eventSeq = 0;
    window.__emitRoomEvent = (event) => {
      const seq = ++eventSeq;
      for (const ws of sockets) ws.emit('message', { data: JSON.stringify({ seq, event: 'room-event', payload: { room: 'r', event } }) });
    };

    window.WebSocket = class {
      listeners = {};
      constructor() {
        sockets.push(this);
        realSetTimeout(() => this.emit('open', {}), 0);
      }
      addEventListener(name, fn) { (this.listeners[name] ??= []).push(fn); }
      emit(name, event) { for (const fn of this.listeners[name] ?? []) fn(event); }
      close() { this.emit('close', {}); }
      send(line) {
        const frame = JSON.parse(line);
        const reply = (ok) => realSetTimeout(() => this.emit('message', { data: JSON.stringify({ id: frame.id, ok }) }), 0);
        switch (frame.cmd) {
          case 'hello': reply({ protocol: 1, host_id: 'h', boot_id: 'b', last_seq: 0, resumed: false, max_frame_bytes: 8 * 1024 * 1024, capabilities: ['auto_resets_v1'] }); return;
          case 'auto_resets_get': reply({ enabled: true, notice: true, leadSeconds: 600, results: [] }); return;
          case 'agents_list': reply([bot]); return;
          case 'session_load': reply(session); return;
          case 'library_list': case 'monitor_list': case 'agents_detect': case 'agent_models': case 'room_bot_models': case 'chat_list': case 'personal_list':
            reply([]); return;
          case 'room_list': reply({ rooms: [] }); return;
          case 'room_state':
            reply({
              snapshot: { id: 'r', kind: 'work', participants: [bot], transcript: [{ seq: 1, speaker: { kind: 'human' }, text: 'Hello', at: 1 }], options: { policy: 'mention', max_bot_hops: null, status_emojis: false }, pins: [], compaction: null, usage: {}, changes: [] },
              approvals: [], questions: [], active: [], progress: {}, plans: {}, mounts: [],
            });
            return;
          case 'room_subscribe': reply({ ok: true }); return;
          case 'room_targets': reply(['bot']); return;
          case 'room_steps': reply(null); return;
          case 'room_compact':
            resolveCompact = () => reply({ ok: true });
            return;
          default:
            reply(null);
        }
      }
    };

    localStorage.setItem(machinesKey(), JSON.stringify([{ id: 'local', name: 'Test Mac', kind: 'mac', url: 'ws://127.0.0.1:9', token: 't' }]));
    localStorage.setItem('apex-deck.phone.session.v1', JSON.stringify(session));
    createRoot(document.getElementById('root')).render(React.createElement(PhoneApp));
  </script>`;

  const server = await createServer({
    cacheDir: path.join(temp, "cache"),
    server: { port: 0 },
    logLevel: "error",
    plugins: [{
      name: "phone-feedback-fixture",
      enforce: "pre",
      configureServer(s) {
        s.middlewares.use("/__phone_feedback", async (_req, res) => {
          res.setHeader("Content-Type", "text/html");
          res.end(await s.transformIndexHtml("/__phone_feedback", html));
        });
      },
    }],
  });

  try {
    await server.listen();
    const main = path.join(temp, "main.cjs");
    fs.writeFileSync(main, `
      const { app, BrowserWindow } = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => {
        try {
          const win = new BrowserWindow({ show: false, width: 430, height: 900, webPreferences: { offscreen: true } });
          const run = (code) => win.webContents.executeJavaScript(code);
          const wait = async (expr, label) => {
            for (let i = 0; i < 300; i++) {
              if (await run(expr)) return;
              await new Promise((r) => setTimeout(r, 20));
            }
            const dump = await run('document.body.innerText.slice(0, 600)').catch(() => '');
            throw new Error('Timed out waiting for: ' + label + '\\nDOM: ' + dump);
          };
          await win.loadURL('http://localhost:${server.httpServer.address().port}/__phone_feedback');
          await wait('!!document.querySelector(".ph-tabs, .ph-tl-thread")', 'initial phone shell');
          // Switch to Threads tab if another tab opened first.
          if (!(await run('[...document.querySelectorAll(".ph-tl-thread")].some(b => b.textContent.includes("Test thread"))'))) {
            await run('[...document.querySelectorAll(".ph-tabs button")].find(b => b.getAttribute("aria-label") === "Threads")?.click()');
          }
          await wait('[...document.querySelectorAll(".ph-tl-thread")].some(b => b.textContent.includes("Test thread"))', 'thread row');
          await run('[...document.querySelectorAll(".ph-tl-thread")].find(b => b.textContent.includes("Test thread")).click()');
          await wait('!!document.querySelector(".ph-crew") && !!document.querySelector("textarea")', 'thread view with agent picker');

          const sendCommand = async (cmd) => {
            await run(\`(() => {
              const ta = document.querySelector('textarea');
              const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set;
              setter.call(ta, \${JSON.stringify(cmd)});
              ta.dispatchEvent(new Event('input', { bubbles: true }));
            })()\`);
            await wait('!document.querySelector(".ph-send").disabled', 'send enabled for ' + cmd);
            await run('document.querySelector(".ph-send").click()');
          };

          const checkBelowCrew = async (expectedText) => {
            await wait(\`document.querySelector('.ph-feedback')?.textContent?.includes(\${JSON.stringify(expectedText)}) === true\`, 'feedback: ' + expectedText);
            const layout = await run(\`(() => {
              const nav = document.querySelector('.ph-nav');
              const crew = document.querySelector('.ph-crew');
              const feedback = document.querySelector('.ph-feedback');
              const navRect = nav.getBoundingClientRect();
              const crewRect = crew.getBoundingClientRect();
              const fbRect = feedback.getBoundingClientRect();
              const domAfter = Boolean(crew.compareDocumentPosition(feedback) & Node.DOCUMENT_POSITION_FOLLOWING);
              return { navBottom: navRect.bottom, crewTop: crewRect.top, crewBottom: crewRect.bottom, fbTop: fbRect.top, fbHeight: fbRect.height, domAfter };
            })()\`);
            assert.equal(layout.domAfter, true, 'feedback must follow agent picker in DOM: ' + JSON.stringify(layout));
            assert.ok(layout.crewTop >= layout.navBottom - 1, 'agent picker stays directly below nav: ' + JSON.stringify(layout));
            assert.ok(layout.fbTop >= layout.crewBottom - 1, 'feedback renders below agent picker: ' + JSON.stringify(layout));
            assert.ok(layout.fbHeight > 0, 'feedback row is visible');
          };

          // 1. Compaction alert renders below agent picker and schedules a 20s auto-dismiss timer.
          await sendCommand('/compact');
          await checkBelowCrew('Compacting: an agent is summing up the chat');
          const compactTimers = await run('window.__noticeTimers.active()');
          assert.equal(compactTimers.length, 1);
          assert.equal(compactTimers[0].delay, 20000);

          // Completing compaction replaces the notice, cancels the first timer, starts a fresh 20s timer, and auto-dismisses.
          await run('window.__finishCompact()');
          await checkBelowCrew('Compacted. The agents now see a summary');
          const doneTimers = await run('window.__noticeTimers.active()');
          assert.equal(doneTimers.length, 1);
          assert.notEqual(doneTimers[0].handle, compactTimers[0].handle, 'completion replaces prior timer');
          await run('window.__noticeTimers.fireLatest()');
          await wait('!document.querySelector(".ph-feedback")', 'compacted notice auto-dismissed');

          // 2. Non-compaction slash command alert (/diff) also renders below agent picker and auto-dismisses.
          await sendCommand('/diff');
          await checkBelowCrew('Changes open on your Mac for now');
          const diffTimer1 = (await run('window.__noticeTimers.active()'))[0];
          assert.equal(diffTimer1.delay, 20000);

          // Triggering the exact same alert text again resets the timer to a fresh handle.
          await sendCommand('/diff');
          await wait(\`window.__noticeTimers.active().length === 1 && window.__noticeTimers.active()[0].handle !== \${diffTimer1.handle}\`, 'identical alert resets countdown');
          await run('window.__noticeTimers.fireLatest()');
          await wait('!document.querySelector(".ph-feedback")', 'repeated alert auto-dismissed');

          // 3. Room event alert (journal_warning) also renders below agent picker and auto-dismisses.
          await run('window.__emitRoomEvent({ type: "journal_warning", error: "Disk almost full." })');
          await checkBelowCrew('Disk almost full.');
          assert.equal((await run('window.__noticeTimers.active()')).length, 1);
          await run('window.__noticeTimers.fireLatest()');
          await wait('!document.querySelector(".ph-feedback")', 'journal warning auto-dismissed');

          // 4. Manual dismiss clears immediately and cancels the active timer.
          await run('window.__emitRoomEvent({ type: "failed", id: "bot", error: "Rate limited" })');
          await checkBelowCrew("Negron couldn't reply: Rate limited");
          // Also verify desktop-width browser viewport keeps feedback below agent picker.
          win.setContentSize(1280, 900);
          await checkBelowCrew("Negron couldn't reply: Rate limited");
          win.setContentSize(430, 900);
          // Folding the agent picker still keeps feedback visible below the header.
          await run('document.querySelector(".ph-crew-fold").click()');
          await wait('document.querySelector(".ph-crew").classList.contains("shut")', 'agent picker folded');
          const folded = await run(\`(() => {
            const nav = document.querySelector('.ph-nav').getBoundingClientRect();
            const fb = document.querySelector('.ph-feedback').getBoundingClientRect();
            return { navBottom: nav.bottom, fbTop: fb.top, fbHeight: fb.height };
          })()\`);
          assert.ok(folded.fbTop >= folded.navBottom - 1 && folded.fbHeight > 0, 'feedback stays visible below nav when crew is folded: ' + JSON.stringify(folded));
          assert.equal((await run('window.__noticeTimers.active()')).length, 1);
          await run('document.querySelector(".ph-feedback button").click()');
          await wait('!document.querySelector(".ph-feedback")', 'manual dismiss hides feedback');
          assert.equal((await run('window.__noticeTimers.active()')).length, 0, 'manual dismiss cancels pending timer');

          // Carry a live warning out of a chat. No tab should put it beside the bottom navigation.
          await run('window.__emitRoomEvent({ type: "journal_warning", error: "Storage full" })');
          await checkBelowCrew('Storage full');
          await run('document.querySelector(".ph-nav-back").click()');
          await wait('!!document.querySelector(".ph-tabs")', 'thread list');
          for (const tab of ['Threads', 'More', 'Settings']) {
            await run('document.querySelector("button[aria-label=' + tab + ']").click()');
            await wait('document.querySelector(".ph-head h1, .ph-content > h2")?.textContent === "' + tab + '"', 'open ' + tab);
            assert.ok(await run('!!document.querySelector(".ph-head + .ph-feedback")'), 'header feedback on ' + tab);
            assert.ok(await run('document.querySelector(".ph-feedback").getBoundingClientRect().bottom <= document.querySelector(".ph-content").getBoundingClientRect().top'), 'feedback above ' + tab);
          }
          await run('window.__noticeTimers.fireLatest()');
          await wait('!document.querySelector(".ph-feedback")', 'warning cleared');
          assert.equal(await run('!!document.querySelector(".ph-auto-resets, .auto-reset-notice")'), false);
          win.destroy();
          app.exit(0);
        } catch (error) {
          console.error(error.stack || error);
          app.exit(1);
        }
      });
    `);
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true });
  }
});
