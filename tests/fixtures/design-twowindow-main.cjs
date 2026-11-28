const { app, BrowserWindow, ipcMain } = require('electron');

const page = '__PAGE__';
const preload = '__PRELOAD__';
let win = null;
let pop = null;
let closed = 0;
const opts = { width: 1280, height: 860, show: false, webPreferences: { preload, contextIsolation: true } };

function spawnPop() {
  pop = new BrowserWindow({ ...opts, width: 620, height: 760 });
  void pop.loadURL(page + '?popout=1');
}

ipcMain.on('popout-action', (_e, action) => { if (win) win.webContents.send('popout-action', action); });
ipcMain.on('popout-close', () => { closed += 1; if (pop) { pop.destroy(); pop = null; } });

app.whenReady().then(async () => {
  win = new BrowserWindow(opts);
  win.webContents.on('console-message', (_e, _l, message) => console.log('PAGE', message));
  console.log('stage: load main');
  await win.loadURL(page).catch((error) => { console.error('load failed', String(error)); app.exit(1); });
  console.log('stage: main loaded');
  await new Promise((r) => setTimeout(r, 2500));
  console.log('body:', String(await win.webContents.executeJavaScript('document.body.innerHTML.slice(0, 400)')).slice(0, 400));
  spawnPop();
  await new Promise((r) => setTimeout(r, 2500));

  const run = (js) => win.webContents.executeJavaScript(js, true);
  const runPop = (js) => pop.webContents.executeJavaScript(js, true);
  const waitFor = async (proc, js, ms) => {
    const started = Date.now();
    while (Date.now() - started < (ms || 25000)) {
      try { if (await proc(js)) return true; } catch { /* not yet */ }
      await new Promise((r) => setTimeout(r, 120));
    }
    throw new Error('timed out waiting for: ' + js);
  };
  const must = (ok, why, extra) => { if (!ok) throw new Error(why + (extra === undefined ? '' : ' :: ' + JSON.stringify(extra))); };

  try {
    await waitFor(run, `document.querySelector('.composer textarea') !== null`);
    await run(`(() => { const ta = document.querySelector('.composer textarea');
      const set = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value').set;
      set.call(ta, 'half-written note'); ta.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`);

    const tldrClick = `[...document.querySelectorAll('button')].find(b => b.getAttribute('aria-label') === 'TL;DR mode').click(); true`;
    await waitFor(run, `[...document.querySelectorAll('button')].some(b => b.getAttribute('aria-label') === 'TL;DR mode')`);
    await run(tldrClick);

    await run(`(() => { const root = document.querySelector('.composer'); const dt = new DataTransfer();
      dt.items.add(new File(['hello'], 'note.txt', { type: 'text/plain' }));
      root.dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: dt })); return true; })()`);
    await waitFor(run, `document.querySelectorAll('.attachments .attachment').length === 1`);

    // Scenario one: Design is detached in its own window; the tool picker must dock it, not stack a second canvas.
    await run(`window.__closed = []; true`);
    await run(`document.querySelector('button[aria-label="Sidebar options"]').click(); true`);
    await waitFor(run, `[...document.querySelectorAll('.right-panel-menu [role=menuitem]')].some(b => b.textContent.trim().startsWith('Add tool'))`);
    await run(`[...document.querySelectorAll('.right-panel-menu [role=menuitem]')].find(b => b.textContent.trim().startsWith('Add tool')).click(); true`);
    await waitFor(run, `[...document.querySelectorAll('.right-panel-menu [role=menuitem].indent')].some(b => b.textContent.trim() === 'Design')`);
    await run(`[...document.querySelectorAll('.right-panel-menu [role=menuitem].indent')].find(b => b.textContent.trim() === 'Design').click(); true`);
    await waitFor(run, `document.querySelector('.design-panel .design-title') !== null`);

    const docked = await run(`({ closed: window.__closed, popped: window.fixture.popped.length,
      title: document.querySelector('.design-panel .design-title').textContent,
      designs: window.fixture.panel.tabs.filter(t => t.kind === 'design').length })`);
    must(JSON.stringify(docked.closed) === JSON.stringify(['tok-home']), 'picking Design must close the detached window', docked);
    must(docked.popped === 0, 'the detached record must leave the pop-out list', docked);
    must(docked.title === 'Home', 'the sidebar must show the design that was detached', docked);
    must(docked.designs === 1, 'there must be exactly one Design tab', docked);
    must(closed === 1, 'the detached window must really close', { closed });

    // Scenario two: a detached Artifacts list opens Phone in the sidebar, in the same tab.
    spawnPop();
    await new Promise((r) => setTimeout(r, 2500));
    await waitFor(runPop, `[...document.querySelectorAll('button')].some(b => b.textContent.trim().startsWith('Phone'))`);
    await runPop(`[...document.querySelectorAll('button')].find(b => b.textContent.trim().startsWith('Phone')).click(); true`);
    await waitFor(run, `document.querySelector('.design-panel .design-title')?.textContent === 'Phone'`);

    const after = await run(`({ title: document.querySelector('.design-panel .design-title').textContent,
      designs: window.fixture.panel.tabs.filter(t => t.kind === 'design').length,
      draft: document.querySelector('.composer textarea').value,
      tldr: [...document.querySelectorAll('button')].find(b => b.getAttribute('aria-label') === 'TL;DR mode').getAttribute('aria-pressed'),
      files: document.querySelectorAll('.attachments .attachment').length })`);
    must(after.title === 'Phone', 'the detached list must open the design in the sidebar', after);
    must(after.designs === 1, 'there must still be one Design tab', after);
    must(after.draft === 'half-written note', 'the draft must survive both opens', after);
    must(after.tldr === 'true', 'TL;DR must stay on', after);
    must(after.files === 1, 'the attachment must survive both opens', after);

    console.log('ok');
    app.exit(0);
  } catch (error) {
    console.error(String((error && error.stack) || error));
    app.exit(1);
  }
});
