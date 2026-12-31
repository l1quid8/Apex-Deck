import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// Measure the real component with the size overrides used in both renderers.
// Checking the shell alone misses a collapsed grid or a clipped photo preview.
const html = `<!doctype html><body><main style="display:flex;align-items:center;gap:16px;padding:24px">
  <div class="ph-by" data-size="sm"></div>
  <div class="ph-chat-stack" data-size="sm"></div>
  <div class="ph-tabs" data-size="sm"></div>
  <div class="queued-inline"><span class="q-for" data-size="sm"></span></div>
  <div class="composer-bots" data-chip-style="tiles" data-size="sm"></div>
  <div class="assistant-float-avatar" data-size="sm"></div>
  <div class="al-identity-photo" data-size="lg"></div>
  <div class="ph-app" style="display:contents"><div class="al-identity-photo" data-size="lg"></div></div>
  <div class="al-photo-preview" data-size="lg"></div>
  <div data-size="lg"></div>
  <div id="meter"></div>
</main><script type="module">
  import React from 'react';
  import { createRoot } from 'react-dom/client';
  import { flushSync } from 'react-dom';
  import { Avatar } from '/src/Avatar.tsx';
  import '/src/styles.css';
  import '/src/assistant-float.css';
  import '/src/bot-chip-styles.css';
  import '/src/alfred/parts/Identity.css';
  import '/src/alfred/parts/Photo.css';
  import '/src/phone/phone.css';
  const face = { seed: 'wiseup', color: '#2dd4bf' };
  for (const host of document.querySelectorAll('[data-size]')) {
    const avatar = createRoot(host);
    flushSync(() => avatar.render(React.createElement(Avatar, { ...face, size: host.dataset.size })));
  }
  const root = createRoot(document.getElementById('meter'));
  window.draw = (context, plan) => flushSync(() => root.render(React.createElement(Avatar, {
    ...face, working: true, levels: {context: 0.05, plan: 0.8}, refills: {context, plan},
  })));
  window.draw(0, 0);
</script></body>`;

function measure() {
  return [...document.querySelectorAll('.identicon')].map(icon => {
    const box = icon.getBoundingClientRect();
    const radius = parseFloat(getComputedStyle(icon).borderTopLeftRadius);
    const corner = radius * (1 - Math.SQRT1_2);
    const pixels = [...icon.querySelectorAll('i')].map(i => i.getBoundingClientRect());
    return {
      host: icon.parentElement.className || icon.className,
      count: pixels.length,
      cols: new Set(pixels.map(p => p.left)).size,
      rows: new Set(pixels.map(p => p.top)).size,
      inside: pixels.every(p => p.width >= 1 && p.height >= 1 && p.left >= box.left + corner &&
        p.right <= box.right - corner && p.top >= box.top + corner && p.bottom <= box.bottom - corner),
    };
  });
}

test('ten rows and columns fit desktop and phone avatars, with bottom-up refill and reduced motion', async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'avatar-layout-'));
  const server = await createServer({
    cacheDir: path.join(temp, 'cache'), logLevel: 'error', server: { port: 0 },
    plugins: [{ name: 'avatar-layout', configureServer(vite) {
      vite.middlewares.use('/__avatars', async (_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(await vite.transformIndexHtml('/__avatars', html));
      });
    } }],
  });
  try {
    await server.listen();
    const main = path.join(temp, 'main.cjs');
    fs.writeFileSync(main, `
      const {app, BrowserWindow} = require('electron');
      const assert = require('node:assert/strict');
      app.whenReady().then(async () => {
        const win = new BrowserWindow({show:false, width:800, height:240, webPreferences:{backgroundThrottling:false}});
        const run = code => win.webContents.executeJavaScript(code);
        const frame = () => run('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__avatars');
        await frame();
        const results = await run(${JSON.stringify('(' + measure + ')()')});
        assert.equal(results.length, 11);
        for (const r of results) assert.deepEqual([r.count,r.cols,r.rows,r.inside], [100,10,10,true], JSON.stringify(r));
        assert.equal(await run('document.querySelector(".identicon-low").textContent'), 'low');
        assert.equal(await run('document.querySelectorAll(".refill").length'), 0);
        assert.equal(await run('getComputedStyle(document.querySelector("#meter i.on")).animationName'), 'identicon-shimmer');
        await run('draw(1,0)');
        await frame();
        const pixels = await run('[...document.querySelectorAll("#meter i")].map(p=>[p.className,p.style.animationDelay])');
        for (const [i, [cls, delay]] of pixels.entries()) {
          const shouldRefill = cls.includes('on') && i % 10 < 6;
          assert.equal(cls.includes('refill'), shouldRefill, 'cell ' + i);
          if (shouldRefill) assert.equal(delay, (9 - Math.floor(i/10)) * 62 + 'ms');
        }
        // Repeating a refill replaces its timer. Switching sides must leave
        // the other side alone while restarting the two shared columns.
        await run('window.left = document.querySelector("#meter i.refill"); draw(2,0)');
        await frame();
        assert.ok(await run('!window.left.isConnected'));
        await run('window.left = document.querySelector("#meter i.refill"); window.mid = document.querySelector("#meter i.refill:nth-child(10n+5)"); draw(2,1)');
        await frame();
        assert.ok(await run('window.left.isConnected && !window.mid.isConnected'));
        win.webContents.debugger.attach();
        await win.webContents.debugger.sendCommand('Emulation.setEmulatedMedia', {features:[{name:'prefers-reduced-motion',value:'reduce'}]});
        await run('draw(3,2)');
        await frame();
        assert.equal(await run('document.querySelector("#meter").getAnimations({subtree:true}).length'), 0);
        assert.equal(await run('document.querySelectorAll(".refill").length'), 0);
        app.exit(0);
      }).catch(error => { console.error(error); app.exit(1); });
    `);
    const result = await runElectronScenario(electron, main, temp);
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5 });
  }
});
