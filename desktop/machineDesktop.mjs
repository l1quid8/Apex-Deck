import fs from 'node:fs';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import { grantFolder } from './machineFiles.mjs';
import { createMachineService } from './machineService.mjs';
import { machineLink } from './machineLink.mjs';

export function machineStore(file, safeStorage) {
  const requireStorage = () => {
    if (!safeStorage.isEncryptionAvailable()) throw new Error('Unlock this computer to save the folder grant.');
  };
  return {
    load() {
      if (!fs.existsSync(file)) return null;
      requireStorage();
      const data = JSON.parse(safeStorage.decryptString(fs.readFileSync(file)));
      if (!data?.grantId || (!data.revoking && !data.folder?.identity)) throw new Error('The saved folder grant is unavailable.');
      return data;
    },
    save(grant) {
      if (!grant) { fs.rmSync(file, { force: true }); return; }
      requireStorage();
      const temporary = file + '.' + randomUUID();
      try {
        fs.writeFileSync(temporary, safeStorage.encryptString(JSON.stringify(grant)), { mode: 0o600, flag: 'wx', flush: true });
        fs.renameSync(temporary, file);
      } finally { fs.rmSync(temporary, { force: true }); }
    },
  };
}

export function installMachineService({ app, Menu, Tray, dialog, safeStorage, powerMonitor, handle, route, open, localId, selection, showWindow, onIdle }) {
  if (!['darwin', 'win32'].includes(process.platform)) return null;
  const file = path.join(app.getPath('userData'), 'alfred-folder.v2');
  let asleep = false, locked = false, inactive = false, tray, ready = false, error;
  const availability = () => {
    if (asleep) return 'asleep';
    if (locked || inactive || !['active', 'idle'].includes(powerMonitor.getSystemIdleState(60))) return 'locked';
    return 'ready';
  };
  const background = () => {};
  function show(active, state) {
    if (!active) {
      if (tray) {
        tray.destroy();
        tray = null;
        app.removeListener('window-all-closed', background);
        app.removeListener('activate', showWindow);
        app.removeListener('second-instance', showWindow);
        if (onIdle) queueMicrotask(onIdle);
      }
      return;
    }
    if (!tray) {
      tray = new Tray(icon);
      app.on('window-all-closed', background);
      app.on('activate', showWindow);
      app.on('second-instance', showWindow);
    }
    const sharing = state === 'reviewing';
    tray.setToolTip(sharing ? 'Alfred · Review TextEdit selection' : 'Alfred folder access · ' + state);
    tray.setContextMenu(Menu.buildFromTemplate([
      ...(sharing ? [{ label: 'Stop TextEdit sharing', click: () => service.stopSelection() }] : []),
      { label: 'Alfred folder access · ' + state, enabled: false },
      { label: 'Open Apex Deck', click: showWindow },
      { label: 'Stop folder access', click: () => {
        showWindow();
        try { service.stop(); }
        catch { void dialog.showErrorBox('Apex Deck', 'Check the folder permission in Alfred settings.'); }
      } },
      { label: 'Quit Apex Deck', click: () => app.quit() },
    ]));
  }
  let icon;
  const store = machineStore(file, safeStorage);
  const service = createMachineService({
    store, route, availability, localId, selection, changed: show,
    name: process.platform === 'darwin' ? 'Mac' : 'PC',
    connect: (host, signal) => machineLink({ open: handlers => open(host, handlers, signal), ownerId: host.daemonHostId, signal }),
  });
  async function prepare() {
    if (!app.hasSingleInstanceLock() && !app.requestSingleInstanceLock()) throw new Error('Another copy of Deck is handling folder access.');
    icon ??= (await app.getFileIcon(process.execPath, { size: 'small' })).resize({ width: 18, height: 18 });
    if (icon.isEmpty()) throw new Error('The folder service needs its system menu to run.');
  }
  function refresh() {
    if (!ready) return;
    try { service.power(); error = null; }
    catch { error = 'Unlock this computer to check its saved folder grant.'; }
  }
  const available = () => {
    if (error || !ready || availability() !== 'ready') throw new Error(error || 'Unlock this computer to change folder access.');
  };
  const unreadable = () => ready && error && !service.loaded() && availability() === 'ready' && safeStorage.isEncryptionAvailable();
  handle('machine:status', (_entry, ref) => {
    if (unreadable()) return { state: 'unreadable' };
    available();
    return service.status(ref);
  });
  handle('machine:start', async ({ win }, ref) => {
    available();
    if (!win.isFocused()) throw new Error('Open Deck on this computer to allow a folder.');
    await prepare();
    return service.start(ref, async ({ assistant, host, folder }) => {
      const selected = folder ?? (await dialog.showOpenDialog(win, {
        title: 'Choose a folder for ' + assistant, properties: ['openDirectory', 'dontAddToRecent'],
      })).filePaths[0];
      if (!selected || win.isDestroyed()) return null;
      available();
      const approved = await grantFolder(selected);
      const consent = await dialog.showMessageBox(win, {
        type: 'question', buttons: ['Cancel', 'Allow search and read'], defaultId: 0, cancelId: 0,
        message: 'Allow ' + assistant + ' on ' + host + ' to read this folder?',
        detail: approved.root + '\n\nOnly text, Markdown, CSV and TSV files directly inside this folder. Matching names and up to 4 KB of text per request can go to that host and its model. No changes or commands. Deck keeps running when you close its window. Lock, sleep or quit to pause. Stop from the system menu or Alfred settings.',
      });
      return !win.isDestroyed() && consent.response === 1 ? approved : null;
    });
  });
  handle('machine:stop', (_entry, ref) => { available(); if (!ref) throw new Error('Select the linked assistant.'); return service.stop(ref); });
  handle('machine:remove', async ({ win }, ref) => {
    if (!ref) throw new Error('Select the linked assistant.');
    if (unreadable() && win.isFocused()) {
      const response = await dialog.showMessageBox(win, {
        type: 'warning', buttons: ['Cancel', 'Forget folder access'], defaultId: 0, cancelId: 0,
        message: 'Forget the unreadable folder permission on this computer?',
        detail: 'This removes the saved permission and any unsent result. Your files stay here. Remove the old computer link in Alfred before choosing a new folder.',
      });
      if (response.response !== 1 || win.isDestroyed() || !unreadable()) throw new Error('The saved folder permission did not change.');
      store.save(null);
      refresh();
      return service.status(ref);
    }
    available();
    return service.stop(ref, true);
  });
  return {
    async boot() {
      if (fs.existsSync(file)) {
        try { await prepare(); }
        catch { error = 'Open the original copy of Deck to manage folder access.'; return; }
      }
      ready = true;
      for (const [event, change] of [
        ['lock-screen', () => { locked = true; }], ['unlock-screen', () => { locked = false; }],
        ['suspend', () => { asleep = true; }], ['resume', () => { asleep = false; }],
        ['user-did-resign-active', () => { inactive = true; }], ['user-did-become-active', () => { inactive = false; }],
      ]) powerMonitor.on(event, () => { change(); refresh(); });
      refresh();
    },
    background: () => !!tray && service.active(),
    prepareRemoval(id) {
      if ((!service.loaded() && error) || (fs.existsSync(file) && (!service.loaded() || !safeStorage.isEncryptionAvailable()))) {
        throw new Error('Check the saved folder grant in Alfred before removing this server.');
      }
      return service.prepareRemoval(id);
    },
    shutdown: () => { ready = false; service.shutdown(); },
  };
}
