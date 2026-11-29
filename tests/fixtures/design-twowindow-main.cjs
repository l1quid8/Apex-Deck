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
  for (let i = 0; i < 100; i += 1) {
    if (await run(w, js)) return true;
    await sleep(250);
  }
  const dump = await run(w, "document.body.innerText.slice(-1100) + JSON.stringify(window.__errs)").catch(() => "");
  throw new Error("timeout: " + label + " | body: " + dump);
}

async function open(role) {
  const w = new BrowserWindow({ show: false, width: 1280, height: 900, webPreferences: { preload: PRELOAD, contextIsolation: true, nodeIntegration: false } });
  gone[role] = false;
  w.on("closed", () => { gone[role] = true; if (role !== "main" && win && !win.isDestroyed()) win.webContents.send("popout:closed", role); });
  wins[role] = w;
  await w.loadURL(role === "main" ? PAGE : PAGE + "?popout=" + role);
  return w;
}

// The test main process owns native windows. Production desktop/preload.cjs
// exposes the same invoke/events that the real App and PopoutApp consume.
const snapshots = new Map();
ipcMain.on("apex:smoke", event => { event.returnValue = false; });
ipcMain.on("apex:tauriStorage", event => { event.returnValue = {}; });
ipcMain.handle("voice:status", () => ({ installed: false, running: false }));
ipcMain.handle("popout:restore", (_event, available) => [
  {kind:"tab",id:"design"}, {kind:"tab",id:"artifacts"}, {kind:"pane",id:"two"}
].filter(item => available[item.kind === "tab" ? "tabs" : "panes"].includes(item.id)));
ipcMain.handle("popout:open", async (_event, snapshot) => {
  const token = snapshot.kind === "pane" ? "chat" : snapshot.tabKind;
  snapshots.set(token, snapshot);
  await open(token);
  return {token};
});
ipcMain.handle("popout:snapshot", (_event, token) => snapshots.get(token));
ipcMain.handle("popout:action", (event, token, action) => {
  if (wins[token]?.webContents !== event.sender) throw new Error("Wrong source window");
  win.webContents.send("popout:action", token, action);
});
ipcMain.handle("popout:update", (_event, token, patch) => {
  if (wins[token] && !wins[token].isDestroyed()) wins[token].webContents.send("popout:update", patch);
});
ipcMain.handle("popout:close", (_event, token) => wins[token]?.close());

const composerState = `JSON.stringify({
  draft: (document.querySelector('.composer textarea') || {}).value,
  tldr: (function () { var b = [].slice.call(document.querySelectorAll('button')).filter(function (x) { return x.getAttribute('aria-label') === 'TL;DR mode'; })[0]; return b ? b.getAttribute('aria-pressed') : null; })(),
  attachments: Array.from(document.querySelectorAll('.attachments .attachment'), file => file.title),
  title: (document.querySelector('.design-title') || {}).textContent,
  designs: document.querySelectorAll('#right-tab-design').length,
  activeDesign: document.querySelector('#right-tab-design')?.getAttribute('aria-selected')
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
    for (let i = 0; i < 150 && !wins.chat; i++) await sleep(200);
    if (!wins.design || !wins.artifacts || !wins.chat) throw new Error("App did not restore the native windows: " + Object.keys(wins));
    await waitFor(wins.design, "document.querySelector('.design-title')?.textContent === 'Home'", "detached Home");
    await waitFor(win, "!document.querySelector('#right-tab-design')", "Home taken out of the sidebar");
    await run(win, "document.querySelector('button[aria-label=\"Sidebar options\"]').click(); true");
    await waitFor(win, "[].slice.call(document.querySelectorAll('[role=menuitem]')).some(function (b) { return b.textContent.indexOf('Add tool') >= 0; })", "add tool");
    await run(win, "[].slice.call(document.querySelectorAll('[role=menuitem]')).filter(function (b) { return b.textContent.indexOf('Add tool') >= 0; })[0].click(); true");
    await waitFor(win, "[].slice.call(document.querySelectorAll('[role=menuitem]')).some(function (b) { return b.textContent.indexOf('Design') >= 0; })", "design item");
    await run(win, "[].slice.call(document.querySelectorAll('[role=menuitem]')).filter(function (b) { return b.textContent.indexOf('Design') >= 0; })[0].click(); true");
    await waitFor(win, "document.querySelector('.design-title')?.textContent === 'Home'", "Home docked");
    const afterTool = JSON.parse(await run(win, composerState));
    for (let i = 0; i < 30 && !gone.design; i++) await sleep(100);
    const homeWindowClosed = gone.design === true;

    // 2. Detached Artifacts -> Phone in the main sidebar.
    const arts = wins.artifacts;
    await waitFor(arts, "document.querySelector('.artifacts-title')", "artifact list selector");
    await run(arts, "document.querySelector('.artifacts-title').click()");
    await waitFor(arts, "[].slice.call(document.querySelectorAll('button')).some(function (b) { return b.textContent.indexOf('Phone') >= 0; })", "phone row");
    await run(arts, "[].slice.call(document.querySelectorAll('button')).filter(function (b) { return b.textContent.indexOf('Phone') >= 0; })[0].click(); true");
    await waitFor(win, "(document.querySelector('.design-title') || {}).textContent === 'Phone'", "phone from artifacts");
    const afterArtifacts = JSON.parse(await run(win, composerState));

    // 3. The detached conversation badge reverses Phone back to Home.
    const chat = wins.chat;
    await waitFor(chat, "document.querySelector('.design-chip') !== null", "chip");
    await run(chat, "document.querySelector('.design-chip').click(); true");
    await waitFor(win, "(document.querySelector('.design-title') || {}).textContent === 'Home'", "home from chat");
    await waitFor(win, "document.querySelector('.design-board-frame')", "Home artboard loaded");
    await waitFor(win, 'document.querySelector(".design-path [title]")?.title === "/test/original-worktree"', "historical worktree pinned");
    const afterChat = JSON.parse(await run(win, composerState));
    if (process.env.APEX_DESIGN_WINDOW_SCREENSHOT) {
      await sleep(400);
      const shot = await win.webContents.capturePage(undefined, {stayHidden: true, stayAwake: true});
      require("node:fs").writeFileSync(process.env.APEX_DESIGN_WINDOW_SCREENSHOT, shot.toPNG());
    }

    for (const [role, window] of Object.entries(wins)) {
      if (!window.isDestroyed() && await errorsOf(window) !== "[]") throw new Error(role + " renderer errors: " + await errorsOf(window));
    }
    console.log(JSON.stringify({ homeWindowClosed, afterTool, afterArtifacts, afterChat }));
    app.exit(0);
  } catch (error) {
    for (const [role,w] of Object.entries(wins)) if (!w.isDestroyed()) console.log(role, await errorsOf(w));
    console.log("ERROR", String(error && error.message ? error.message : error));
    app.exit(1);
  }
});
