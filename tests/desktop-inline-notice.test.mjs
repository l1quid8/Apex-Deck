import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import electron from "electron";
import { createServer } from "vite";
import { transform } from "sucrase";
import { runElectronScenario } from "./helpers/electron-test.mjs";
import {
  FEEDBACK_NOTICE_MS,
  appendInlineNotice,
  earliestInlineNotice,
  expireInlineNotices,
  nextInlineNoticeExpiry,
  removeInlineNotice,
} from "../src/feedbackNotice.ts";

test("desktop inline notice helpers track 15-30s default expiry, deduplicate repeats, and keep distinct alerts", () => {
  assert.ok(FEEDBACK_NOTICE_MS >= 15_000 && FEEDBACK_NOTICE_MS <= 30_000, `expected 15-30s timeout, got ${FEEDBACK_NOTICE_MS}`);
  assert.equal(FEEDBACK_NOTICE_MS, 20_000);

  const msg = { kind: "message", message: { seq: 1 } };
  const n1 = { kind: "notice", notice: { key: 1, text: "Disk almost full.", tone: "error", at: 1000 } };
  let entries = appendInlineNotice([msg], n1);
  assert.deepEqual(entries, [msg, n1]);

  // Repeating an identical alert replaces the prior entry with a fresh key and timestamp.
  const n1Repeat = { kind: "notice", notice: { key: 2, text: "Disk almost full.", tone: "error", at: 5000 } };
  entries = appendInlineNotice(entries, n1Repeat);
  assert.deepEqual(entries, [msg, n1Repeat]);

  // Distinct alerts (including distinct action targets) stay together.
  const retryA = { kind: "notice", notice: { key: 3, text: "Negron could not reply: timeout", tone: "error", action: { kind: "retry", id: "negron" }, at: 7000 } };
  const retryB = { kind: "notice", notice: { key: 4, text: "Null could not reply: timeout", tone: "error", action: { kind: "retry", id: "null" }, at: 9000 } };
  entries = appendInlineNotice(appendInlineNotice(entries, retryA), retryB);
  assert.equal(entries.length, 4);

  // Repeated low-context alerts for the same bot replace the prior copy while keeping other bots.
  const lowA1 = { kind: "low", low: { key: 5, id: "negron", left: 15, at: 10000 } };
  const lowA2 = { kind: "low", low: { key: 6, id: "negron", left: 10, at: 12000 } };
  const lowB = { kind: "low", low: { key: 7, id: "null", left: 12, at: 13000 } };
  entries = appendInlineNotice(appendInlineNotice(appendInlineNotice(entries, lowA1), lowA2), lowB);
  assert.equal(entries.filter((e) => e.kind === "low").length, 2);
  assert.equal(entries.find((e) => e.kind === "low" && e.low.id === "negron").low.key, 6);

  // Earliest expiry targets the oldest active alert and computes remaining delay.
  assert.deepEqual(earliestInlineNotice(entries), { key: 2, at: 5000 });
  assert.deepEqual(nextInlineNoticeExpiry(entries, 5000), { key: 2, delay: 20_000 });
  assert.deepEqual(nextInlineNoticeExpiry(entries, 12000), { key: 2, delay: 13_000 });
  assert.deepEqual(nextInlineNoticeExpiry(entries, 30000), { key: 2, delay: 0 });

  // Early-firing timer still removes the targeted key while leaving newer alerts untouched.
  const afterEarlyFire = expireInlineNotices(entries, 2, 5000 + FEEDBACK_NOTICE_MS - 5);
  assert.equal(afterEarlyFire.some((e) => e.kind === "notice" && e.notice.key === 2), false);
  assert.equal(afterEarlyFire.some((e) => e.kind === "notice" && e.notice.key === 3), true);

  // Overdue wall clock sweeps every expired alert at once while keeping non-notice entries.
  const afterSweep = expireInlineNotices(afterEarlyFire, 3, 9000 + FEEDBACK_NOTICE_MS);
  assert.equal(afterSweep.some((e) => e.kind === "notice" && e.notice.key === 3), false);
  assert.equal(afterSweep.some((e) => e.kind === "notice" && e.notice.key === 4), false);
  assert.equal(afterSweep.some((e) => e.kind === "low" && e.low.key === 6), true);
  assert.equal(afterSweep[0], msg);

  // Manual removal drops only the requested key and is a no-op when absent.
  const afterManual = removeInlineNotice(afterSweep, 6);
  assert.equal(afterManual.some((e) => e.kind === "low" && e.low.key === 6), false);
  assert.equal(afterManual.some((e) => e.kind === "low" && e.low.key === 7), true);
  assert.equal(removeInlineNotice(afterManual, 999), afterManual);
});

