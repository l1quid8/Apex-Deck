// The bridge between the Deck window and Electron's main process. The window
// runs sandboxed with no Node; this is all it gets. Docked browser pages get
// no preload at all.

const { contextBridge, ipcRenderer, webFrame, webUtils } = require('electron');

// Only the isolated preload can attach a click to IPC. The reply card reads
// fresh host state before sending, so keep the click across those reads.
const generations = new Map();
let gitClick;
if (process.platform === 'darwin') {
  window.addEventListener('blur', () => { gitClick = undefined; });
  window.addEventListener('click', event => {
    gitClick = undefined;
    if (!event.isTrusted || !document.hasFocus()) return;
    const button = event.target?.closest?.('button[data-deck-git]:enabled');
    if (!button) return;
    const key = button.dataset.deckGit;
    let host;
    try { [host] = JSON.parse(key); } catch { return; }
    const gen = generations.get(host);
    if (gen !== undefined) gitClick = { key, gen, until: performance.now() + 5000 };
  }, true);
}
function takeGitClick(host, gen, line) {
  if (!gitClick) return false;
  let frame;
  try { frame = JSON.parse(line); } catch { return false; }
  if (frame?.cmd !== 'room_thread_git_action') return false;
  const click = gitClick;
  gitClick = undefined;
  const action = frame.args?.action;
  const expected = action?.expected;
  const head = expected?.checkout?.head ?? expected?.head;
  return click.gen === gen && generations.get(host) === gen && performance.now() <= click.until &&
    document.hasFocus() && !!head && click.key === JSON.stringify([host, frame.args.id, action.kind, head, expected.pr]);
}

let sharing;
const takeoverEvents = ['pointerdown', 'wheel', 'keydown', 'visibilitychange'];
function clearSharing() {
  if (!sharing) return;
  for (const name of takeoverEvents) window.removeEventListener(name, takeOver, true);
  sharing.button.remove();
  sharing = null;
}
function takeOver(event) {
  if (!event.isTrusted || !sharing) return;
  ipcRenderer.send('viewer:stop');
  clearSharing();
}
function visibleRegion(label, action) {
  const panels = document.querySelectorAll('.assistant-workspace [data-deck-viewer]');
  if (document.hidden || panels.length !== 1) return null;
  for (const modal of document.querySelectorAll('dialog[open], [aria-modal=true], [role=dialog], [role=menu], [role=listbox], input[type=password], .toasts .toast')) {
    if (modal.getClientRects().length) return null;
  }
  const panel = panels[0];
  if (panel.dataset.deckView !== 'chat') return null;
  const owner = panel.dataset.deckViewer;
  if (!sharing) {
    if (action) return null;
    const button = document.createElement('button');
    button.type = 'button';
    button.style.cssText = 'position:fixed;top:38px;left:50%;transform:translateX(-50%);z-index:2147483647;padding:8px 16px;border-radius:12px;background:#95192c;color:white;font-size:14px;font-weight:600;max-width:95vw;-webkit-app-region:no-drag';
    button.addEventListener('click', takeOver);
    document.body.append(button);
    for (const name of takeoverEvents) window.addEventListener(name, takeOver, true);
    sharing = { panel, owner, button };
  }
  if (sharing.panel !== panel || sharing.owner !== owner || !sharing.button.isConnected) return null;
  sharing.button.textContent = label + ' · Stop sharing';
  const banner = sharing.button.getBoundingClientRect();
  if (banner.height < 20 || document.elementFromPoint(banner.left + banner.width / 2, banner.top + banner.height / 2) !== sharing.button) return null;
  const bounds = panel.getBoundingClientRect();
  const transcript = panel.querySelector('.assistant-chat-transcript')?.getBoundingClientRect();
  const composer = panel.parentElement.querySelector('.assistant-thread-composer:not([hidden])')?.getBoundingClientRect();
  if (!transcript || !composer || !composer.height) return null;
  const left = Math.max(bounds.left, transcript.left, 0);
  const top = Math.max(bounds.top, banner.bottom + 4, 0);
  const right = Math.min(bounds.right, transcript.right, window.innerWidth);
  const bottom = Math.min(bounds.bottom, composer.top, window.innerHeight);
  if (right <= left || bottom <= top) return null;
  for (const x of [left + 1, (left + right) / 2, right - 1]) {
    for (const y of [top + 1, (top + bottom) / 2, bottom - 1]) {
      if (!panel.contains(document.elementFromPoint(x, y))) return null;
    }
  }
  if (action === 'scrollUp' || action === 'scrollDown') {
    panel.scrollBy({ top: (bottom - top) * (action === 'scrollUp' ? -0.7 : 0.7), behavior: 'instant' });
  } else if (action === 'chat') {
    panel.dispatchEvent(new Event('deck-viewer-' + action));
  } else if (action) return null;
  const scale = webFrame.getZoomFactor();
  const x = Math.ceil(left * scale), y = Math.ceil(top * scale);
  return { owner, view: panel.dataset.deckView, rect: { x, y, width: Math.floor(right * scale) - x, height: Math.floor(bottom * scale) - y } };
}
ipcRenderer.on('viewer:probe', (_event, token, label, action) => {
  ipcRenderer.send('viewer:region', token, visibleRegion(label, action));
});
ipcRenderer.on('viewer:stopped', clearSharing);

