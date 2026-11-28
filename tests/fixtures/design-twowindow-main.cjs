const { app, BrowserWindow, ipcMain } = require("electron");

const PAGE = "__PAGE__";
const PRELOAD = "__PRELOAD__";
const wins = {};
const gone = {};
let win;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const run = (w, js) => w.webContents.executeJavaScript(js, true);

async function errorsOf(w) {
  try { return await run(w, "JSON.stringify(window.__errs || [])"); } catch (error) { return String(error); }
}
async function waitFor(w, js, label) {
  for (let i = 0; i < 160; i += 1) {
    if (await run(w, js)) return true;
    await sleep(250);
  }
  const dump = await run(w, "document.body.innerHTML.slice(0, 300)").catch(() => "");
  throw new Error("timeout: " + label + " | body: " + dump);
}

async function open(role) {
  const w = new BrowserWindow({ show: false, width: 1280, height: 900, webPreferences: { preload: PRELOAD, contextIsolation: true, nodeIntegration: false } });
  gone[role] = false;
  w.on("closed", () => { gone[role] = true; });
  wins[role] = w;
  await w.loadURL(role === "main" ? PAGE : PAGE + "?popout=" + role);
  return w;
}

ipcMain.on("popout-action", (_e, action) => { if (win && !win.isDestroyed()) win.webContents.send("popout-action", action); });
ipcMain.on("popout-close", (_e, role) => { const w = wins[role]; if (w && !w.isDestroyed()) w.destroy(); });
ipcMain.handle("popout-spawn", async (_e, role) => { await open(role); await sleep(1200); return true; });

const composerState = `JSON.stringify({
  draft: (document.querySelector('.composer textarea') || {}).value,
  tldr: (function () { var b = [].slice.call(document.querySelectorAll('button')).filter(function (x) { return x.getAttribute('aria-label') === 'TL;DR mode'; })[0]; return b ? b.getAttribute('aria-pressed') : null; })(),
  attachments: document.querySelectorAll('.attachments .attachment').length,
  title: (document.querySelector('.design-title') || {}).textContent,
  designs: window.fixture.panel.tabs.filter(function (t) { return t.kind === 'design'; }).length,
  popped: window.fixture.popped.length
})`;

app.whenReady().then(async () => {
  try {
    win = await open("main");
    await waitFor(win, "document.querySelector('.composer textarea') !== null", "composer");

    await run(win, "(() => { var ta = document.querySelector('.composer textarea'); var set = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value').set; set.call(ta, 'half-written note'); ta.dispatchEvent(new Event('input', { bubbles: true })); return ta.value; })()");
    await run(win, "[].slice.call(document.querySelectorAll('button')).filter(function (b) { return b.getAttribute('aria-label') === 'TL;DR mode'; })[0].click(); true");
    await waitFor(win, "[].slice.call(document.querySelectorAll('button')).some(function (b) { return b.getAttribute('aria-label') === 'TL;DR mode' && b.getAttribute('aria-pressed') === 'true'; })", "tldr");
    await run(win, "(() => { var dt = new DataTransfer(); dt.items.add(new File(['hello'], 'note.txt', { type: 'text/plain' })); document.querySelector('.composer').dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: dt })); return true; })()");
    await waitFor(win, "document.querySelectorAll('.attachments .attachment').length === 1", "attachment");

    // 1. Home is detached in its own window; Add tool -> Design must close that window.
    await run(win, "window.__popout.spawn('design')");
    await sleep(1500);
    await run(win, "document.querySelector('button[aria-label=\"Sidebar options\"]').click(); true");
    await waitFor(win, "[].slice.call(document.querySelectorAll('[role=menuitem]')).some(function (b) { return b.textContent.indexOf('Add tool') >= 0; })", "add tool");
    await run(win, "[].slice.call(document.querySelectorAll('[role=menuitem]')).filter(function (b) { return b.textContent.indexOf('Add tool') >= 0; })[0].click(); true");
    await waitFor(win, "[].slice.call(document.querySelectorAll('[role=menuitem]')).some(function (b) { return b.textContent.indexOf('Design') >= 0; })", "design item");
    await run(win, "[].slice.call(document.querySelectorAll('[role=menuitem]')).filter(function (b) { return b.textContent.indexOf('Design') >= 0; })[0].click(); true");
    await sleep(1800);
    const afterTool = JSON.parse(await run(win, composerState));
    const homeWindowClosed = gone.design === true;

    // 2. Detached Artifacts -> Phone in the main sidebar.
    await run(win, "window.__popout.spawn('artifacts')");
    await sleep(1500);
    const arts = wins.artifacts;
    await waitFor(arts, "[].slice.call(document.querySelectorAll('button')).some(function (b) { return b.textContent.indexOf('Phone') >= 0; })", "phone row");
    await run(arts, "[].slice.call(document.querySelectorAll('button')).filter(function (b) { return b.textContent.indexOf('Phone') >= 0; })[0].click(); true");
    await waitFor(win, "(document.querySelector('.design-title') || {}).textContent === 'Phone'", "phone from artifacts");
    const afterArtifacts = JSON.parse(await run(win, composerState));

    // 3. Detached conversation badge -> Phone again.
    await run(win, "window.__popout.spawn('chat')");
    await sleep(1500);
    const chat = wins.chat;
    await waitFor(chat, "document.querySelector('.design-chip') !== null", "chip");
    await run(chat, "document.querySelector('.design-chip').click(); true");
    await waitFor(win, "(document.querySelector('.design-title') || {}).textContent === 'Home'", "home from chat");
    const afterChat = JSON.parse(await run(win, composerState));

    console.log(JSON.stringify({ homeWindowClosed, afterTool, afterArtifacts, afterChat }));
    app.exit(0);
  } catch (error) {
    console.log("ERROR", String(error && error.message ? error.message : error));
    app.exit(1);
  }
});
