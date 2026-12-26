import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

const page = `
import React from 'react';
import { createRoot } from 'react-dom/client';
import '/src/styles.css';
import '/src/assistant-workspace.css';
import { AssistantCreationDialog } from '/src/AssistantCreationDialog.tsx';
import { AssistantEditor } from '/src/AssistantEditor.tsx';
const agent = (id, display_name, tool, model) => ({ id, display_name, persona: '', backend: { kind: 'agent', tool, model }, effort: 'medium', access: 'ask' });
const profiles = [agent('a', 'Claude reviewer', 'claude_code', 'opus'), agent('b', 'Neon', 'codex', 'codex-large')];
const backend = {
  supports: () => false, sessionLoad: async () => ({ profiles }),
  detectAgents: async () => ['claude', 'codex'].map(key => ({ key, label: key, program: key, found: true })),
  agentModels: async (tool) => tool === 'codex' ? [{ id: 'codex-large', label: 'Codex Large', efforts: ['low', 'medium'] }] : [{ id: 'opus', label: 'Claude Opus, latest', efforts: ['low', 'medium', 'high'] }],
};
const e = React.createElement;
createRoot(document.getElementById('root')).render(e(AssistantCreationDialog, { onClose() {} }, e(AssistantEditor, { backend, profiles, hostId: 'pc', projects: [], machineName: 'PC', onCreate: async () => {} })));
`;

test('Add teammate shows each choice in full, on wide and narrow windows', { timeout: 120_000 }, async () => {
  const dir = await mkdtemp(path.join(os.tmpdir(), 'deck-add-teammate-'));
  const server = await createServer({
    configFile: false, cacheDir: path.join(dir, 'vite'), server: { host: '127.0.0.1', port: 0 }, logLevel: 'error',
    plugins: [{
      name: 'add-teammate-page',
      resolveId: (id) => id === '/add-teammate-page.js' ? id : undefined,
      load: (id) => id === '/add-teammate-page.js' ? page : undefined,
      configureServer: (s) => { s.middlewares.use('/add-teammate', async (_req, res) => { res.setHeader('content-type', 'text/html'); res.end(await s.transformIndexHtml('/add-teammate', '<div id="root"></div><script type="module" src="/add-teammate-page.js"></script>')); }); },
    }],
  });
  try {
    await server.listen();
    const main = path.join(dir, 'main.cjs');
    // A native select draws its chosen words inside its box and cuts off what doesn't fit; its arrow takes about 20px.
    const measure = `(async () => {
      for (let i = 0; i < 300 && !(document.querySelector('[aria-label="Assistant model"]')?.value); i++) await new Promise(r => setTimeout(r, 50));
      const pen = document.createElement('canvas').getContext('2d');
      return [...document.querySelectorAll('.assistant-create-model select')].map(s => {
        const c = getComputedStyle(s), words = s.selectedOptions[0]?.textContent ?? '';
        pen.font = c.font;
        return { name: s.getAttribute('aria-label'), words, needs: Math.ceil(pen.measureText(words).width), has: Math.floor(s.clientWidth - parseFloat(c.paddingLeft) - parseFloat(c.paddingRight) - 20) };
      });
    })()`;
    await writeFile(main, `
const { app, BrowserWindow } = require('electron');
app.whenReady().then(async () => {
  const win = new BrowserWindow({ width: 1200, height: 800, show: false, useContentSize: true, webPreferences: { backgroundThrottling: false } });
  try {
    await win.loadURL(${JSON.stringify(`http://127.0.0.1:${server.httpServer.address().port}/add-teammate`)});
    const out = {};
    for (const width of [1200, 420]) {
      win.setContentSize(width, 800);
      await new Promise(r => setTimeout(r, 300));
      out[width] = await win.webContents.executeJavaScript(${JSON.stringify(measure)});
      if (process.env.APPEARANCE_SHOTS) require('node:fs').writeFileSync(process.env.APPEARANCE_SHOTS + '/add-teammate-' + width + '.png', (await win.webContents.capturePage()).toPNG());
    }
    console.log('RESULT ' + JSON.stringify(out));
    app.exit(0);
  } catch (error) { console.error(error); app.exit(1); }
});`);
    const result = await runElectronScenario(electron, main, dir, { timeoutMs: 45000 });
    assert.equal(result.code, 0, result.output);
    const out = JSON.parse(result.output.split('RESULT ')[1].split('\n')[0]);
    for (const [width, selects] of Object.entries(out)) {
      assert.deepEqual(selects.map((s) => s.name), ['Assistant provider', 'Assistant model', 'Assistant reasoning'], width);
      assert.deepEqual(selects.filter((s) => s.needs > s.has), [], `cut off at ${width}px`);
    }
  } finally {
    await server.close();
    await rm(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
});