/** Listen on `channel` until the returned function is called. */
function subscribe(channel, cb) {
  const listener = (_event, ...args) => cb(...args);
  ipcRenderer.on(channel, listener);
  return () => ipcRenderer.removeListener(channel, listener);
}

// Files dropped from Finder: taken here, where their paths can be read, and
// handed to the window with where they landed. Anything else dropped (text,
// a picture dragged from a page) goes on to the page's own handlers. A drop
// never navigates the window.
const dropped = new Set();
// Kept in the isolated preload, never in the page. A path is readable only
// briefly after Electron identifies it as a real file in a window drop.
const recentDrops = new Map();
function pruneDrops() {
  const cutoff = Date.now() - 60_000;
  for (const [file, at] of recentDrops) if (at < cutoff) recentDrops.delete(file);
}
window.addEventListener('dragover', (event) => event.preventDefault(), true);
window.addEventListener('drop', (event) => {
  event.preventDefault();
  const paths = [...(event.dataTransfer?.files ?? [])].map((file) => webUtils.getPathForFile(file)).filter(Boolean);
  pruneDrops();
  for (const file of paths) recentDrops.set(file, Date.now());
  if (paths.length === 0 || dropped.size === 0) return;
  event.stopPropagation();
  // Each chat pane listens and takes the drops that land on it.
  dropped.forEach((cb) => cb(paths, event.clientX, event.clientY));
}, true);

// Once, before the page reads it: what the Tauri app (v0.4.0 and before)
// kept in its window's storage, such as installed mods. A key this app has
// already set keeps its value.
const TAURI_IMPORTED = 'apex-deck.tauri-storage-imported';
try {
  if (localStorage.getItem(TAURI_IMPORTED) === null) {
    for (const [key, value] of Object.entries(ipcRenderer.sendSync('apex:tauriStorage') ?? {})) {
      if (localStorage.getItem(key) === null) localStorage.setItem(key, value);
    }
    localStorage.setItem(TAURI_IMPORTED, new Date().toISOString());
  }
} catch {
  // Storage unavailable: the window starts without the old values.
}

