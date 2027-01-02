import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// A still picture is one drawing instead of 100 cells. Screenshot both in every
// place that resizes, rescales or styles the icons around them.
const places = [
  ['sm', 'ph-by'], ['md', 'ph-by'], ['lg', 'ph-by'], ['sm', 'ph-chat-stack'], ['sm', 'ph-tabs'],
  ['sm', 'queued-inline', 'q-for'], ['sm', 'composer-bots', '', 'tiles'], ['md', 'composer-bots', '', 'two-line'],
  ['md', 'composer-bots', '', 'ticket'], ['sm', 'assistant-float-avatar'], ['lg', 'al-identity-photo'],
  ['lg', 'ph-app', 'al-identity-photo'], ['lg', 'al-photo-preview'],
  ['md', 'assistant-workspace', 'apex-agent-message-meta'], ['sm', 'ph-call-pick'], ['md', 'bot-row'],
  ['sm', 'phone-designed'], ['sm', 'ph-crew-add', 'ph-crew-chip'],
];

const html = `<!doctype html><body style="margin:0"><main style="display:grid;grid-template-columns:repeat(6,130px);grid-auto-rows:130px"></main><script type="module">
  import React from 'react';
  import { createRoot } from 'react-dom/client';
  import { flushSync } from 'react-dom';
  import { Avatar } from '/src/Avatar.tsx';
  import '/src/styles.css';
  import '/src/clay-theme.css';
  import '/src/assistant-float.css';
  import '/src/assistant-workspace.css';
  import '/src/bot-chip-styles.css';
  import '/src/alfred/parts/Identity.css';
  import '/src/alfred/parts/Photo.css';
  import '/src/phone/phone.css';
  import '/src/phone/voice-call.css';
  const roots = ${JSON.stringify(places)}.map(([size, outer, inner, chips]) => {
    const cell = document.createElement('div');
    cell.style.cssText = 'padding:16px';
    const host = document.createElement('div');
    host.className = outer;
    // Keep the app-wide layout of these wrappers from moving the picture around.
    host.style.cssText = 'position:relative;display:block;width:auto;height:auto;min-width:0;min-height:0;padding:0;margin:0;inset:auto';
    if (chips) host.dataset.chipStyle = chips;
    const target = inner ? host.appendChild(Object.assign(document.createElement('span'), { className: inner })) : host;
    cell.append(host);
    document.querySelector('main').append(cell);
    return { size, root: createRoot(target) };
  });
  // "cells" is the working grid with its shimmer class taken off: the elements
  // every picture used to be made of.
  window.draw = (cells, levels, theme) => {
    document.documentElement.dataset.deckTheme = theme;
    for (const { size, root } of roots) {
      flushSync(() => root.render(null));
      flushSync(() => root.render(React.createElement(Avatar, { seed: 'wiseup', color: '#2dd4bf', size, levels, working: cells })));
    }
    if (cells) for (const icon of document.querySelectorAll('.identicon')) icon.classList.remove('working');
    return {
      cells: document.querySelectorAll('.identicon i').length,
      elements: document.querySelectorAll('main *').length,
      boxes: [...document.querySelectorAll('.identicon')].map(icon => {
        const { x, y, width, height } = icon.getBoundingClientRect();
        const style = getComputedStyle(icon);
        const zoom = width / icon.offsetWidth;
        // The cell and gap on screen, in CSS pixels, through any transform.
        const px = name => parseFloat(style.getPropertyValue(name + '-n')) * zoom;
        return { x, y, width, height, cell: px('--cell'), gap: px('--gap') };
      }),
    };
  };
</script></body>`;

