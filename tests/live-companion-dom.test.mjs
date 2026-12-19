import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

/**
 * Full Chromium DOM verification of the desktop live activity companion inside
 * the real `.transcript > .bot-row > .identicon + .bubble.bot.writing` markup:
 * - Rendered artwork coordinates on the 770ms reference spin jump (12% squash, 52% peak -4.5px UP, 89% landing)
 * - Growing 22/44/66/88px live activity window compatibility + quiet static dot
 * - Zero horizontal/vertical shift of `.bot-row`, `.bubble`, timer, and Stop across shortest/longest phrases at 430px, 360px, and 900px
 * - Simultaneous companions get independent shapes, phrases, and move schedules
 * - Shared moving + rotating containers, airborne 40%–64% pixel morph, opaque flight phrase, 89% landing swap
 * - Mid-transformation transition to "Waiting for you" cancels immediately with zero stale overwrite
 * - Switching to "Writing" (or mounting) while `document.hidden === true` never starts animation until visible
 * - Two uninterrupted minutes of automatic operation with strict 5–8s phrase intervals and full 12-shape bag exhaustion
 */
test('live activity companion: full Chromium physics, real transcript stability, independence, hidden guard, and 2-minute run', { timeout: 260000 }, async () => {
  const temp = await fs.mkdtemp(path.join(os.tmpdir(), 'apex-live-companion-dom-'));
  const fixture = `<!doctype html><html><meta name="viewport" content="width=device-width,initial-scale=1"><body style="margin:0"><div id="root"></div>
    <script type="module">
    import React, { useState } from 'react';
    import { createRoot } from 'react-dom/client';
    import '/src/styles.css';
    import { WorkSteps } from '/src/WorkSteps.tsx';
    import { LiveActivityCompanion } from '/src/LiveActivityCompanion.tsx';
    import { COMPANION_MOVES, buildCompanionFrames } from '/src/liveCompanionMoves.ts';

    window.__companionMoves = COMPANION_MOVES;
    window.__buildCompanionFrames = buildCompanionFrames;

    const ALL_STEPS = [
      { key: 's1', parent: null, kind: 'command', label: 'Checking git status', folder: null, detail: 'git status --short', output: 'M src/App.tsx', status: 'done', exit_code: 0, duration_ms: 120 },
      { key: 's2', parent: null, kind: 'read', label: 'Reading ChatPane', folder: null, detail: 'sed -n 1,40p', output: '40 lines', status: 'done', exit_code: 0, duration_ms: 90 },
      { key: 's3', parent: null, kind: 'search', label: 'Finding the footer', folder: null, detail: 'rg working-line', output: '3 matches', status: 'done', exit_code: 0, duration_ms: 80 },
      { key: 's4', parent: null, kind: 'edit', label: 'Wiring the companion', folder: null, detail: 'apply_patch ChatPane.tsx', output: 'updated', status: 'done', exit_code: 0, duration_ms: 150 },
      { key: 's5', parent: null, kind: 'command', label: 'Running the suite', folder: null, detail: 'node --test', output: 'passing', status: 'done', exit_code: 0, duration_ms: 210 },
      { key: 's6', parent: null, kind: 'command', label: 'Typechecking', folder: null, detail: 'npx tsc --noEmit', output: 'ok', status: 'running', exit_code: null, duration_ms: null },
    ];

    function FakeAvatar() {
      return React.createElement('span', { className: 'identicon working', style: { '--who': '#2dd4bf' }, 'aria-hidden': 'true' },
        Array.from({ length: 25 }, (_, i) => React.createElement('i', { key: i, className: i % 3 === 0 ? 'on' : '' }))
      );
    }

    function Harness() {
      const [mode, setMode] = useState('full');
      const [status, setStatus] = useState('Writing');
      const [count, setCount] = useState(1);
      const [showSteps, setShowSteps] = useState(true);
      const [instance, setInstance] = useState(0);
      const [peers, setPeers] = useState(0);
      window.setMode = setMode;
      window.setStatusText = setStatus;
      window.setStepCount = setCount;
      window.setShowSteps = setShowSteps;
      window.remountCompanion = () => setInstance((n) => n + 1);
      window.setPeerCount = setPeers;

      const steps = ALL_STEPS.slice(0, count).map((step, index, list) =>
        index === list.length - 1 ? { ...step, status: 'running' } : { ...step, status: 'done' }
      );
      const turn = {
        steps,
        todo: [{ text: 'Wire the companion', status: 'in_progress' }],
        structured: true,
        timeline: [{ kind: 'text', text: 'On it.' }, { kind: 'activity', keys: steps.map((s) => s.key) }],
      };

      return React.createElement('div', { id: 'pane', style: { width: '430px', display: 'flex', flexDirection: 'column', boxSizing: 'border-box' } },
        React.createElement('div', { className: 'transcript', id: 'transcript' },
          React.createElement('div', { className: 'bot-row', id: 'primary-row' },
            React.createElement(FakeAvatar),
            React.createElement('div', { className: 'bubble bot writing', id: 'bubble' },
              React.createElement('span', { className: 'speaker' }, 'Negron'),
              showSteps && React.createElement(WorkSteps, { turn, live: true, liveWindow: true, companion: true }),
              React.createElement('div', { className: 'working-line working-line-compact working-line-companion' },
                React.createElement(LiveActivityCompanion, {
                  key: instance,
                  mode,
                  status: mode === 'waiting' ? 'Waiting for you' : status,
                }),
                React.createElement('span', { className: 'working-right' },
                  React.createElement('span', { className: 'working-time' }, '12s'),
                  React.createElement('button', { type: 'button', className: 'bubble-stop', id: 'stop', onClick: () => { window.stopClicked = true; } }, 'Stop'),
                ),
              ),
            ),
          ),
          Array.from({ length: peers }, (_, idx) =>
            React.createElement('div', { className: 'bot-row peer-row', key: 'peer-' + idx },
              React.createElement(FakeAvatar),
              React.createElement('div', { className: 'bubble bot writing' },
                React.createElement('span', { className: 'speaker' }, 'Peer ' + (idx + 1)),
                React.createElement('div', { className: 'working-line working-line-companion' },
                  React.createElement(LiveActivityCompanion, { mode: 'full' }),
                  React.createElement('span', { className: 'working-right' },
                    React.createElement('span', { className: 'working-time' }, '1s'),
                    React.createElement('button', { type: 'button', className: 'bubble-stop' }, 'Stop'),
                  ),
                ),
              ),
            )
          ),
          React.createElement('div', { id: 'below', style: { height: '40px' } }, 'Composer below'),
        ),
      );
    }

    createRoot(document.getElementById('root')).render(React.createElement(Harness));
    </script></body></html>`;

  const server = await createServer({
    cacheDir: path.join(temp, 'cache'),
    logLevel: 'error',
    server: { port: 0 },
    plugins: [{
      name: 'live-companion-dom-fixture',
      configureServer(vite) {
        vite.middlewares.use('/__companion', async (_req, res) => {
          res.setHeader('Content-Type', 'text/html');
          res.end(await vite.transformIndexHtml('/__companion', fixture));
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
          width: 430, height: 900, show: false,
          webPreferences: { contextIsolation: true, offscreen: true, backgroundThrottling: false },
        });
        const run = (fn, ...args) => win.webContents.executeJavaScript('(' + fn.toString() + ')(' + args.map((a) => JSON.stringify(a)).join(',') + ')');
        const tick = (ms = 40) => new Promise((r) => setTimeout(r, ms));

        try {
          await win.loadURL('http://127.0.0.1:${port}/__companion');
          await tick(200);

          const geometry = () => run(() => {
            const pane = document.getElementById('pane').getBoundingClientRect();
            const transcript = document.getElementById('transcript').getBoundingClientRect();
            const botRow = document.getElementById('primary-row').getBoundingClientRect();
            const bubble = document.getElementById('bubble').getBoundingClientRect();
            const row = document.querySelector('#primary-row .working-line');
            const line = row.getBoundingClientRect();
            const style = getComputedStyle(row);
            const contentHeight = line.height - Number.parseFloat(style.paddingTop) - Number.parseFloat(style.borderTopWidth);
            const time = document.querySelector('#primary-row .working-time').getBoundingClientRect();
            const stop = document.getElementById('stop').getBoundingClientRect();
            const below = document.getElementById('below').getBoundingClientRect();
            const list = document.querySelector('#primary-row .work-steps-window')?.getBoundingClientRect() ?? null;
            const spinner = document.querySelector('#primary-row .work-steps-window .work-steps-spinner');
            const spinnerStyle = spinner ? getComputedStyle(spinner) : null;
            return {
              paneRight: pane.right,
              transcriptRight: transcript.right,
              botRowWidth: botRow.width,
              bubbleWidth: bubble.width,
              lineHeight: Math.round(contentHeight),
              timeLeft: time.left,
              timeTop: time.top,
              stopLeft: stop.left,
              stopRight: stop.right,
              stopTop: stop.top,
              belowTop: below.top,
              windowHeight: list ? Math.round(list.height) : null,
              spinnerAnim: spinnerStyle?.animationName ?? null,
              spinnerWidth: spinnerStyle ? Number.parseFloat(spinnerStyle.width) : null,
            };
          });

          // ---- 1. Rendered spin-jump artwork coordinates in Chromium (regression for +13.5px downward bug)
          await run(() => window.setMode('waiting'));
          await tick(80);
          const spinCheck = await run(() => {
            const mover = document.querySelector('#primary-row .lc-mover');
            const rotor = document.querySelector('#primary-row .lc-rotor');
            const art = document.querySelector('#primary-row .lc-art');
            const restRect = art.getBoundingClientRect();
            const restCenterY = restRect.top + restRect.height / 2;

            const spinMove = window.__companionMoves.find((m) => m.id === 'spin-jump');
            const frames = window.__buildCompanionFrames(spinMove.poses(4.5, 1, 0));
            const bodyAnim = mover.animate(frames.body, { duration: 770, easing: 'linear', fill: 'both' });
            const spinAnim = rotor.animate(frames.spin, { duration: 770, easing: 'linear', fill: 'both' });
            bodyAnim.pause();
            spinAnim.pause();

            const sampleAt = (ratio) => {
              const t = 770 * ratio;
              bodyAnim.currentTime = t;
              spinAnim.currentTime = t;
              const r = art.getBoundingClientRect();
              return {
                topDelta: r.top - restRect.top,
                bottomDelta: r.bottom - restRect.bottom,
                centerDelta: (r.top + r.height / 2) - restCenterY,
                height: r.height,
                width: r.width,
              };
            };

            const at12 = sampleAt(0.12);
            const at52 = sampleAt(0.52);
            const at89 = sampleAt(0.89);
            const at100 = sampleAt(1.0);
            bodyAnim.cancel();
            spinAnim.cancel();
            return { at12, at52, at89, at100 };
          });
          assert.ok(spinCheck.at12.bottomDelta > 0.5 && spinCheck.at12.bottomDelta < 1.5, '12% anticipation moves feet down ~1px (got ' + spinCheck.at12.bottomDelta.toFixed(2) + ')');
          assert.ok(spinCheck.at12.height < 17, '12% anticipation squashes vertically (h=' + spinCheck.at12.height.toFixed(2) + ')');
          assert.ok(Math.abs(spinCheck.at52.centerDelta - (-4.5)) < 0.35, '52% spin peak lifts artwork UP by 4.5px, never downward (got ' + spinCheck.at52.centerDelta.toFixed(2) + 'px)');
          assert.ok(Math.abs(spinCheck.at52.topDelta - (-4.5)) < 0.35, '52% spin peak top moves UP by 4.5px (got ' + spinCheck.at52.topDelta.toFixed(2) + 'px)');
          assert.ok(spinCheck.at89.bottomDelta > 0.5 && spinCheck.at89.height < 17.2, '89% landing squashes on ground (bottomDelta=' + spinCheck.at89.bottomDelta.toFixed(2) + ')');
          assert.ok(Math.abs(spinCheck.at100.centerDelta) < 0.1 && Math.abs(spinCheck.at100.topDelta) < 0.1, '100% returns exactly to neutral');

          // ---- 2. Growing 22/44/66/88px live window compatibility + quiet static dot
          await run(() => window.setMode('full'));
          await tick(60);
          for (const [count, expectedHeight] of [[1, 22], [2, 44], [3, 66], [4, 88], [6, 88]]) {
            await run((n) => window.setStepCount(n), count);
            await tick(60);
            const snap = await geometry();
            assert.equal(snap.windowHeight, expectedHeight, count + ' rows -> ' + expectedHeight + 'px');
            assert.equal(snap.lineHeight, 32, 'footer row stays 32px at ' + count + ' rows');
            assert.equal(snap.spinnerAnim, 'none', 'active-row spinner replaced by quiet static dot');
            assert.equal(snap.spinnerWidth, 5, 'quiet static dot is 5px');
          }

          // ---- 3. Real .transcript > .bot-row width & footer stability across shortest/longest phrases at 430px, 360px, and 900px
          const PHRASES_TO_CHECK = [
            'Writing',
            'Noodling…',
            'Simmering…',
            'Putting it together…',
            'Taking a closer look…',
            'Questioning reality…',
            'Bribing the compiler…',
            'Waiting for you',
          ];
          for (const viewportWidth of [430, 360, 900]) {
            win.setSize(viewportWidth, 900);
            await run((w) => { document.getElementById('pane').style.width = w + 'px'; }, viewportWidth);
            await tick(80);
            for (const withSteps of [false, true]) {
              await run((flag) => { window.setShowSteps(flag); window.setStepCount(1); window.setMode('gentle'); }, withSteps);
              await tick(60);
              let baseline = null;
              for (const text of PHRASES_TO_CHECK) {
                await run((label) => { window.setStatusText(label); }, text);
                await tick(30);
                const snap = await geometry();
                assert.equal(snap.lineHeight, 32, viewportWidth + 'px row stays 32px for "' + text + '"');
                assert.ok(snap.timeLeft < snap.stopLeft, viewportWidth + 'px timer before Stop');
                assert.ok(Math.abs(snap.timeTop - snap.stopTop) < 4, viewportWidth + 'px timer & Stop stay on one line');
                assert.ok(snap.stopRight <= snap.paneRight + 0.5, viewportWidth + 'px Stop stays inside pane');
                if (!baseline) {
                  baseline = snap;
                } else {
                  assert.ok(Math.abs(snap.bubbleWidth - baseline.bubbleWidth) < 0.25,
                    viewportWidth + 'px (steps=' + withSteps + ') bubble width shifted on "' + text + '": ' + baseline.bubbleWidth + ' -> ' + snap.bubbleWidth);
                  assert.ok(Math.abs(snap.botRowWidth - baseline.botRowWidth) < 0.25,
                    viewportWidth + 'px (steps=' + withSteps + ') bot-row width shifted on "' + text + '": ' + baseline.botRowWidth + ' -> ' + snap.botRowWidth);
                  assert.ok(Math.abs(snap.timeLeft - baseline.timeLeft) < 0.25,
                    viewportWidth + 'px (steps=' + withSteps + ') timer shifted on "' + text + '": ' + baseline.timeLeft + ' -> ' + snap.timeLeft);
                  assert.ok(Math.abs(snap.stopLeft - baseline.stopLeft) < 0.25,
                    viewportWidth + 'px (steps=' + withSteps + ') Stop shifted on "' + text + '": ' + baseline.stopLeft + ' -> ' + snap.stopLeft);
                  assert.ok(Math.abs(snap.belowTop - baseline.belowTop) < 0.25,
                    viewportWidth + 'px (steps=' + withSteps + ') vertical shift on "' + text + '"');
                }
              }
            }
          }
          win.setSize(430, 900);
          await run(() => { document.getElementById('pane').style.width = '430px'; window.setShowSteps(true); window.setStepCount(6); window.setMode('full'); });
          await tick(100);

          // ---- 4. Simultaneous companions receive independent shapes, phrases, and movement durations
          await run(() => window.setPeerCount(4));
          await tick(120);
          const peerData = await run(() => {
            return [...document.querySelectorAll('.peer-row .lc')].map((el) => {
              const anim = el.querySelector('.lc-mover')?.getAnimations()[0];
              return {
                shape: el.dataset.shape,
                phrase: el.querySelector('.lc-phrase')?.textContent,
                duration: anim ? Number(anim.effect.getTiming().duration) : null,
              };
            });
          });
          assert.equal(peerData.length, 4);
          const uniquePeers = new Set(peerData.map((p) => p.shape + '|' + p.phrase + '|' + p.duration));
          assert.equal(uniquePeers.size, 4, 'all 4 simultaneously mounted companions have independent state: ' + JSON.stringify(peerData));
          await run(() => window.setPeerCount(0));
          await tick(60);

          // ---- 5. Preserved activity interactions (Show all, row details, Stop)
          assert.equal(await run(() => document.querySelector('#primary-row .work-steps-window-toggle')?.textContent), 'Show all');
          await run(() => document.querySelector('#primary-row .work-steps-window-toggle').click());
          await tick(80);
          assert.equal(await run(() => document.querySelector('#primary-row .work-steps-window-toggle')?.textContent), 'Show recent');
          assert.equal(await run(() => document.querySelectorAll('#primary-row .work-steps-window .work-steps-item').length), 6);
          await run(() => document.querySelector('#primary-row .work-steps-window-toggle').click());
          await tick(80);
          assert.equal(await run(() => document.querySelector('#primary-row .work-steps-window-toggle')?.textContent), 'Show all');
          const rowCount = await run(() => document.querySelectorAll('#primary-row .work-steps-window .work-steps-step').length);
          await run((idx) => document.querySelectorAll('#primary-row .work-steps-window .work-steps-step')[idx].click(), rowCount - 1);
          await tick(80);
          assert.equal(await run((idx) => document.querySelectorAll('#primary-row .work-steps-window .work-steps-step')[idx].getAttribute('aria-expanded'), rowCount - 1), 'true');
          await run((idx) => document.querySelectorAll('#primary-row .work-steps-window .work-steps-step')[idx].click(), rowCount - 1);
          await run(() => document.getElementById('stop').click());
          assert.equal(await run(() => window.stopClicked === true), true);

          // ---- 6. Shared moving/rotating container & airborne pixel-by-pixel swap + 89% landing phrase sync
          const structure = await run(() => {
            const mover = document.querySelector('#primary-row .lc-mover');
            const rotor = document.querySelector('#primary-row .lc-rotor');
            const layers = [...document.querySelectorAll('#primary-row .lc-layer')];
            return {
              rotorInsideMover: rotor.parentElement === mover,
              count: layers.length,
              allInsideRotor: layers.every((el) => el.parentElement === rotor),
            };
          });
          assert.equal(structure.rotorInsideMover, true, 'rotor sits inside mover');
          assert.equal(structure.count, 3, 'two static layers + morph layer');
          assert.equal(structure.allInsideRotor, true, 'all artwork layers share one moving + rotating container');

          await run(() => {
            window.log = { phrases: [], moves: [], flightOpacityMin: 1 };
            const phrase = document.querySelector('#primary-row .lc-phrase');
            new MutationObserver(() => window.log.phrases.push({ at: performance.now(), text: phrase.textContent }))
              .observe(phrase, { childList: true, characterData: true, subtree: true });
            const seen = new Set();
            const sample = () => {
              const mover = document.querySelector('#primary-row .lc-mover');
              const anim = mover?.getAnimations()[0];
              if (anim) {
                if (!seen.has(anim)) {
                  seen.add(anim);
                  const timing = anim.effect.getTiming();
                  window.log.moves.push({
                    start: performance.now() - Number(anim.currentTime),
                    duration: Number(timing.duration),
                    transforming: mover.dataset.transforming === 'true',
                  });
                }
                if (mover.dataset.transforming === 'true') {
                  const timing = anim.effect.getTiming();
                  const progress = Number(anim.currentTime) / Number(timing.duration);
                  if (progress > 0.10 && progress < 0.70) {
                    const op = Number(getComputedStyle(phrase).opacity);
                    if (op < window.log.flightOpacityMin) window.log.flightOpacityMin = op;
                  }
                }
              }
              requestAnimationFrame(sample);
            };
            requestAnimationFrame(sample);
          });

          const restCenterY = await run(() => {
            const slot = document.querySelector('#primary-row .lc-slot').getBoundingClientRect();
            return slot.top + slot.height / 2;
          });
          const swapDeadline = Date.now() + 20000;
          let morphSnap = null;
          while (Date.now() < swapDeadline && !morphSnap) {
            morphSnap = await run((baseCenterY) => {
              const mover = document.querySelector('#primary-row .lc-mover');
              if (mover?.dataset.transforming !== 'true') return null;
              const morph = document.querySelector('#primary-row .lc-morph');
              const morphOp = Number(getComputedStyle(morph).opacity);
              if (morphOp < 0.5) return null;
              const staticOps = [...document.querySelectorAll('#primary-row .lc-layer:not(.lc-morph)')].map((el) => Number(getComputedStyle(el).opacity));
              const svgRect = morph.querySelector('svg')?.getBoundingClientRect();
              const renderedDy = svgRect ? (svgRect.top + svgRect.height / 2) - baseCenterY : 0;
              const rectCount = morph.querySelectorAll('rect').length;
              return { renderedDy, morphOp, staticOps, rectCount };
            }, restCenterY);
            if (!morphSnap) await tick(16);
          }
          assert.ok(morphSnap, 'observed active pixel morph during transformation');
          assert.ok(morphSnap.renderedDy < -2.0, 'rendered morph SVG is genuinely airborne above baseline (dy=' + morphSnap.renderedDy.toFixed(2) + 'px)');
          assert.ok(morphSnap.rectCount >= 45, 'pixel-by-pixel morph renders individual pixel rects (' + morphSnap.rectCount + ')');
          assert.ok(
            morphSnap.staticOps.every((op) => op < 0.05),
            'static layers hidden during morph (morph=' + morphSnap.morphOp + ', static=' + JSON.stringify(morphSnap.staticOps) + ')',
          );

          // Scrub exact layer-handoff boundaries on the active transform animations to prove
          // zero overlap AND zero empty frames at 39.9%, 40.0%, 40.1%, 52%, 63.9%, 64.0%, 64.1%.
          const boundaryCheck = await run(() => {
            const layers = [...document.querySelectorAll('#primary-row .lc-layer')];
            const anims = layers.map((el) => el.getAnimations()[0]).filter(Boolean);
            const moverAnim = document.querySelector('#primary-row .lc-mover')?.getAnimations()[0];
            if (anims.length !== 3) return { ok: false, reason: 'expected 3 layer anims, got ' + anims.length };
            const duration = Number(anims[0].effect.getTiming().duration);
            const saved = anims.map((a) => ({ a, time: a.currentTime, state: a.playState }));
            const samples = [];
            try {
              for (const frac of [0, 0.399, 0.4, 0.401, 0.52, 0.639, 0.64, 0.641, 0.89, 0.999]) {
                for (const a of anims) {
                  a.pause();
                  a.currentTime = duration * frac;
                }
                const ops = layers.map((el) => Number(getComputedStyle(el).opacity));
                samples.push({ frac, ops });
              }
            } finally {
              const resumeAt = moverAnim && moverAnim.currentTime != null ? moverAnim.currentTime : null;
              for (const s of saved) {
                s.a.currentTime = resumeAt ?? s.time;
                if (s.state === 'running') s.a.play();
              }
            }
            return { ok: true, samples };
          });
          assert.equal(boundaryCheck.ok, true, boundaryCheck.reason || 'boundary scrub ran');
          for (const sample of boundaryCheck.samples) {
            const visibleCount = sample.ops.filter((op) => op > 0.05).length;
            const sum = sample.ops.reduce((acc, op) => acc + op, 0);
            assert.equal(visibleCount, 1, 'exactly one layer visible at offset ' + sample.frac + ' (ops=' + JSON.stringify(sample.ops) + ')');
            assert.ok(Math.abs(sum - 1) < 0.01, 'no empty/double frame at offset ' + sample.frac + ' (ops=' + JSON.stringify(sample.ops) + ')');
          }

          await tick(1500);
          const log = await run(() => window.log);
          assert.ok(log.flightOpacityMin > 0.95, 'phrase stays visible during flight (min opacity=' + log.flightOpacityMin + ')');
          assert.ok(log.phrases.length >= 1, 'phrase updated on landing');
          for (const change of log.phrases) {
            const jump = log.moves.filter((m) => m.start <= change.at).sort((a, b) => b.start - a.start)[0];
            assert.ok(jump && jump.transforming, 'phrase changed during a transformation jump');
            const ratio = (change.at - jump.start) / jump.duration;
            assert.ok(Math.abs(ratio - 0.89) < 0.06, 'phrase swaps on 89% landing frame (ratio=' + ratio.toFixed(3) + ')');
          }

          // ---- 7. Enter "Waiting for you" MID-TRANSFORMATION -> instant cancel, zero stale overwrite
          const midDeadline = Date.now() + 20000;
          let caughtTransform = false;
          while (Date.now() < midDeadline && !caughtTransform) {
            caughtTransform = await run(() => document.querySelector('#primary-row .lc-mover')?.dataset.transforming === 'true');
            if (!caughtTransform) await tick(16);
          }
          assert.equal(caughtTransform, true, 'caught an active transformation in flight');
          await run(() => window.setMode('waiting'));
          await tick(50);
          const waitingNow = await run(() => {
            const mover = document.querySelector('#primary-row .lc-mover');
            const rotor = document.querySelector('#primary-row .lc-rotor');
            const phrase = document.querySelector('#primary-row .lc-phrase');
            const morph = document.querySelector('#primary-row .lc-morph');
            const staticLayers = [...document.querySelectorAll('#primary-row .lc-layer:not(.lc-morph)')];
            const visibleStatic = staticLayers.filter((el) => Number(getComputedStyle(el).opacity) > 0.9 && el.innerHTML !== '');
            const totalAnims =
              mover.getAnimations().length +
              rotor.getAnimations().length +
              phrase.getAnimations().length +
              [...document.querySelectorAll('#primary-row .lc-layer')].reduce((sum, el) => sum + el.getAnimations().length, 0);
            return {
              text: phrase.textContent,
              phraseOpacity: Number(getComputedStyle(phrase).opacity),
              totalAnims,
              moverTransform: getComputedStyle(mover).transform,
              rotorTransform: getComputedStyle(rotor).transform,
              morphEmpty: morph.innerHTML === '',
              visibleStaticCount: visibleStatic.length,
            };
          });
          assert.equal(waitingNow.text, 'Waiting for you', 'Waiting appears immediately');
          assert.equal(waitingNow.phraseOpacity, 1, 'Waiting text is fully opaque');
          assert.equal(waitingNow.totalAnims, 0, 'all animations cancelled immediately');
          assert.match(waitingNow.moverTransform, /^matrix\\(1, 0, 0, 1, 0, 0\\)$/, 'mover snaps neutral');
          assert.match(waitingNow.rotorTransform, /^matrix\\(1, 0, 0, 1, 0, 0\\)$/, 'rotor snaps upright');
          assert.equal(waitingNow.morphEmpty, true, 'morph layer cleaned up');
          assert.equal(waitingNow.visibleStaticCount, 1, 'exactly one crisp static shape remains');

          await tick(3000);
          assert.equal(await run(() => document.querySelector('#primary-row .lc-phrase').textContent), 'Waiting for you', 'no stale phrase overwrites Waiting');

          // ---- 8. Gentle mode ("Writing"): keeps moving with relaxed moves, preserves label
          await run(() => { window.log.moves.length = 0; window.setStatusText('Writing'); window.setMode('gentle'); });
          await tick(300);
          assert.equal(await run(() => document.querySelector('#primary-row .lc-phrase').textContent), 'Writing');
          await tick(4500);
          const gentle = await run(() => ({
            moves: window.log.moves.length,
            phrase: document.querySelector('#primary-row .lc-phrase').textContent,
          }));
          assert.ok(gentle.moves >= 2, 'gentle mode keeps moving (' + gentle.moves + ' moves)');
          assert.equal(gentle.phrase, 'Writing', 'gentle mode preserves truthful label');

          // ---- 9. Light/dark themes + live prefers-reduced-motion toggle
          const colors = await run(() => {
            const darkInk = getComputedStyle(document.querySelector('#primary-row .lc-art .lc-p')).fill;
            document.documentElement.dataset.deckLight = 'true';
            const lightInk = getComputedStyle(document.querySelector('#primary-row .lc-art .lc-p')).fill;
            delete document.documentElement.dataset.deckLight;
            return { darkInk, lightInk };
          });
          assert.notEqual(colors.darkInk, colors.lightInk, 'light and dark themes use distinct grayscale neutrals');

          await run(() => window.setMode('full'));
          await tick(250);
          await win.webContents.debugger.attach('1.3');
          await win.webContents.debugger.sendCommand('Emulation.setEmulatedMedia', {
            features: [{ name: 'prefers-reduced-motion', value: 'reduce' }],
          });
          await tick(300);
          const reducedState = await run(() => ({
            animations: document.querySelector('#primary-row .lc-mover').getAnimations().length +
              document.querySelector('#primary-row .lc-rotor').getAnimations().length,
            width: document.querySelector('#primary-row .lc-art').getBoundingClientRect().width,
          }));
          assert.equal(reducedState.animations, 0, 'reduced motion stops animation loop');
          assert.ok(reducedState.width >= 13 && reducedState.width <= 15, 'static artwork renders at the 14px scaled size, not the old oversized 18px (got ' + reducedState.width.toFixed(2) + 'px)');
          await win.webContents.debugger.sendCommand('Emulation.setEmulatedMedia', {
            features: [{ name: 'prefers-reduced-motion', value: 'no-preference' }],
          });
          await win.webContents.debugger.detach();
          await tick(300);
          assert.ok(await run(() => document.querySelector('#primary-row .lc-mover').getAnimations().length) > 0, 'motion resumes live');

          // ---- 10. visibilitychange suspend/resume + switching to Writing / remounting while hidden
          await run(() => {
            window.__fakeHidden = true;
            Object.defineProperty(document, 'hidden', { configurable: true, get: () => window.__fakeHidden });
            document.dispatchEvent(new Event('visibilitychange'));
          });
          await tick(100);
          assert.equal(await run(() => document.querySelector('#primary-row .lc-mover').getAnimations().length + document.querySelector('#primary-row .lc-rotor').getAnimations().length), 0, 'hidden document suspends companion animations');

          // Switch to Writing while hidden -> must NOT restart animation!
          await run(() => { window.setStatusText('Writing'); window.setMode('gentle'); });
          await tick(400);
          assert.equal(await run(() => document.querySelector('#primary-row .lc-phrase').textContent), 'Writing', 'label still updates while hidden');
          assert.equal(await run(() => document.querySelector('#primary-row .lc-mover').getAnimations().length + document.querySelector('#primary-row .lc-rotor').getAnimations().length), 0, 'switching to Writing while hidden does NOT restart animation');

          // Remount in full mode while hidden -> must NOT start animation until visible!
          await run(() => { window.setMode('full'); window.remountCompanion(); });
          await tick(350);
          assert.equal(await run(() => document.querySelector('#primary-row .lc-mover').getAnimations().length + document.querySelector('#primary-row .lc-rotor').getAnimations().length), 0, 'mounting while hidden does NOT start animation');

          await run(() => {
            window.__fakeHidden = false;
            document.dispatchEvent(new Event('visibilitychange'));
          });
          await tick(250);
          assert.ok(await run(() => document.querySelector('#primary-row .lc-mover').getAnimations().length) > 0, 'visible document resumes companion naturally');

          // ---- 11. Two uninterrupted minutes of automatic operation: strict 5–8s intervals + 12-shape bag exhaustion
          await run(() => window.remountCompanion());
          await tick(120);
          const initial = await run(() => {
            const root = document.querySelector('#primary-row .lc');
            const phrase = document.querySelector('#primary-row .lc-phrase');
            window.longLog = {
              startedAt: performance.now(),
              shapes: [root.dataset.shape],
              phrases: [{ at: performance.now(), text: phrase.textContent }],
            };
            new MutationObserver(() => window.longLog.shapes.push(root.dataset.shape))
              .observe(root, { attributes: true, attributeFilter: ['data-shape'] });
            new MutationObserver(() => window.longLog.phrases.push({ at: performance.now(), text: phrase.textContent }))
              .observe(phrase, { childList: true, characterData: true, subtree: true });
            return { shape: root.dataset.shape, phrase: phrase.textContent };
          });
          assert.ok(initial.shape && initial.phrase, 'fresh mount picks initial shape and phrase');
          await tick(120000);
          const long = await run(() => window.longLog);
          const shapes = long.shapes;
          const phraseEvents = long.phrases;
          const texts = phraseEvents.map((e) => e.text);
          assert.ok(shapes.length >= 15, 'automatic shape rotations in 2 minutes (' + (shapes.length - 1) + ' changes)');
          assert.equal(new Set(shapes.slice(0, 12)).size, 12, 'first bag exhausts all 12 shapes (' + shapes.length + ' total, ' + new Set(shapes.slice(0, 12)).size + ' distinct in first 12)');
          for (let i = 1; i < shapes.length; i++) assert.notEqual(shapes[i], shapes[i - 1], 'no consecutive shape repeat');
          assert.ok(texts.length >= 15, 'automatic phrase rotations in 2 minutes (' + (texts.length - 1) + ' changes)');
          for (let i = 8; i < texts.length; i++) {
            assert.ok(!texts.slice(i - 8, i).includes(texts[i]), 'no phrase repeat inside last 8');
          }
          assert.ok(texts.every((t) => t.trim().length > 0), 'phrases are never blank');

          // Check successive phrase-to-phrase intervals (skip index 1 vs mount start by ~120ms tick offset).
          const intervals = [];
          for (let i = 2; i < phraseEvents.length; i++) {
            const dt = phraseEvents[i].at - phraseEvents[i - 1].at;
            intervals.push(Math.round(dt));
            assert.ok(dt >= 4900 && dt <= 8100, 'phrase interval #' + i + ' stayed inside 5–8s window (got ' + Math.round(dt) + 'ms)');
          }
          assert.ok(intervals.length >= 13, 'measured ' + intervals.length + ' consecutive landing intervals: max=' + Math.max(...intervals) + 'ms, min=' + Math.min(...intervals) + 'ms');

          win.destroy();
          app.exit(0);
        } catch (error) {
          console.error(error);
          app.exit(1);
        }
      });
    `);
    const result = await runElectronScenario(electron, main, temp, { attempts: 1, timeoutMs: 240000 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    await fs.rm(temp, { recursive: true, force: true });
  }
});
