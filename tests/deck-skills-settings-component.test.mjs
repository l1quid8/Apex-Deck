import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

const html = '<html><meta name="viewport" content="width=device-width,initial-scale=1"><body><div id="root"></div><script type="module" src="/tests/fixtures/deck-skills/page.js"></script></body></html>';

// Set APEX_SKILL_SHOTS to a folder to keep a picture of each screen.
test('a person can create, test, save, change, import and delete a skill at desktop and phone widths', { timeout: 180000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'deck-skills-'));
  const server = await createServer({ cacheDir: path.join(temp, 'cache'), server: { port: 0 }, logLevel: 'error', plugins: [{ name: 'deck-skills-fixture', configureServer(server) { server.middlewares.use('/__deck_skills', async (_req, res) => { res.setHeader('Content-Type', 'text/html'); res.end(await server.transformIndexHtml('/__deck_skills', html)); }); } }] });
  try {
    await server.listen();
    const main = fileURLToPath(new URL('./fixtures/deck-skills/main.cjs', import.meta.url));
    const result = await runElectronScenario(electron, main, temp, { env: { ...process.env, SKILLS_URL: `http://localhost:${server.httpServer.address().port}/__deck_skills` } });
    assert.equal(result.code, 0, result.output);
  } finally { await server.close(); }
});