test('a still picture is a few paths that look like its 100 cells at every size and scale', async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'avatar-still-'));
  const server = await createServer({
    cacheDir: path.join(temp, 'cache'), logLevel: 'error', server: { port: 0 },
    plugins: [{ name: 'avatar-still', configureServer(vite) {
      vite.middlewares.use('/__still', async (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(await vite.transformIndexHtml('/__still', html));
      });
    } }],
  });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    fs.writeFileSync(main, `
      const {app, BrowserWindow, nativeImage} = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => {
        const count = ${places.length};
        const failures = [];
        for (const scale of [1, 2, 3]) {
          // An offscreen window renders, and captures, at the scale it was made with.
          const win = new BrowserWindow({show:false, width:800, height:420, useContentSize:true,
            webPreferences:{backgroundThrottling:false, offscreen:{deviceScaleFactor:scale}}});
          const run = code => win.webContents.executeJavaScript('(async () => (' + code + '))()');
          await win.loadURL('http://localhost:${server.httpServer.address().port}/__still');
          for (const [theme, levels] of [['default'], ['default', {context:0.35, plan:0.75}], ['clay'], ['clay', {context:0.05, plan:0.8}]]) {
            const shot = async cells => {
              const drawn = await run('draw(' + cells + ',' + JSON.stringify(levels) + ',"' + theme + '")');
              await run('new Promise(r => setTimeout(r, 200))');
              const data = (await win.webContents.capturePage()).toPNG();
              if (process.env.AVATAR_SHOTS) require('node:fs').writeFileSync(require('node:path').join(process.env.AVATAR_SHOTS,
                [scale, theme, levels ? 'battery' : 'plain', cells ? 'cells' : 'still'].join('-') + '.png'), data);
              const image = nativeImage.createFromBuffer(data);
              assert.equal(image.getSize().width, 800 * scale, 'captured at ' + scale + 'x');
              return {...drawn, pixels: image.toBitmap(), width: image.getSize().width};
            };
            const before = await shot(true);
            const after = await shot(false);
            assert.equal(before.cells, count * 100);
            assert.equal(after.cells, 0);
            // Each picture was 100 cells; it is now an SVG and at most a few paths.
            assert.ok(before.elements - after.elements >= count * 80, before.elements + ' -> ' + after.elements);
            assert.equal(after.boxes.length, count);
            for (const [i, box] of after.boxes.entries()) {
              // Where cells and gaps are whole device pixels the two must match
              // pixel for pixel. Elsewhere HTML rounds each cell's box on its
              // own, which no single path can copy, so the ink has to match.
              const whole = [box.cell, box.gap].every(n => Math.abs(n * scale - Math.round(n * scale)) < 0.01);
              const ink = [0, 0, 0];
              let total = 0, off = 0, sum = 0;
              for (let y = Math.floor(box.y * scale); y < Math.ceil((box.y + box.height) * scale); y++) {
                for (let x = Math.floor(box.x * scale); x < Math.ceil((box.x + box.width) * scale); x++) {
                  const at = (y * after.width + x) * 4;
                  const diffs = [0, 1, 2].map(c => after.pixels[at + c] - before.pixels[at + c]);
                  diffs.forEach((diff, c) => ink[c] += diff);
                  const d = Math.max(...diffs.map(Math.abs));
                  total++; sum += d; if (d > 48) off++;
                }
              }
              assert.ok(total > 0);
              // The drawing stays in its box: a few pixels around it match too.
              let outside = 0;
              const [left, top] = [box.x, box.y].map(n => Math.floor(n * scale));
              const [right, bottom] = [box.x + box.width, box.y + box.height].map(n => Math.ceil(n * scale));
              for (let y = top - 4 * scale; y < bottom + 4 * scale; y++) {
                for (let x = left - 4 * scale; x < right + 4 * scale; x++) {
                  if (x >= left && x < right && y >= top && y < bottom) continue;
                  const at = (y * after.width + x) * 4;
                  if ([0, 1, 2].some(c => Math.abs(after.pixels[at + c] - before.pixels[at + c]) > 48)) outside++;
                }
              }
              const result = {place: i, scale, theme, battery: !!levels, whole, off: +(off / total).toFixed(4),
                mean: +(sum / total).toFixed(2), ink: +(Math.max(...ink.map(Math.abs)) / total).toFixed(2)};
              if (process.env.AVATAR_DIFF) console.log(JSON.stringify(result));
              if (outside || (whole ? result.off > 0 || result.mean > 3 : !(result.ink <= 10))) failures.push({...result, outside});
            }
          }
        }
        assert.deepEqual(failures, []);
        app.exit(0);
      }).catch(error => { console.error(error); app.exit(1); });
    `);
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 180000 });
    if (process.env.AVATAR_DIFF) console.log(result.output);
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5 });
  }
});