contextBridge.exposeInMainWorld('apexDeck', {
  ...(process.platform === 'darwin' && process.isMainFrame ? {
    apexDriver: {
      available: () => ipcRenderer.invoke('apex-driver:available'),
      reveal: (...args) => args.length ? Promise.resolve(false) : ipcRenderer.invoke('apex-driver:reveal'),
    },
  } : {}),
  ...(['darwin', 'win32'].includes(process.platform) && process.isMainFrame ? {
    projects: {
      status: ref => ipcRenderer.invoke('projects:status', ref),
      choices: ref => ipcRenderer.invoke('projects:choices', ref),
      link: (ref, choice, options) => ipcRenderer.invoke('projects:link', ref, choice, options),
      review: (ref, id, expected) => ipcRenderer.invoke('projects:review', ref, id, expected),
      remove: (ref, id) => ipcRenderer.invoke('projects:remove', ref, id),
    },
  } : {}),
  clipboard: { writeText: (text) => ipcRenderer.invoke('clipboard:write', text) },
  voice: {
    status: () => ipcRenderer.invoke('voice:status'),
    install: () => ipcRenderer.invoke('voice:install'),
    cancelInstall: () => ipcRenderer.invoke('voice:cancelInstall'),
    start: () => ipcRenderer.invoke('voice:start'),
    warm: () => ipcRenderer.invoke('voice:warm'),
    stop: () => ipcRenderer.invoke('voice:stop'),
    onProgress: (cb) => subscribe('voice:progress', cb),
    onSuspend: (cb) => subscribe('voice:suspend', cb),
  },
  generatedUI: {
    capability: () => ipcRenderer.invoke('generated-ui:capability'),
    run: (request) => ipcRenderer.invoke('generated-ui:run', request),
    cached: (request) => ipcRenderer.invoke('generated-ui:cached', request),
    bounds: (runId, bounds) => ipcRenderer.send('generated-ui:bounds', runId, bounds),
    stop: (runId) => ipcRenderer.invoke('generated-ui:stop', runId),
    cancel: (requestId) => ipcRenderer.invoke('generated-ui:cancel', requestId),
    onEvent: (cb) => subscribe('generated-ui:event', cb),
  },
  updates: {
    status: () => ipcRenderer.invoke('updates:status'),
    check: () => ipcRenderer.invoke('updates:check'),
    later: () => ipcRenderer.invoke('updates:later'),
    dismissResult: () => ipcRenderer.invoke('updates:dismissResult'),
    restart: () => ipcRenderer.invoke('updates:restart'),
    unsavedEdit: (file) => ipcRenderer.invoke('updates:unsavedEdit', file),
    onChange: (cb) => subscribe('updates:changed', cb),
  },
  googleSignIn: (args) => ipcRenderer.invoke('google:signIn', args),
  machine: ['darwin', 'win32'].includes(process.platform) ? {
    status: ref => ipcRenderer.invoke('machine:status', ref),
    start: ref => ipcRenderer.invoke('machine:start', ref),
    stop: ref => ipcRenderer.invoke('machine:stop', ref),
    remove: ref => ipcRenderer.invoke('machine:remove', ref),
  } : undefined,
  daemon: {
    connect: async (hostId) => {
      generations.delete(hostId);
      const gen = await ipcRenderer.invoke('daemon:connect', hostId);
      generations.set(hostId, gen);
      return gen;
    },
    send: (hostId, gen, line) => ipcRenderer.send('daemon:send', hostId, gen, line, takeGitClick(hostId, gen, line)),
    close: (hostId, gen) => {
      if (generations.get(hostId) === gen) generations.delete(hostId);
      ipcRenderer.send('daemon:close', hostId, gen);
    },
    onLine: (cb) => subscribe('daemon:line', cb),
    onClose: (cb) => subscribe('daemon:close', cb),
  },
  connection: {
    current: () => ipcRenderer.invoke('connection:current'),
    list: () => ipcRenderer.invoke('connection:list'),
    add: (host) => ipcRenderer.invoke('connection:add', host),
    remove: (id) => ipcRenderer.invoke('connection:remove', id),
    references: (ids) => ipcRenderer.invoke('connection:references', ids),
    check: (fields) => ipcRenderer.invoke('connection:check', fields),
    update: (id, fields) => ipcRenderer.invoke('connection:update', id, fields),
    setup: {
      check: (fields) => ipcRenderer.invoke('connection:setupCheck', fields),
      trust: (ticket) => ipcRenderer.invoke('connection:setupTrust', ticket),
      finish: (ticket) => ipcRenderer.invoke('connection:setupFinish', ticket),
      cancel: () => ipcRenderer.invoke('connection:setupCancel'),
      pairStart: (link, options) => ipcRenderer.invoke('connection:pairStart', link, options),
      pairStatus: () => ipcRenderer.invoke('connection:pairStatus'),
      pairCancel: () => ipcRenderer.invoke('connection:pairCancel'),
    },
  },
  remote: {
    get: () => ipcRenderer.invoke('remote:get'),
    set: (on) => ipcRenderer.invoke('remote:set', on),
  },
  shell: {
    pickPath: (kind, title) => ipcRenderer.invoke('shell:pickPath', kind, title),
    saveFile: (name, contents) => ipcRenderer.invoke('shell:saveFile', name, contents),
    exportFile: (name, contents) => ipcRenderer.invoke('shell:exportFile', name, contents),
    exportDesign: (name, html, format, width, height) => ipcRenderer.invoke('shell:exportDesign', name, html, format, width, height),
    exportPdf: (name, html) => ipcRenderer.invoke('shell:exportPdf', name, html),
    openArtifact: (name, contents) => ipcRenderer.invoke('shell:openArtifact', name, contents),
    openExternal: (url) => ipcRenderer.invoke('shell:openExternal', url),
    openBankSignIn: (url) => ipcRenderer.invoke('finance:openBankSignIn', url),
    setBadge: (count) => ipcRenderer.invoke('shell:setBadge', count),
    attention: (critical) => ipcRenderer.invoke('shell:attention', critical),
    startupFolders: () => ipcRenderer.invoke('shell:startupFolders'),
    readLocalFile: (hostId, path) => ipcRenderer.invoke('shell:readLocalFile', hostId, path),
    snapshotDrop: async (path) => {
      pruneDrops();
      if (!recentDrops.has(path)) throw new Error('Only a file dropped on this window can be read.');
      return ipcRenderer.invoke('shell:snapshotDrop', path);
    },
    onFileDrop: (cb) => {
      dropped.add(cb);
      return () => { dropped.delete(cb); };
    },
    onQuitRequested: (cb) => subscribe('quit-requested', cb),
    quitHeard: (request) => ipcRenderer.invoke('shell:quitHeard', request),
    quitApp: () => ipcRenderer.invoke('shell:quitApp'),
    onMenu: (cb) => subscribe('menu', cb),
  },
  browser: {
    show: (pane, bounds, url) => ipcRenderer.invoke('browser:show', pane, bounds, url),
    bounds: (pane, bounds) => ipcRenderer.send('browser:bounds', pane, bounds),
    hide: (pane, snapshot) => ipcRenderer.invoke('browser:hide', pane, snapshot),
    navigate: (pane, url) => ipcRenderer.invoke('browser:navigate', pane, url),
    reload: (pane) => ipcRenderer.invoke('browser:reload', pane),
    back: (pane) => ipcRenderer.invoke('browser:back', pane),
    forward: (pane) => ipcRenderer.invoke('browser:forward', pane),
    close: (pane) => ipcRenderer.invoke('browser:close', pane),
    sitePermissions: () => ipcRenderer.invoke('browser:sitePermissions'),
    forgetSitePermission: (origin, kind) => ipcRenderer.invoke('browser:forgetSitePermission', origin, kind),
    onState: (cb) => subscribe('browser:state', cb),
    onShortcut: (cb) => subscribe('browser:shortcut', cb),
    zoom: () => webFrame.getZoomFactor(),
  },
  popout: {
    restore: (available) => ipcRenderer.invoke('popout:restore', available),
    open: (snapshot, bounds) => ipcRenderer.invoke('popout:open', snapshot, bounds),
    snapshot: (token) => ipcRenderer.invoke('popout:snapshot', token),
    close: (token) => ipcRenderer.invoke('popout:close', token),
    assistantLayout: (token, presentation) => ipcRenderer.invoke('popout:assistant-layout', token, presentation),
    assistantVisibility: (token, visible) => ipcRenderer.invoke('popout:assistant-visibility', token, visible),
    moveAssistant: (token, delta) => ipcRenderer.invoke('popout:assistant-move', token, delta),
    alwaysOnTop: (token, on) => ipcRenderer.invoke('popout:always-on-top', token, on),
    update: (token, patch) => ipcRenderer.invoke('popout:update', token, patch),
    sendAction: (token, action) => ipcRenderer.invoke('popout:action', token, action),
    onUpdate: (cb) => subscribe('popout:update', cb),
    onAction: (cb) => subscribe('popout:action', cb),
    onClosed: (cb) => subscribe('popout:closed', cb),
  },
  smoke: ipcRenderer.sendSync('apex:smoke') === true,
});
