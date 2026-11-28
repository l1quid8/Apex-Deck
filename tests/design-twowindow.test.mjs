// tests/design-twowindow.test.mjs
// Two real Electron windows over real IPC. The owner holds the sidebar and the
// real composer; the second window is detached. Picking Design from Add tool
// must dock a detached Design tab instead of stacking a second canvas, and a
// detached Artifacts list must open its design in the owner's one Design tab.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

const root = path.dirname(path.dirname(new URL(import.meta.url).pathname));

test('two windows: a detached list opens the owner design tab, and picking Design docks it', {
  timeout: 220000,
  skip: 'harness not mounting: under Vite html-proxy the fixture module throws "Target container is not a DOM element" before React mounts, so no window is driven yet. The behaviour itself is covered by design-popout.test.mjs and design-tab.test.mjs.',
}, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'design-twowindow-'));
  const html = fs.readFileSync(path.join(root, 'tests/fixtures/design-twowindow.html'), 'utf8');
  fs.copyFileSync(path.join(root, 'tests/fixtures/design-twowindow-preload.cjs'), path.join(temp, 'preload.cjs'));

  const server = await createServer({ cacheDir: path.join(temp, 'vite-cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'design-twowindow-test', configureServer(module) { module.middlewares.use('/__design_twowindow', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await module.transformIndexHtml('/__design_twowindow', html)); }); } }] });
  await server.listen();
  const url = String(server.resolvedUrls.local[0]).replace(/\/$/, '') + '/__design_twowindow';

  const main = path.join(temp, 'main.cjs');
  fs.writeFileSync(main, fs.readFileSync(path.join(root, 'tests/fixtures/design-twowindow-main.cjs'), 'utf8')
    .replace('__PAGE__', url)
    .replace('__PRELOAD__', path.join(temp, 'preload.cjs')));
  try {
    const result = await runElectronScenario(electron, main, temp, { timeoutMs: 200000 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  }
});
