import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { writeFileSync, mkdtempSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import electron from 'electron';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('isolated preload and capturePage crop the real transcript above the private composer at both zoom levels', { timeout: 30000 }, async () => {
  const temp = mkdtempSync(join(tmpdir(), 'deck-alfred-viewer-'));
  try {
    const main = join(temp, 'view.cjs');
    const preload = fileURLToPath(new URL('../desktop/preload.cjs', import.meta.url));
    writeFileSync(main, 'const preload = ' + JSON.stringify(preload) + ';\n(' + run.toString() + ')();');
    const result = await runElectronScenario(electron, main, temp, { attempts: 1, timeoutMs: 23000 });
    assert.equal(result.code, 0, result.output);
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
});

function run() {
  const { app, BrowserWindow, ipcMain } = require('electron');
  const assert = require('node:assert/strict');
  app.dock?.hide();
  app.commandLine.appendSwitch('disable-background-networking');
  app.whenReady().then(async () => {
    ipcMain.on('apex:smoke', event => { event.returnValue = false; });
    ipcMain.on('apex:tauriStorage', event => { event.returnValue = {}; });
    const win = new BrowserWindow({ width: 1080, height: 760, show: false, webPreferences: {
      preload, sandbox: true, contextIsolation: true, backgroundThrottling: false,
    } });
    const web = win.webContents;
    const html = [
      '<style>body{background:#f00;margin:0}.assistant-chat-transcript{height:1200px;margin:0 80px;background:#00ff00}',
      '[data-deck-viewer]{position:fixed;inset:110px 35px 0;overflow:auto}.assistant-thread-composer{position:fixed;bottom:0;left:0;right:0;height:140px;background:#f00}</style>',
      '<main class="assistant-workspace"><div id="panel" data-deck-viewer="one" data-deck-view="chat"><div class="assistant-chat-transcript"></div></div>',
      '<form class="assistant-thread-composer"><textarea>private draft</textarea></form></main>',
      '<script>panel.addEventListener("deck-viewer-tasks",()=>panel.dataset.deckView="tasks")</script>',
    ].join('');
    await web.loadURL('data:text/html;charset=utf-8,' + encodeURIComponent(html));
    let serial = 0;
    const probe = action => new Promise(resolve => {
      ipcMain.once('viewer:region', (event, token, region) => {
        assert.equal(event.sender, web);
        assert.equal(token, serial);
        resolve(region);
      });
      web.send('viewer:probe', ++serial, 'Sharing Alfred', action);
    });
    for (const zoom of [1, 1.25]) {
      web.setZoomFactor(zoom);
      await web.executeJavaScript('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(()=>r(true))))');
      const area = await probe();
      assert.equal(area?.owner, 'one');
      assert.equal(area.view, 'chat');
      assert.equal(area.rect.x, Math.ceil(115 * zoom));
      const image = await web.capturePage(area.rect, { stayHidden: true });
      assert.equal(win.isVisible(), false);
      assert.ok(!image.isEmpty());
      const pixels = image.toBitmap();
      for (let i = 0; i < pixels.length; i += 4) {
        if (pixels[i + 2] > 50 || pixels[i + 1] < 200) assert.fail('Private margin or draft included at zoom ' + zoom + ' at pixel ' + i / 4);
      }
    }
    await probe('scrollDown');
    assert.ok(await web.executeJavaScript('panel.scrollTop > 0'));
    assert.equal(await probe('tasks'), null);
    assert.equal((await probe()).view, 'chat');
    await web.executeJavaScript('panel.dataset.deckView="tasks"');
    assert.equal(await probe(), null);
    await web.executeJavaScript('panel.dataset.deckView="chat"');
    await web.executeJavaScript('document.body.appendChild(document.createElement("dialog")).showModal()');
    assert.equal(await probe(), null);
    await web.executeJavaScript('document.querySelector("dialog").close();panel.dataset.deckViewer="two"');
    assert.equal(await probe('chat'), null);
    web.send('viewer:stopped');
    assert.equal(await web.executeJavaScript('document.querySelector("button") === null'), true);
    win.destroy();
    app.exit(0);
  }).catch(error => { console.error(error); app.exit(1); });
}