test("desktop ChatPane renders all inline alerts below the agent picker and auto-dismisses after 20s", { timeout: 200000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), "deck-desktop-inline-notice-"));
  const html = `<html><body><div id="test-root"></div><script type="module">
    import React, { useState } from 'react';
    import { createRoot } from 'react-dom/client';

    // Capture inline notice timers (~20s) deterministically while letting shorter UI timers run normally.
    const realSetTimeout = window.setTimeout.bind(window);
    const realClearTimeout = window.clearTimeout.bind(window);
    const tracked = new Map();
    let nextHandle = 900000;
    window.__noticeTimers = {
      active() { return [...tracked.values()].map(({ handle, delay }) => ({ handle, delay })); },
      fireEarliest() {
        const entry = [...tracked.values()][0];
        if (!entry) return false;
        tracked.delete(entry.handle);
        entry.fn();
        return true;
      },
    };
    const { FEEDBACK_NOTICE_MS } = await import('/src/feedbackNotice.ts');
    window.setTimeout = (fn, delay, ...args) => {
      if (typeof delay === 'number' && delay >= 15000 && delay <= FEEDBACK_NOTICE_MS) {
        const handle = ++nextHandle;
        tracked.set(handle, { handle, delay, fn: () => fn(...args) });
        return handle;
      }
      return realSetTimeout(fn, delay, ...args);
    };
    window.clearTimeout = (handle) => {
      if (tracked.has(handle)) { tracked.delete(handle); return; }
      return realClearTimeout(handle);
    };

    const { ChatPane } = await import('/src/ChatPane.tsx');
    const { ComposerDock } = await import('/src/ComposerDock.tsx');
    const { getBackend } = await import('/src/backend.ts');
    await import('/src/styles.css');
    await import('/src/bot-chip-styles.css');

    const negron = { id: 'negron', display_name: 'Negron', persona: '', access: 'read', effort: null, backend: { kind: 'scripted', lines: ['[pass]'] } };
    const nullBot = { id: 'null', display_name: 'Null', persona: '', access: 'read', effort: null, backend: { kind: 'scripted', lines: ['[pass]'] } };
    const listeners = [];
    window.calls = [];
    window.borrowed = [];
    window.emit = (roomId, event) => listeners.forEach((fn) => fn(roomId, event));

    const snapshotFor = (id) => ({
      participants: [negron, nullBot],
      options: { policy: 'mention', max_bot_hops: 1, status_emojis: false },
      changes: [],
      transcript: [{ seq: 0, speaker: { kind: 'human' }, text: 'Hello', at: 1 }],
      pins: [],
      usage: {},
    });
    const backend = {
      ...await getBackend(),
      roomState: async (id) => ({
        recovery_seq: 1,
        snapshot: snapshotFor(id),
        active: [],
        approvals: [],
        questions: [],
        mounts: id === 'a' ? [{ to: '/tmp/worktree-a', seq: 0 }] : [],
      }),
      roomSteps: async () => null,
      roomTargets: async () => ['negron'],
      roomClose: async () => {},
      roomTurn: async (...args) => { window.calls.push(['roomTurn', ...args]); },
      roomCompact: async (...args) => { window.calls.push(['roomCompact', ...args]); },
      roomRemoveParticipant: async (...args) => { window.calls.push(['roomRemoveParticipant', ...args]); },
      roomAddParticipant: async (...args) => { window.calls.push(['roomAddParticipant', ...args]); },
      onRoomEvent: async (fn) => { listeners.push(fn); return () => {}; },
      onPtyData: async () => () => {},
      onPtyExit: async () => () => {},
    };

    function Fixture() {
      const [target, setTarget] = useState('a');
      const [slot, setSlot] = useState(null);
      const [inline, setInline] = useState(false);
      window.fixture = { focus: setTarget, setInline };
      return (
        <div id="fixture" style={{ height: 760, display: 'flex', flexDirection: 'column' }}>
          <div style={{ display: 'flex', flex: 1, minHeight: 0 }}>
            {['a', 'b'].map((id) => (
              <div key={id} data-pane={id} style={{ flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column' }}>
                <ChatPane
                  dock={inline ? undefined : { target: id === target, slot }}
                  pane={{ id, workspaceId: 'w', kind: 'chat', title: 'Thread ' + id.toUpperCase() }}
                  cwd="/tmp/worktree-a"
                  agents={[]}
                  backend={backend}
                  focused={target === id}
                  onActivity={() => {}}
                  profiles={[]}
                  onProfilesChange={() => {}}
                  disabledProviders={[]}
                />
              </div>
            ))}
          </div>
          {!inline && (
            <ComposerDock
              target={{ paneId: target, title: 'Thread ' + target.toUpperCase(), project: 'Project', agents: 2 }}
              slotRef={setSlot}
              onBorrowed={(px) => window.borrowed.push(px)}
            />
          )}
        </div>
      );
    }
    createRoot(document.getElementById('test-root')).render(<Fixture />);
    window.ready = true;
  </script></body></html>`;

  const server = await createServer({
    cacheDir: path.join(temp, "cache"),
    server: { port: 0 },
    logLevel: "error",
    plugins: [{
      name: "desktop-inline-notice-fixture",
      configureServer(s) {
        s.middlewares.use("/__desktop_inline_notice", async (_req, res) => {
          res.setHeader("Content-Type", "text/html");
          const match = html.match(/<script type="module">([\s\S]*?)<\/script>/);
          const code = transform(match[1], { transforms: ["jsx"] });
          res.end(await s.transformIndexHtml("/__desktop_inline_notice", html.replace(match[1], code.code)));
        });
      },
    }],
  });

  try {
    await server.listen();
    const url = `http://localhost:${server.httpServer.address().port}/__desktop_inline_notice`;
    const main = path.join(temp, "main.cjs");
    fs.writeFileSync(main, `
      const { app, BrowserWindow } = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => {
        const win = new BrowserWindow({ show: false, width: 1100, height: 820, webPreferences: { contextIsolation: true, backgroundThrottling: false } });
        const run = (code) => win.webContents.executeJavaScript(code);
        const wait = async (expr, label) => {
          for (let i = 0; i < 400; i++) {
            if (await run(expr)) return;
            await new Promise((r) => setTimeout(r, 20));
          }
          const dump = await run('document.body.innerText.slice(0, 800)').catch(() => '');
          throw new Error('Timed out waiting for: ' + label + '\\nDOM: ' + dump);
        };

        const assertBelowPicker = async (expectedText, scopeSelector = '.composer-dock') => {
          await wait(\`document.querySelector(\${JSON.stringify(scopeSelector + ' .composer-notices')})?.textContent?.includes(\${JSON.stringify(expectedText)}) === true\`, 'alert below picker: ' + expectedText);
          const layout = await run(\`(() => {
            const scope = document.querySelector(\${JSON.stringify(scopeSelector)});
            const chips = scope.querySelector('.composer-bots');
            const notices = scope.querySelector('.composer-notices');
            const transcriptNotices = document.querySelectorAll('.transcript-content .notice, .transcript-content .access-note').length;
            const chipsRect = chips.getBoundingClientRect();
            const noticesRect = notices.getBoundingClientRect();
            const domAfter = Boolean(chips.compareDocumentPosition(notices) & Node.DOCUMENT_POSITION_FOLLOWING);
            return { chipsBottom: chipsRect.bottom, noticesTop: noticesRect.top, noticesHeight: noticesRect.height, domAfter, transcriptNotices };
          })()\`);
          assert.equal(layout.domAfter, true, 'alerts must follow agent picker in DOM: ' + JSON.stringify(layout));
          assert.ok(layout.noticesTop >= layout.chipsBottom - 1, 'alerts must render below agent picker: ' + JSON.stringify(layout));
          assert.ok(layout.noticesHeight > 0, 'alerts row must be visible');
          assert.equal(layout.transcriptNotices, 0, 'inline notices must not render in transcript-content');
        };

        try {
          await win.loadURL(${JSON.stringify(url)});
          await wait('window.ready && !document.querySelector(".composer textarea")?.disabled', 'initial ready state');

          // 1. Mount notice on load renders below agent picker, does not pollute ComposerDock resting height, and auto-dismisses after 20s.
          await assertBelowPicker('Now working in worktree-a.');
          const mountTimers = await run('window.__noticeTimers.active()');
          assert.equal(mountTimers.length, 1);
          assert.ok(mountTimers[0].delay >= 19000 && mountTimers[0].delay <= 20000, 'mount notice uses ~20s timeout: ' + mountTimers[0].delay);
          assert.ok((await run('window.borrowed.at(-1)')) > 0, 'temporary mount alert borrows height instead of baking into restHeight');
          await run('window.__noticeTimers.fireEarliest()');
          await wait('!document.querySelector(".composer-dock .composer-notices")', 'mount notice auto-dismissed');
          await wait('window.borrowed.at(-1) === 0', 'ComposerDock returns to 0 borrowed after alert clears');

          // 2. Journal warning error alert renders below picker with role=alert, deduplicates identical repeats with a fresh timer, and auto-dismisses.
          await run('window.emit("a", { type: "journal_warning", error: "Disk almost full." })');
          await assertBelowPicker('Disk almost full.');
          assert.equal(await run('document.querySelector(".composer-dock .composer-notices .notice.error")?.getAttribute("role")'), 'alert');
          const warnTimer1 = (await run('window.__noticeTimers.active()'))[0];
          assert.ok(warnTimer1.delay >= 19000 && warnTimer1.delay <= 20000);
          await run('window.emit("a", { type: "journal_warning", error: "Disk almost full." })');
          await wait(\`window.__noticeTimers.active().length === 1 && window.__noticeTimers.active()[0].handle !== \${warnTimer1.handle}\`, 'identical alert refreshes timer');
          assert.equal(await run('document.querySelectorAll(".composer-dock .composer-notices .notice").length'), 1, 'identical alert does not stack duplicates');
          await run('window.__noticeTimers.fireEarliest()');
          await wait('!document.querySelector(".composer-dock .composer-notices")', 'journal warning auto-dismissed');

          // 3. Multiple distinct failure alerts with Try again buttons both render below picker; clicking Try again acts and dismisses only that alert.
          await run('window.emit("a", { type: "failed", id: "negron", error: "Rate limited" }); window.emit("a", { type: "failed", id: "null", error: "Timeout" });');
          await assertBelowPicker('Negron could not reply: Rate limited');
          await assertBelowPicker('Null could not reply: Timeout');
          assert.equal(await run('document.querySelectorAll(".composer-dock .composer-notices .notice.error").length'), 2);
          await run('[...document.querySelectorAll(".composer-dock .composer-notices .notice")].find(n => n.textContent.includes("Negron")).querySelector("button:not(.notice-dismiss)").click()');
          await wait('document.querySelectorAll(".composer-dock .composer-notices .notice").length === 1', 'Try again dismisses clicked failure alert');
          assert.ok(await run('document.querySelector(".composer-dock .composer-notices").textContent.includes("Null could not reply: Timeout")'));
          assert.deepEqual(await run('window.calls.at(-1)'), ['roomTurn', 'a', ['negron'], null]);
          // Complete the retried turn so the room returns to idle for subsequent actions like Compact.
          await run('window.emit("a", { type: "participant_idle", id: "negron" }); window.emit("a", { type: "idle" });');
          // Dismiss remaining failure alert manually with × and verify timer is cancelled.
          await run('document.querySelector(".composer-dock .composer-notices .notice-dismiss").click()');
          await wait('!document.querySelector(".composer-dock .composer-notices")', 'manual dismiss clears alert');
          assert.equal((await run('window.__noticeTimers.active()')).length, 0, 'manual dismiss cancels timer');

          // 4. Hop limit alert renders below picker with action button and auto-dismisses.
          await run('window.emit("a", { type: "hop_limit_reached", limit: 1, next: ["null"] })');
          await assertBelowPicker('Stopped after 1 round');
          assert.ok(await run('document.querySelector(".composer-dock .composer-notices").textContent.includes("Let Null answer")'));
          await run('window.__noticeTimers.fireEarliest()');
          await wait('!document.querySelector(".composer-dock .composer-notices")', 'hop limit alert auto-dismissed');

          // 5. Low-context alert renders below picker (not in transcript) with Compact button; clicking Compact runs compaction and dismisses.
          await run('window.emit("a", { type: "context_usage", id: "negron", used_tokens: 92000, window_tokens: 100000, estimated: false }); window.emit("a", { type: "message_added", message: { seq: 1, speaker: { kind: "bot", id: "negron" }, text: "Reply", at: 2 } });');
          await assertBelowPicker('Negron is down to 8% context.');
          await wait('!document.querySelector(".composer-dock .composer-notices .notice.low-context button:not(.notice-dismiss)").disabled', 'Compact button enabled');
          await run('document.querySelector(".composer-dock .composer-notices .notice.low-context button:not(.notice-dismiss)").click()');
          await wait('!document.querySelector(".composer-dock .composer-notices")', 'Compact button dismisses low-context alert');
          await wait('window.calls.some(c => c[0] === "roomCompact" && c[1] === "a")', 'roomCompact invoked');
          await run('window.emit("a", { type: "idle" });');

          // 6. Access-changed note renders below picker (not in transcript) and supports manual dismiss.
          await run('window.emit("a", { type: "access_changed", id: "negron", access: "full" })');
          await assertBelowPicker('Negron: Access changed to Full');
          await run('document.querySelector(".composer-dock .composer-notices .notice-dismiss").click()');
          await wait('!document.querySelector(".composer-dock .composer-notices")', 'access note dismissed');

          // 7. Kicking an agent shows Undo alert below picker; clicking Undo restores the agent and dismisses the alert.
          await run(\`document.querySelector('.composer-dock .chip-kick[aria-label="Kick Null"]').click()\`);
          await assertBelowPicker('Null was kicked.');
          await run('document.querySelector(".composer-dock .composer-notices .notice button:not(.notice-dismiss)").click()');
          await wait('!document.querySelector(".composer-dock .composer-notices")', 'Undo dismisses kick alert');
          await wait('window.calls.some(c => c[0] === "roomAddParticipant" && c[1] === "a" && c[2]?.id === "null")', 'Undo rejoined kicked bot');

          // 8. Unfocused split pane still shows its alert at the bottom of its pane, and moves below picker in dock once focused.
          await run('window.emit("b", { type: "journal_warning", error: "Background pane warning" })');
          await wait(\`document.querySelector('[data-pane="b"] > .chat > .composer-notices')?.textContent?.includes('Background pane warning') === true\`, 'unfocused split pane shows alert at pane bottom');
          await run('window.fixture.focus("b")');
          await assertBelowPicker('Background pane warning', '.composer-dock');
          await run('window.__noticeTimers.fireEarliest()');
          await wait('!document.querySelector(".composer-dock .composer-notices")', 'focused pane B alert auto-dismissed');

          // 9. Inline composer mode (PopoutApp / TalkOnlyChat, no ComposerDock) also renders alerts directly below agent picker and auto-dismisses.
          await run('window.fixture.setInline(true)');
          await wait('!document.querySelector(".composer-dock") && document.querySelectorAll(".composer").length === 2', 'switched to inline composers');
          await run('window.emit("a", { type: "passed", id: "negron" })');
          await assertBelowPicker('Negron had nothing to add.', '[data-pane="a"] .composer');
          await run('window.__noticeTimers.fireEarliest()');
          await wait(\`!document.querySelector('[data-pane="a"] .composer .composer-notices')\`, 'inline composer alert auto-dismissed');

          win.destroy();
          app.exit(0);
        } catch (error) {
          console.error(error.stack || error);
          win.destroy();
          app.exit(1);
        }
      });
    `);

    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 60000 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
