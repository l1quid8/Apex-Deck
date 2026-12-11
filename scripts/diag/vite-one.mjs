// DIAGNOSTIC (temporary): one cold Vite dev server, as the Electron tests start
// it, asked for the page and its main modules the way a browser would.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createServer } from 'vite';

const t0 = Date.now();
const say = (m) => console.log(`[one +${((Date.now() - t0) / 1000).toFixed(1)}s] ${m}`);
const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'vite-stress-'));
const html = `<div id="root"></div><script type="module">import React from 'react'; import {createRoot} from 'react-dom/client'; window.R = React; window.C = createRoot;</script>`;
const server = await createServer({ root: path.resolve(import.meta.dirname, '../..'),
  cacheDir: path.join(temp, 'cache'), server: { port: 0 }, logLevel: 'error',
  plugins: [{ name: 'stress-html', configureServer(s) { s.middlewares.use('/__stress', async (_q, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await s.transformIndexHtml('/__stress', html)); }); } }],
});
await server.listen();
const base = `http://127.0.0.1:${server.httpServer.address().port}`;
say('listening ' + base);
let active = 0; const queue = [];
const slot = async () => { if (active >= 6) await new Promise((r) => queue.push(r)); active++; };
const free = () => { active--; queue.shift()?.(); };
const get = async (url) => { await slot(); try { return await fetchOne(url); } finally { free(); } };
const fetchOne = async (url) => { const r = await fetch(base + url, { headers: { accept: url.endsWith('/') || url.startsWith('/__') ? 'text/html' : '*/*', 'sec-fetch-dest': url.endsWith('/') || url.startsWith('/__') ? 'document' : 'script' } }); const body = await r.text(); if (r.status !== 200) say(`${r.status} ${url}`); return body; };
const which = process.argv[2] ?? 'index';
// Crawl the whole module graph, as many requests in flight as the browser would.
const seen = new Set();
const imports = (code) => [...code.matchAll(/(?:from|import)\s*\(?\s*"([^"]+)"/g)].map((m) => m[1]).filter((u) => u.startsWith('/'));
async function crawl(url) {
  if (seen.has(url)) return;
  seen.add(url);
  const code = await get(url);
  await Promise.all(imports(code).map(crawl));
}
if (which === 'electron') {
  // The tests' own path: Electron opens the app at localhost and waits for it to draw.
  const { runElectronScenario } = await import('../../tests/helpers/electron-test.mjs');
  const { createRequire } = await import('node:module');
  const electron = createRequire(import.meta.url)('electron');
  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, `
    const {app,BrowserWindow}=require('electron');
    app.whenReady().then(async()=>{
      const win=new BrowserWindow({show:false,width:1164,height:655,webPreferences:{contextIsolation:true,sandbox:true,backgroundThrottling:false}});
      await win.loadURL('http://localhost:${server.httpServer.address().port}/');
      for(let i=0;i<1500;i++){ if(await win.webContents.executeJavaScript(${JSON.stringify(process.env.DIAG_LAX ? 'document.readyState==="complete"' : "!!document.querySelector('.rail')")})) { console.log('drawn'); app.exit(0); return; } await new Promise(r=>setTimeout(r,20)); }
      console.log('never drew'); app.exit(1);
    });`);
  const { code, output } = await runElectronScenario(electron, main, temp, { timeoutMs: 120000, attempts: 1 });
  say(`electron exited ${code}`);
  if (code !== 0) { console.log(output); process.exit(1); }
} else {
const page = await get(which === 'index' ? '/' : '/__stress');
const scripts = [...page.matchAll(/src="([^"]+)"/g)].map((m) => m[1].replace(/&amp;/g, '&'));
await Promise.all(scripts.map(crawl));
say(`crawled ${seen.size} modules`);
}
await server.close();
fs.rmSync(temp, { recursive: true, force: true });
say('done');
