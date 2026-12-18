import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

/**
 * Full Chromium DOM verification of the desktop live activity companion:
 * - Growing 22/44/66/88px live activity window compatibility + quiet static dot
 * - Fixed 32px companion footer, 0px layout shift across phrases/modes/narrow widths (430px & 360px)
 * - Shared moving container for static + pixel-morph layers, airborne 40%-64% rearrangement with no empty frame
 * - Phrase opacity stays 1 during flight and changes right on the 89% landing frame
 * - Transitioning to "Waiting for you" MID-TRANSFORMATION cancels everything with zero stale overwrite
 * - Gentle mode ("Writing"), live prefers-reduced-motion toggle, light/dark themes, visibilitychange pause/resume
 * - Two uninterrupted minutes of automatic shape + phrase rotation
 */
test('live activity companion: full Chromium physics, midair morph, narrow layout, mid-transform Waiting, and 2-minute run', { timeout: 260000 }, async () => {
  const temp = await fs.mkdtemp(path.join(os.tmpdir(), 'apex-live-companion-dom-'));
  const fixture = `<!doctype html><html><meta name="viewport" content="width=device-width,initial-scale=1"><body><div id="root"></div>
    <script type="module">
    import React, { useState } from 'react';
    import { createRoot } from 'react-dom/client';
    import '/src/styles.css';
    import { WorkSteps } from '/src/WorkSteps.tsx';
    import { LiveActivityCompanion } from '/src/LiveActivityCompanion.tsx';

    const ALL_STEPS = [
      { key: 's1', parent: null, kind: 'command', label: 'Checking git status', folder: null, detail: 'git status --short', output: 'M src/App.tsx', status: 'done', exit_code: 0, duration_ms: 120 },
      { key: 's2', parent: null, kind: 'read', label: 'Reading ChatPane', folder: null, detail: 'sed -n 1,40p', output: '40 lines', status: 'done', exit_code: 0, duration_ms: 90 },
      { key: 's3', parent: null, kind: 'search', label: 'Finding the footer', folder: null, detail: 'rg working-line', output: '3 matches', status: 'done', exit_code: 0, duration_ms: 80 },
      { key: 's4', parent: null, kind: 'edit', label: 'Wiring the companion', folder: null, detail: 'apply_patch ChatPane.tsx', output: 'updated', status: 'done', exit_code: 0, duration_ms: 150 },
      { key: 's5', parent: null, kind: 'command', label: 'Running the suite', folder: null, detail: 'node --test', output: 'passing', status: 'done', exit_code: 0, duration_ms: 210 },
      { key: 's6', parent: null, kind: 'command', label: 'Typechecking', folder: null, detail: 'npx tsc --noEmit', output: 'ok', status: 'running', exit_code: null, duration_ms: null },
    ];

    function Harness() {
      const [mode, setMode] = useState('full');
      const [count, setCount] = useState(1);
      const [instance, setInstance] = useState(0);
      window.setMode = setMode;
      window.setStepCount = setCount;
      window.remountCompanion = () => setInstance((n) => n + 1);
      const steps = ALL_STEPS.slice(0, count).map((step, index, list) =>
        index === list.length - 1 ? { ...step, status: 'running' } : { ...step, status: 'done' }
      );
      const turn = {
        steps,
        todo: [{ text: 'Wire the companion', status: 'in_progress' }],
        structured: true,
        timeline: [{ kind: 'text', text: 'On it.' }, { kind: 'activity', keys: steps.map((s) => s.key) }],
      };
      return React.createElement('div', { id: 'wrap', style: { width: '430px', padding: '16px', boxSizing: 'border-box' } },
        React.createElement('div', { className: 'bubble bot writing', id: 'bubble' },
          React.createElement('span', { className: 'speaker' }, 'Negron'),
          React.createElement(WorkSteps, { turn, live: true, liveWindow: true, companion: true }),
          React.createElement('div', { className: 'working-line working-line-compact working-line-companion' },
            React.createElement(LiveActivityCompanion, {
              key: instance,
              mode,
              status: mode === 'waiting' ? 'Waiting for you' : mode === 'gentle' ? 'Writing' : undefined,
            }),
            React.createElement('span', { className: 'working-right' },
              React.createElement('span', { className: 'working-time' }, '12s'),
              React.createElement('button', { type: 'button', className: 'bubble-stop', id: 'stop', onClick: () => { window.stopClicked = true; } }, 'Stop'),
            ),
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
          width: 900, height: 900, show: false,
          webPreferences: { contextIsolation: true, offscreen: true, backgroundThrottling: false },
        });
        const run = (fn, ...args) => win.webContents.executeJavaScript('(' + fn.toString() + ')(' + args.map((a) => JSON.stringify(a)).join(',') + ')');
        const tick = (ms = 40) => new Promise((r) => setTimeout(r, ms));

        try {
          await win.loadURL('http://127.0.0.1:${port}/__companion');
          await tick(200);

          const geometry = () => run(() => {
            const wrap = document.getElementById('wrap').getBoundingClientRect();
            const row = document.querySelector('.working-line');
            const line = row.getBoundingClientRect();
            const style = getComputedStyle(row);
            const contentHeight = line.height - Number.parseFloat(style.paddingTop) - Number.parseFloat(style.borderTopWidth);
            const time = document.querySelector('.working-time').getBoundingClientRect();
            const stop = document.getElementById('stop').getBoundingClientRect();
            const below = document.getElementById('below').getBoundingClientRect();
            const list = document.querySelector('.work-steps-window').getBoundingClientRect();
            const spinner = document.querySelector('.work-steps-window .work-steps-spinner');
            const spinnerStyle = spinner ? getComputedStyle(spinner) : null;
            return {
              wrapRight: wrap.right,
              lineHeight: Math.round(contentHeight),
              timeLeft: time.left,
              timeTop: time.top,
              stopLeft: stop.left,
              stopRight: stop.right,
              stopTop: stop.top,
              belowTop: below.top,
              windowHeight: Math.round(list.height),
              spinnerAnim: spinnerStyle?.animationName ?? null,
              spinnerWidth: spinnerStyle ? Number.parseFloat(spinnerStyle.width) : null,
            };
          });

          // ---- 1. Growing 22/44/66/88px live window compatibility + quiet static dot
          for (const [count, expectedHeight] of [[1, 22], [2, 44], [3, 66], [4, 88], [6, 88]]) {
            await run((n) => window.setStepCount(n), count);
            await tick(60);
            const snap = await geometry();
            assert.equal(snap.windowHeight, expectedHeight, count + ' rows -> ' + expectedHeight + 'px');
            assert.equal(snap.lineHeight, 32, 'footer row stays 32px at ' + count + ' rows');
            assert.equal(snap.spinnerAnim, 'none', 'active-row spinner replaced by quiet static dot');
            assert.equal(snap.spinnerWidth, 5, 'quiet static dot is 5px');
          }

          // Instrument phrases, shapes, moves, and flight opacity checks.
          await run(() => {
            window.log = { phrases: [], moves: [], shapes: [], flightOpacityMin: 1 };
            const phrase = document.querySelector('.lc-phrase');
            new MutationObserver(() => window.log.phrases.push({ at: performance.now(), text: phrase.textContent }))
              .observe(phrase, { childList: true, characterData: true, subtree: true });
            const root = document.querySelector('.lc');
            new MutationObserver(() => window.log.shapes.push({ at: performance.now(), shape: root.dataset.shape }))
              .observe(root, { attributes: true, attributeFilter: ['data-shape'] });
            const seen = new Set();
            const sample = () => {
              const mover = document.querySelector('.lc-mover');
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

          // ---- 2. Narrow layout stability (430px and 360px)
          const base = await geometry();
          assert.equal(base.lineHeight, 32);
          assert.equal(base.windowHeight, 88);
          assert.ok(base.timeLeft < base.stopLeft, 'timer anchored before Stop');
          assert.ok(Math.abs(base.timeTop - base.stopTop) < 4, 'timer and Stop on one line at 430px');
          assert.ok(base.stopRight <= base.wrapRight, 'Stop does not wrap or overflow at 430px');

          for (let i = 0; i < 6; i++) {
            await tick(600);
            const snap = await geometry();
            assert.equal(snap.lineHeight, 32, 'row height stays 32px');
            assert.equal(snap.belowTop, base.belowTop, 'nothing below footer shifts');
            assert.ok(Math.abs(snap.timeLeft - base.timeLeft) < 0.5, 'timer never shifts horizontally');
            assert.ok(Math.abs(snap.stopLeft - base.stopLeft) < 0.5, 'Stop never shifts horizontally');
          }

          await run(() => { document.getElementById('wrap').style.width = '360px'; });
          await tick(200);
          const narrow = await geometry();
          assert.equal(narrow.lineHeight, 32, 'still 32px at 360px');
          assert.ok(Math.abs(narrow.timeTop - narrow.stopTop) < 4, 'timer and Stop on one line at 360px');
          assert.ok(narrow.stopRight <= narrow.wrapRight, 'Stop stays inside 360px pane');

          // ---- 3. Preserved activity interactions (Show all, row details, Stop)
          assert.equal(await run(() => document.querySelector('.work-steps-window-toggle')?.textContent), 'Show all');
          await run(() => document.querySelector('.work-steps-window-toggle').click());
          await tick(80);
          assert.equal(await run(() => document.querySelector('.work-steps-window-toggle')?.textContent), 'Show recent');
          assert.equal(await run(() => document.querySelectorAll('.work-steps-window .work-steps-item').length), 6);
          await run(() => document.querySelector('.work-steps-window-toggle').click());
          await tick(80);
          assert.equal(await run(() => document.querySelector('.work-steps-window-toggle')?.textContent), 'Show all');
          const rowCount = await run(() => document.querySelectorAll('.work-steps-window .work-steps-step').length);
          await run((idx) => document.querySelectorAll('.work-steps-window .work-steps-step')[idx].click(), rowCount - 1);
          await tick(80);
          assert.equal(await run((idx) => document.querySelectorAll('.work-steps-window .work-steps-step')[idx].getAttribute('aria-expanded'), rowCount - 1), 'true');
          await run((idx) => document.querySelectorAll('.work-steps-window .work-steps-step')[idx].click(), rowCount - 1);
          await run(() => document.getElementById('stop').click());
          assert.equal(await run(() => window.stopClicked === true), true);

          // ---- 4. Shared moving container & airborne pixel-by-pixel swap + 89% landing phrase sync
          const structure = await run(() => {
            const mover = document.querySelector('.lc-mover');
            const layers = [...document.querySelectorAll('.lc-layer')];
            return { count: layers.length, allInsideMover: layers.every((el) => el.parentElement === mover) };
          });
          assert.equal(structure.count, 3, 'two static layers + morph layer');
          assert.equal(structure.allInsideMover, true, 'all artwork layers share one moving container');

          await run(() => { window.log.phrases.length = 0; window.log.moves.length = 0; window.log.flightOpacityMin = 1; });
          const swapDeadline = Date.now() + 20000;
          let morphSnap = null;
          while (Date.now() < swapDeadline && !morphSnap) {
            morphSnap = await run(() => {
              const mover = document.querySelector('.lc-mover');
              if (mover?.dataset.transforming !== 'true') return null;
              const morph = document.querySelector('.lc-morph');
              const morphOp = Number(getComputedStyle(morph).opacity);
              if (morphOp < 0.5) return null;
              const staticOps = [...document.querySelectorAll('.lc-layer:not(.lc-morph)')].map((el) => Number(getComputedStyle(el).opacity));
              const matrix = new DOMMatrix(getComputedStyle(mover).transform);
              const rectCount = morph.querySelectorAll('rect').length;
              return { translateY: matrix.m42, morphOp, staticOps, rectCount };
            });
            if (!morphSnap) await tick(16);
          }
          assert.ok(morphSnap, 'observed active pixel morph during transformation');
          assert.ok(morphSnap.translateY < -1.5, 'pixel morph occurs airborne (y=' + morphSnap.translateY.toFixed(2) + ')');
          assert.ok(morphSnap.rectCount >= 45, 'pixel-by-pixel morph renders individual pixel rects (' + morphSnap.rectCount + ')');
          assert.ok(morphSnap.staticOps.every((op) => op < 0.05), 'static layers hidden during morph (never both full opacity)');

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

          // ---- 5. Enter "Waiting for you" MID-TRANSFORMATION -> instant cancel, zero stale overwrite
          const midDeadline = Date.now() + 20000;
          let caughtTransform = false;
          while (Date.now() < midDeadline && !caughtTransform) {
            caughtTransform = await run(() => document.querySelector('.lc-mover')?.dataset.transforming === 'true');
            if (!caughtTransform) await tick(16);
          }
          assert.equal(caughtTransform, true, 'caught an active transformation in flight');
          await run(() => window.setMode('waiting'));
          await tick(50);
          const waitingNow = await run(() => {
            const mover = document.querySelector('.lc-mover');
            const phrase = document.querySelector('.lc-phrase');
            const morph = document.querySelector('.lc-morph');
            const staticLayers = [...document.querySelectorAll('.lc-layer:not(.lc-morph)')];
            const visibleStatic = staticLayers.filter((el) => Number(getComputedStyle(el).opacity) > 0.9 && el.innerHTML !== '');
            const totalAnims =
              mover.getAnimations().length +
              phrase.getAnimations().length +
              [...document.querySelectorAll('.lc-layer')].reduce((sum, el) => sum + el.getAnimations().length, 0);
            return {
              text: phrase.textContent,
              phraseOpacity: Number(getComputedStyle(phrase).opacity),
              totalAnims,
              transform: getComputedStyle(mover).transform,
              morphEmpty: morph.innerHTML === '',
              visibleStaticCount: visibleStatic.length,
            };
          });
          assert.equal(waitingNow.text, 'Waiting for you', 'Waiting appears immediately');
          assert.equal(waitingNow.phraseOpacity, 1, 'Waiting text is fully opaque');
          assert.equal(waitingNow.totalAnims, 0, 'all animations cancelled immediately');
          assert.match(waitingNow.transform, /^matrix\\(1, 0, 0, 1, 0, 0\\)$/, 'companion snaps upright to neutral');
          assert.equal(waitingNow.morphEmpty, true, 'morph layer cleaned up');
          assert.equal(waitingNow.visibleStaticCount, 1, 'exactly one crisp static shape remains');

          await tick(3000);
          assert.equal(await run(() => document.querySelector('.lc-phrase').textContent), 'Waiting for you', 'no stale phrase overwrites Waiting');

          // ---- 6. Gentle mode ("Writing"): keeps moving with relaxed moves, preserves label
          await run(() => { window.log.moves.length = 0; window.setMode('gentle'); });
          await tick(300);
          assert.equal(await run(() => document.querySelector('.lc-phrase').textContent), 'Writing');
          await tick(4500);
          const gentle = await run(() => ({
            moves: window.log.moves.length,
            phrase: document.querySelector('.lc-phrase').textContent,
          }));
          assert.ok(gentle.moves >= 2, 'gentle mode keeps moving (' + gentle.moves + ' moves)');
          assert.equal(gentle.phrase, 'Writing', 'gentle mode preserves truthful label');

          // ---- 7. Light/dark themes + live prefers-reduced-motion toggle
          const colors = await run(() => {
            const darkInk = getComputedStyle(document.querySelector('.lc-art .lc-p')).fill;
            document.documentElement.dataset.deckLight = 'true';
            const lightInk = getComputedStyle(document.querySelector('.lc-art .lc-p')).fill;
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
            animations: document.querySelector('.lc-mover').getAnimations().length,
            width: document.querySelector('.lc-art').getBoundingClientRect().width,
          }));
          assert.equal(reducedState.animations, 0, 'reduced motion stops animation loop');
          assert.ok(reducedState.width >= 17, 'static 18px artwork remains clearly visible');
          await win.webContents.debugger.sendCommand('Emulation.setEmulatedMedia', {
            features: [{ name: 'prefers-reduced-motion', value: 'no-preference' }],
          });
          await win.webContents.debugger.detach();
          await tick(300);
          assert.ok(await run(() => document.querySelector('.lc-mover').getAnimations().length) > 0, 'motion resumes live');

          // ---- 7b. visibilitychange suspend/resume
          await run(() => {
            window.__fakeHidden = true;
            Object.defineProperty(document, 'hidden', { configurable: true, get: () => window.__fakeHidden });
            document.dispatchEvent(new Event('visibilitychange'));
          });
          await tick(100);
          assert.equal(await run(() => document.querySelector('.lc-mover').getAnimations().length), 0, 'hidden document suspends companion animations');
          await run(() => {
            window.__fakeHidden = false;
            document.dispatchEvent(new Event('visibilitychange'));
          });
          await tick(250);
          assert.ok(await run(() => document.querySelector('.lc-mover').getAnimations().length) > 0, 'visible document resumes companion naturally');

          // ---- 8. Two uninterrupted minutes of automatic operation from a fresh bag
          await run(() => window.remountCompanion());
          await tick(120);
          const initial = await run(() => {
            const root = document.querySelector('.lc');
            const phrase = document.querySelector('.lc-phrase');
            window.longLog = {
              shapes: [root.dataset.shape],
              phrases: [phrase.textContent],
            };
            new MutationObserver(() => window.longLog.shapes.push(root.dataset.shape))
              .observe(root, { attributes: true, attributeFilter: ['data-shape'] });
            new MutationObserver(() => window.longLog.phrases.push(phrase.textContent))
              .observe(phrase, { childList: true, characterData: true, subtree: true });
            return { shape: root.dataset.shape, phrase: phrase.textContent };
          });
          assert.ok(initial.shape && initial.phrase, 'fresh mount picks initial shape and phrase');
          await tick(120000);
          const long = await run(() => window.longLog);
          const shapes = long.shapes;
          const texts = long.phrases;
          assert.ok(shapes.length >= 13, 'automatic shape rotations in 2 minutes (' + (shapes.length - 1) + ' changes)');
          assert.equal(new Set(shapes.slice(0, 12)).size, 12, 'first bag exhausts all 12 shapes (' + shapes.length + ' total, ' + new Set(shapes.slice(0, 12)).size + ' distinct in first 12)');
          for (let i = 1; i < shapes.length; i++) assert.notEqual(shapes[i], shapes[i - 1], 'no consecutive shape repeat');
          assert.ok(texts.length >= 13, 'automatic phrase rotations in 2 minutes (' + (texts.length - 1) + ' changes)');
          for (let i = 8; i < texts.length; i++) {
            assert.ok(!texts.slice(i - 8, i).includes(texts[i]), 'no phrase repeat inside last 8');
          }
          assert.ok(texts.every((t) => t.trim().length > 0), 'phrases are never blank');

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
