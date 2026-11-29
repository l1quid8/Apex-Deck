import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { fileURLToPath } from 'node:url';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('Electron renders complete artboard images and a single board-sized PDF', {
  skip: process.platform === 'linux' && !process.env.DISPLAY && !process.env.WAYLAND_DISPLAY,
  timeout: 100000,
}, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'deck-design-export-'));
  try {
    const scenario = new URL('./fixtures/design-export.electron.cjs', import.meta.url);
    const result = await runElectronScenario(electron, fileURLToPath(scenario), temp, { timeoutMs: 45000 });
    assert.equal(result.code, 0, result.output);
  } finally {
    fs.rmSync(temp, { recursive: true, force: true });
  }
});
