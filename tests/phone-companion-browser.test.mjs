import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

/**
 * Real Chromium geometry of the phone working line with the live activity
 * companion: the icon stays tied to the 13px wording at 1.08em (about 14px)
 * inside a 1.54em slot across phone widths (320-430px) and a desktop width
 * (900px), long status words ellipsize, and the time, chevron and Stop never
 * get squeezed out.
 */
test('working lines scale and retain turn shapes, with live motion and hex settings', { timeout: 180000 }, async () => {
  const temp = await fs.mkdtemp(path.join(os.tmpdir(), 'apex-phone-companion-'));
  const fixture = `<!doctype html><html><meta name="viewport" content="width=device-width,initial-scale=1"><body style="margin:0"><div id="root"></div>
    <script type="module">
    import React from 'react';
    import { createRoot } from 'react-dom/client';
    import '/src/styles.css';
    import '/src/appearance-settings.css';
    import '/src/thinkingGlyph.css';
    import '/src/phone/phone.css';
    import '/src/phone/phone-themes.css';
    import { ThinkingIndicatorControls } from '/src/ThinkingIndicatorControls.tsx';
    import { ParticleActivity } from '/src/ParticleActivity.tsx';
    import { PhoneWorkingTurn } from '/src/phone/PhoneWorkingTurn.tsx';
    import { DEFAULT_THINKING_INDICATOR, thinkingShapeFor } from '/src/thinkingMotion.ts';
    import { LiveActivityCompanion } from '/src/LiveActivityCompanion.tsx';

    const WIDTHS = [320, 360, 390, 430, 900];
    const LONG = 'Null is reading a very long file name that never ends…';

    function Line({ width, mode, status, tag }) {
      return React.createElement('div', { className: 'ph-msg ph-live', id: 'row-' + tag, style: { width: width + 'px' } },
        React.createElement('div', { className: 'ph-working' + (mode === 'waiting' ? ' asking' : '') },
          React.createElement('button', { type: 'button', className: 'ph-working-toggle', 'aria-expanded': 'false' },
            React.createElement(LiveActivityCompanion, { mode, status, showStatus: true }),
            React.createElement('span', { className: 'ph-time' }, '12s'),
            React.createElement('span', { className: 'ph-working-chevron', 'aria-hidden': 'true', style: { width: 16, height: 16 } }, ''),
          ),
          React.createElement('button', { type: 'button', className: 'ph-stop' }, 'Stop'),
        ),
      );
    }

    function Thread({width}) {
      const [workingPhrases, receive] = React.useState();
      React.useEffect(() => {
        window['receive' + width] = () => receive(['Negotiating with the Dynamic Island…', 'Hunting pixels…']);
      }, []);
      return React.createElement('div', { id: 'thread-' + width, style: {width: width + 'px'} },
        React.createElement(PhoneWorkingTurn, {
          name: 'Null', doing: 'Working', companion: 'full', thinkingIndicator: DEFAULT_THINKING_INDICATOR,
          runKey: 'run-' + width, workingPhrases, activity: 'Reading Island styles',
          open: false, progressId: 'steps-' + width, time: '12s', onToggle() {}, onStop() {},
        }));
    }

    function Harness() {
      return React.createElement('div', { className: 'ph-app', style: { display: 'block', height: 'auto', overflow: 'visible' } },
        WIDTHS.flatMap((width) => [
          React.createElement(Thread, {key: 'thread-' + width, width}),
          React.createElement(Line, { key: 'full-' + width, width, mode: 'full', status: 'Working', tag: 'full-' + width }),
          React.createElement(Line, { key: 'long-' + width, width, mode: 'gentle', status: LONG, tag: 'long-' + width }),
          React.createElement(Line, { key: 'wait-' + width, width, mode: 'waiting', status: 'Waiting for you', tag: 'wait-' + width }),
        ]),
      );
    }

    window.__LONG = LONG;
    const root = createRoot(document.getElementById('root'));
    root.render(React.createElement(Harness));

    function Indicators() {
      const [prefs, onChange] = React.useState(DEFAULT_THINKING_INDICATOR);
      const [mode, setMode] = React.useState('full');
      window.setMode = setMode;
      const random = { ...prefs, random: true };
      return React.createElement(React.Fragment, null,
        React.createElement('div', { className: 'ph-app ph-appearance', style: {width: 320, height: 'auto'} },
          React.createElement(PhoneWorkingTurn, { name: 'Null', doing: 'Working', runKey: 'phone',
            companion: mode, thinkingIndicator: random, open: false, progressId: 'p', onToggle() {} }),
          React.createElement('div', { className: 'appearance-settings' },
            React.createElement(ThinkingIndicatorControls, { value: prefs, onChange, phone: true }))),
        React.createElement('div', { className: 'working-line working-line-companion' },
          mode === 'full' && React.createElement(ParticleActivity, { prefs: random, runKey: 'desk', status: 'Working' })),
        mode === 'full' && React.createElement('div', { className: 'working-line working-line-companion', id: 'cycle-line' },
          React.createElement(ParticleActivity, { prefs: { ...DEFAULT_THINKING_INDICATOR, cycle: true }, runKey: 'cycle', status: 'Working' })));
    }
    window.showIndicators = () => root.render(React.createElement(Indicators));
    window.shapes = () => ['phone', 'desk'].map(thinkingShapeFor);
    window.paints = { preview: 0, line: 0 };
    const clear = CanvasRenderingContext2D.prototype.clearRect;
    CanvasRenderingContext2D.prototype.clearRect = function(...args) {
      if (this.canvas.closest('.thinking-preview')) window.paints.preview++;
      if (this.canvas.matches('.thinking-glyph')) window.paints.line++;
      return clear.apply(this, args);
    };
    </script></body></html>`;

  const server = await createServer({
    cacheDir: path.join(temp, 'cache'),
    logLevel: 'error',
    server: { port: 0 },
    plugins: [{
      name: 'phone-companion-fixture',
      configureServer(vite) {
        vite.middlewares.use('/__phone-companion', async (_req, res) => {
          res.setHeader('Content-Type', 'text/html');
          res.end(await vite.transformIndexHtml('/__phone-companion', fixture));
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
        const LONG = 'Null is reading a very long file name that never ends…';
        const win = new BrowserWindow({
          width: 1000, height: 900, show: false,
          webPreferences: { contextIsolation: true, offscreen: true, backgroundThrottling: false },
        });
        const run = (fn, ...args) => win.webContents.executeJavaScript('(' + fn.toString() + ')(' + args.map((a) => JSON.stringify(a)).join(',') + ')');
        const tick = (ms = 60) => new Promise((r) => setTimeout(r, ms));
        try {
          await win.loadURL('http://127.0.0.1:${port}/__phone-companion');
          await tick(400);

          const WIDTHS = [320, 360, 390, 430, 900];
          for (const width of WIDTHS) {
            const live = await run(async (width) => {
              const row = document.getElementById('thread-' + width);
              const glyph = row.querySelector('.thinking-glyph');
              window['receive' + width]();
              await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
              const phrase = row.querySelector('.lc-phrase');
              const time = row.querySelector('.ph-time').getBoundingClientRect();
              const stop = row.querySelector('.ph-stop').getBoundingClientRect();
              return {
                same: !!glyph && row.querySelector('.thinking-glyph') === glyph,
                text: phrase.textContent, height: phrase.getBoundingClientRect().height,
                status: row.querySelector('[role=status]').textContent,
                fits: time.right < stop.left && stop.right <= row.getBoundingClientRect().right + 1,
              };
            }, width);
            assert.equal(live.text, 'Negotiating with the Dynamic Island…');
            assert.equal(live.status, 'Working');
            assert.ok(live.same && live.fits && live.height <= 24, width + 'px ' + JSON.stringify(live));
            const geometry = await run((width) => {
              const read = (tag) => {
                const row = document.getElementById('row-' + tag);
                const working = row.querySelector('.ph-working');
                const button = row.querySelector('.ph-working-toggle');
                const lc = row.querySelector('.lc');
                const lcStyle = getComputedStyle(lc);
                const phrase = row.querySelector('.lc-phrase');
                const moverStyle = getComputedStyle(row.querySelector('.lc-mover'));
                const slotStyle = getComputedStyle(row.querySelector('.lc-slot'));
                const art = row.querySelector('.lc-art');
                const phraseStyle = getComputedStyle(phrase);
                const time = row.querySelector('.ph-time').getBoundingClientRect();
                const chevron = row.querySelector('.ph-working-chevron').getBoundingClientRect();
                const stop = row.querySelector('.ph-stop').getBoundingClientRect();
                const btn = button.getBoundingClientRect();
                const rowRect = row.getBoundingClientRect();
                const workingRect = working.getBoundingClientRect();
                return {
                  mode: lc.dataset.mode,
                  shape: lc.dataset.shape || '',
                  font: Number.parseFloat(lcStyle.fontSize),
                  art: Number.parseFloat(moverStyle.height),
                  artW: Number.parseFloat(moverStyle.width),
                  slot: Number.parseFloat(slotStyle.height),
                  phraseText: phrase.textContent,
                  phraseColor: phraseStyle.color,
                  phraseClientWidth: phrase.clientWidth,
                  phraseScrollWidth: phrase.scrollWidth,
                  phraseHeight: phrase.getBoundingClientRect().height,
                  hasSvg: Boolean(art && art.querySelector('rect')),
                  btnLeft: btn.left, btnRight: btn.right,
                  timeRight: time.right,
                  chevronRight: chevron.right,
                  chevronLeft: chevron.left,
                  stopLeft: stop.left, stopRight: stop.right,
                  rowLeft: rowRect.left,
                  rowRight: rowRect.right,
                  workingRight: workingRect.right,
                  pageWidth: document.documentElement.scrollWidth,
                  viewportWidth: window.innerWidth,
                };
              };
              return { full: read('full-' + width), long: read('long-' + width), waiting: read('wait-' + width) };
            }, width);

            for (const kind of ['full', 'long', 'waiting']) {
              const g = geometry[kind];
              const label = kind + ' at ' + width + 'px';
              assert.ok(Math.abs(g.font - 13) < 0.1, label + ': companion inherits 13px working-line text (got ' + g.font + ')');
              assert.ok(Math.abs(g.art / g.font - 1.08) < 0.03, label + ': icon is 1.08em of the wording (got ' + (g.art / g.font).toFixed(3) + 'em)');
              assert.ok(Math.abs(g.artW / g.font - 1.08) < 0.03, label + ': icon width matches height');
              assert.ok(Math.abs(g.slot / g.font - 1.54) < 0.03, label + ': slot is 1.54em (got ' + (g.slot / g.font).toFixed(3) + 'em)');
              assert.ok(g.art <= 15, label + ': icon stays under 15px (got ' + g.art.toFixed(2) + 'px)');
              assert.ok(g.phraseHeight <= 24, label + ': phrase stays on one line (height=' + g.phraseHeight.toFixed(1) + ')');
              assert.ok(g.timeRight <= g.btnRight + 0.5 && g.timeRight <= g.chevronLeft + 0.5, label + ': time stays visible before the chevron');
              assert.ok(g.chevronRight <= g.btnRight + 0.5 && g.chevronRight - g.chevronLeft > 8, label + ': chevron stays inside the button');
              assert.ok(g.stopLeft >= g.rowLeft - 0.5 && g.stopRight <= g.rowRight + 0.5, label + ': Stop stays inside the row (left=' + g.stopLeft.toFixed(1) + ', right=' + g.stopRight.toFixed(1) + ')');
              assert.ok(g.rowRight - g.rowLeft <= width + 0.5, label + ': working row does not overflow ' + width + 'px (width=' + (g.rowRight - g.rowLeft).toFixed(1) + ')');
              assert.ok(g.workingRight <= g.rowRight + 0.5, label + ': working line fits its row');
              assert.ok(g.pageWidth <= g.viewportWidth + 1, label + ': page has no horizontal overflow (' + g.pageWidth + ' vs ' + g.viewportWidth + ')');
            }

            assert.equal(geometry.full.mode, 'full', 'full width ' + width + ': full data-mode');
            assert.ok(geometry.full.shape.length > 0, 'full width ' + width + ': shape chosen');
            assert.ok(geometry.full.hasSvg, 'full width ' + width + ': shape artwork rendered');
            assert.equal(geometry.full.phraseText, 'Working', 'full width ' + width + ': truthful status stays beside the icon');
            assert.equal(geometry.long.mode, 'gentle', 'width ' + width + ': gentle data-mode');
            assert.equal(geometry.long.phraseText, LONG, 'width ' + width + ': gentle keeps the truthful status');
            assert.equal(geometry.waiting.mode, 'waiting', 'width ' + width + ': waiting data-mode');
            assert.equal(geometry.waiting.phraseText, 'Waiting for you', 'width ' + width + ': waiting wording');
            if (width <= 430) {
              assert.ok(geometry.long.phraseScrollWidth > geometry.long.phraseClientWidth, 'width ' + width + ': long status ellipsizes instead of wrapping');
            }
          }
          const frame = () => run(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true)))));
          await run(() => window.showIndicators());
          await frame();
          const initial = await run(() => window.shapes());
          assert.ok(initial.every(Boolean));
          assert.notEqual(initial[0], initial[1]);
          await run(() => window.setMode('waiting'));
          await frame();
          assert.equal(await run(() => document.querySelectorAll('.thinking-glyph').length), 0);
          await run(() => window.setMode('full'));
          await frame();
          assert.deepEqual(await run(() => window.shapes()), initial, 'same run after a priority status');

          await run(() => document.querySelectorAll('.lc').forEach(line => line.style.fontSize = '20px'));
          await frame();
          const sizes = await run(() => Array.from(document.querySelectorAll('.thinking-glyph'), glyph => [
            glyph.getBoundingClientRect().width, glyph.width, Math.round(34 * Math.min(3, Math.max(1, Math.round(devicePixelRatio)))),
          ]));
          assert.equal(sizes.length, 3, 'phone line, plain line and cycling line all scale');
          for (const [width, pixels, expected] of sizes) {
            assert.equal(width, 34, '1.7em at 20px');
            assert.equal(pixels, expected, 'the buffer follows resized type');
          }
          const preview = await run(() => {
            const box = document.querySelector('.thinking-preview-frame');
            const settings = document.querySelector('.appearance-settings');
            return [box.offsetWidth, getComputedStyle(box).borderTopWidth, box.querySelector('canvas').offsetWidth,
              document.querySelectorAll('.thinking-tile').length, document.querySelector('.thinking-tile canvas').offsetWidth,
              settings.scrollWidth <= settings.clientWidth];
          });
          assert.deepEqual(preview, [56, '1px', 56, 8, 44, true], 'styled phone preview and tiles at 320px');

          // Compare the actual painted canvas pixels against the computed text
          // gradient stops so forcing the canvas grey or removing the gradient
          // fails immediately.
          const readCycle = () => run(() => {
            const line = document.getElementById('cycle-line');
            const phrase = line.querySelector('.lc-phrase');
            const canvas = line.querySelector('canvas');
            const { data } = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height);
            let alpha = -1;
            let pixel = null;
            for (let i = 0; i < data.length; i += 4) {
              if (data[i + 3] > alpha) {
                alpha = data[i + 3];
                pixel = [data[i], data[i + 1], data[i + 2], data[i + 3]];
              }
            }
            const style = getComputedStyle(phrase);
            return {
              pixel,
              image: style.backgroundImage,
              clip: style.backgroundClip || style.webkitBackgroundClip,
              color: style.color,
            };
          });
          const parseGradientStops = (image) => {
            assert.match(image, /^linear-gradient\\(/, 'the words render a linear-gradient shimmer: ' + image);
            const stops = [];
            for (const match of image.matchAll(/rgba?\\(([^)]+)\\)|color\\(srgb\\s+([^)]+)\\)/g)) {
              if (match[1]) {
                stops.push(match[1].split(/[\\s,/]+/).filter(Boolean).slice(0, 3).map((n) => Math.round(Number(n))));
              } else {
                stops.push(match[2].trim().split(/[\\s/]+/).slice(0, 3).map((n) => Math.round(Number(n) * 255)));
              }
            }
            assert.ok(stops.length >= 3, 'the shimmer gradient includes base, highlight and base stops: ' + image);
            return stops;
          };
          const maxDiff = (a, b) => Math.max(...a.map((value, i) => Math.abs(value - b[i])));
          const chroma = (rgb) => Math.max(...rgb) - Math.min(...rgb);
          const assertMatches = (sample, label) => {
            assert.ok(sample.pixel && sample.pixel[3] > 0, label + ': canvas painted visible pixels');
            assert.equal(sample.clip, 'text', label + ': gradient clips to text');
            assert.equal(sample.color, 'rgba(0, 0, 0, 0)', label + ': text fill stays transparent so the gradient shows');
            const canvasRgb = sample.pixel.slice(0, 3);
            const stops = parseGradientStops(sample.image);
            assert.ok(chroma(canvasRgb) > 20, label + ': canvas paints a cycling color, not grey (' + JSON.stringify(canvasRgb) + ')');
            assert.ok(maxDiff(canvasRgb, stops[0]) <= 3, label + ': canvas fill matches gradient start stop (' + JSON.stringify([canvasRgb, stops[0]]) + ')');
            assert.ok(maxDiff(canvasRgb, stops[stops.length - 1]) <= 3, label + ': canvas fill matches gradient end stop (' + JSON.stringify([canvasRgb, stops[stops.length - 1]]) + ')');
            const expectedHi = canvasRgb.map((c) => Math.round(c * 0.55 + 255 * 0.45));
            assert.ok(stops.some((stop) => maxDiff(expectedHi, stop) <= 4), label + ': gradient highlight mixes the live ink toward white (' + JSON.stringify([expectedHi, stops]) + ')');
            return { canvasRgb, baseStop: stops[0] };
          };
          const firstCycle = await readCycle();
          const first = assertMatches(firstCycle, 'initial cycle frame');
          await new Promise((resolve) => setTimeout(resolve, 700));
          await frame();
          const secondCycle = await readCycle();
          const second = assertMatches(secondCycle, 'advanced cycle frame');
          assert.ok(maxDiff(first.canvasRgb, second.canvasRgb) > 3, 'the canvas fill advances over time');
          assert.ok(maxDiff(first.baseStop, second.baseStop) > 3, 'the text gradient advances over time');
          await run(() => document.getElementById('cycle-line').remove());

          const dbg = win.webContents.debugger;
          dbg.attach('1.3');
          const motion = async (value) => {
            await dbg.sendCommand('Emulation.setEmulatedMedia', {features: [{name: 'prefers-reduced-motion', value}]});
            await frame();
          };
          await motion('reduce');
          const still = await run(() => window.paints);
          await frame();
          assert.deepEqual(await run(() => window.paints), still, 'both canvases stop while settings stays open');
          await motion('no-preference');
          const resumed = await run(() => window.paints);
          await frame();
          const moving = await run(() => window.paints);
          assert.ok(moving.preview > resumed.preview && moving.line > resumed.line, 'both restart');
          const enterHex = async text => {
            await run(() => document.querySelector('.appearance-color-inputs input[type=text]').select());
            await dbg.sendCommand('Input.insertText', {text});
            await frame();
            await run(() => document.activeElement.blur());
            await frame();
            return run(() => {
              const input = document.querySelector('.appearance-color-inputs input[type=text]');
              return [input.value, input.getAttribute('aria-invalid'), document.querySelector('input[type=color]').value];
            });
          };
          assert.deepEqual(await enterHex('  #abcdEF  '), ['#ABCDEF', 'false', '#abcdef']);
          assert.deepEqual(await enterHex('#1234567'), ['#1234567', 'true', '#abcdef']);
          dbg.detach();
          console.log('phone companion geometry: 320/360/390/430/900px all passed');
        } catch (error) {
          console.error(error);
          app.exit(1);
          return;
        }
        app.exit(0);
      });
    `);

    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 90000 });
    assert.match(result.output, /phone companion geometry: 320\/360\/390\/430\/900px all passed/, result.output);
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
  }
});
