import test from 'node:test';
import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { createBankSignIn, isCompletionUrl, isPlaidSignInUrl, plainUserAgent, MAX_POPUPS } from '../desktop/bankSignIn.mjs';

test('only Plaid https pages may start the window', () => {
  assert.equal(isPlaidSignInUrl('https://hosted.plaid.com/link/abc'), true);
  assert.equal(isPlaidSignInUrl('https://plaid.com/x'), true);
  for (const bad of [
    'http://hosted.plaid.com/link/abc',
    'https://plaid.com.evil.example/x',
    'https://evilplaid.com/x',
    'https://user:pw@hosted.plaid.com/x',
    'javascript:alert(1)',
    'file:///etc/passwd',
    'apexdeck-bank://link-complete',
    '',
    null,
  ]) assert.equal(isPlaidSignInUrl(bad), false, String(bad));
});

test('the completion address matches with any query, nothing else', () => {
  assert.equal(isCompletionUrl('apexdeck-bank://link-complete'), true);
  assert.equal(isCompletionUrl('apexdeck-bank://link-complete?status=success&x=1'), true);
  assert.equal(isCompletionUrl('apexdeck-bank://link-complete/#frag'), true);
  assert.equal(isCompletionUrl('apexdeck-bank://other'), false);
  assert.equal(isCompletionUrl('apexdeck-bank://link-complete/extra'), false);
  assert.equal(isCompletionUrl('https://link-complete/'), false);
});

test('the user agent drops Electron and the app name', () => {
  const ua = 'Mozilla/5.0 (Macintosh) AppleWebKit/537.36 (KHTML, like Gecko) apex-deck/0.9.19 Chrome/140.0.0.0 Electron/44.5.1 Safari/537.36';
  assert.equal(plainUserAgent(ua), 'Mozilla/5.0 (Macintosh) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36');
  assert.equal(plainUserAgent('X Apex Deck/1.0 Chrome/1'), 'X Chrome/1');
});

function stubElectron() {
  const sessions = new Map();
  const windows = [];
  class Contents extends EventEmitter {
    setWindowOpenHandler(fn) { this.openHandler = fn; }
    // Emits like Electron: an event with preventDefault, then the url.
    navigate(kind, url, extra = {}) {
      let prevented = false;
      const event = { url, ...extra, preventDefault: () => { prevented = true; } };
      if (kind === 'will-frame-navigate') this.emit(kind, event);
      else this.emit(kind, event, url);
      return prevented;
    }
  }
  class BrowserWindow extends EventEmitter {
    constructor(options) {
      super();
      this.options = options;
      this.webContents = new Contents();
      this.destroyed = false;
      this.visible = false;
      this.loaded = null;
      windows.push(this);
    }
    isDestroyed() { return this.destroyed; }
    isVisible() { return this.visible; }
    show() { this.visible = true; }
    focus() { this.focused = true; }
    loadURL(url) { this.loaded = url; return Promise.resolve(); }
    close() { this.destroy(); }
    destroy() { if (this.destroyed) return; this.destroyed = true; this.emit('closed'); }
  }
  const session = {
    fromPartition(name) {
      const ses = new EventEmitter();
      Object.assign(ses, {
        name,
        cleared: 0,
        setPermissionRequestHandler(fn) { this.request = fn; },
        setPermissionCheckHandler(fn) { this.check = fn; },
        getUserAgent: () => 'Mozilla/5.0 Chrome/140 Electron/44.5.1',
        setUserAgent(ua) { this.ua = ua; },
        clearStorageData() { this.cleared++; return Promise.resolve(); },
        clearCache() { return Promise.resolve(); },
      });
      sessions.set(name, ses);
      return ses;
    },
  };
  return { electron: { BrowserWindow, session }, windows, sessions };
}

const URL_OK = 'https://hosted.plaid.com/link/lt-1';

test('the window is locked down and closes itself on completion', async () => {
  const stub = stubElectron();
  let n = 0;
  const signIn = createBankSignIn({ electron: stub.electron, randomId: () => `r${++n}` });
  const pending = signIn.open(URL_OK, null);
  const [win] = stub.windows;
  const ses = stub.sessions.get('bank-signin-r1');
  assert.ok(ses, 'in-memory partition (no persist: prefix)');
  assert.deepEqual(
    { ...win.options.webPreferences },
    { partition: 'bank-signin-r1', sandbox: true, contextIsolation: true, nodeIntegration: false, nodeIntegrationInSubFrames: false, webviewTag: false, spellcheck: false },
  );
  assert.equal(win.options.webPreferences.preload, undefined);
  assert.equal(win.loaded, URL_OK);
  assert.equal(ses.ua, 'Mozilla/5.0 Chrome/140');

  // Nothing is ever granted.
  let granted = null;
  ses.request(null, 'media', (ok) => { granted = ok; });
  assert.equal(granted, false);
  assert.equal(ses.check(), false);
  let downloadPrevented = false; let cancelled = false;
  ses.emit('will-download', { preventDefault: () => { downloadPrevented = true; } }, { cancel: () => { cancelled = true; } });
  assert.ok(downloadPrevented && cancelled);

  const c = win.webContents;
  assert.equal(c.navigate('will-navigate', 'https://bank.example/login'), false, 'banks over https are fine');
  assert.equal(c.navigate('will-navigate', 'http://bank.example/login'), true);
  assert.equal(c.navigate('will-navigate', 'file:///etc/passwd'), true);
  assert.equal(c.navigate('will-redirect', 'javascript:alert(1)'), true);
  assert.equal(c.navigate('will-frame-navigate', 'about:blank', { isMainFrame: false }), false);
  assert.equal(c.navigate('will-frame-navigate', 'data:text/html,hi', { isMainFrame: false }), true);
  let webviewBlocked = false;
  c.emit('will-attach-webview', { preventDefault: () => { webviewBlocked = true; } });
  assert.ok(webviewBlocked);

  // Plaid redirects to the completion address: stopped, window closed, completed.
  assert.equal(c.navigate('will-redirect', 'apexdeck-bank://link-complete?status=exit'), true);
  // Teardown waits until Electron's hook has returned.
  assert.equal(win.isDestroyed(), false, 'not closed inside the navigation hook');
  // A second completion event before teardown is ignored.
  assert.equal(c.navigate('will-navigate', 'apexdeck-bank://LINK-COMPLETE'), true);
  assert.deepEqual(await pending, { outcome: 'completed' });
  assert.ok(win.isDestroyed());
  assert.equal(ses.cleared, 1);
  assert.equal(signIn.isOpen(), false);
});

test('closing the window is a cancel; a second open while one is up is busy', async () => {
  const stub = stubElectron();
  const signIn = createBankSignIn({ electron: stub.electron, randomId: () => 'x' });
  const first = signIn.open(URL_OK, null);
  assert.deepEqual(await signIn.open(URL_OK, null), { outcome: 'busy' });
  assert.equal(stub.windows.length, 1);
  assert.ok(stub.windows[0].focused);
  stub.windows[0].close();
  assert.deepEqual(await first, { outcome: 'cancelled' });
  await assert.rejects(signIn.open('https://evil.example/', null), /not a Plaid/);
  assert.equal(stub.windows.length, 1);
});

test('bank popups get the same lock-down, are capped, and close with the window', async () => {
  const stub = stubElectron();
  const signIn = createBankSignIn({ electron: stub.electron, randomId: () => 'p' });
  const pending = signIn.open(URL_OK, null);
  const [win] = stub.windows;
  const open = win.webContents.openHandler;
  assert.deepEqual(open({ url: 'javascript:alert(1)' }), { action: 'deny' });
  assert.deepEqual(open({ url: 'http://bank.example/' }), { action: 'deny' });
  const allowed = open({ url: 'about:blank' });
  assert.equal(allowed.action, 'allow');
  assert.equal(allowed.overrideBrowserWindowOptions.parent, win);
  assert.equal(allowed.overrideBrowserWindowOptions.webPreferences.partition, 'bank-signin-p');
  assert.equal(allowed.overrideBrowserWindowOptions.webPreferences.sandbox, true);

  const { electron } = stub;
  const popups = [];
  for (let i = 0; i < MAX_POPUPS; i++) {
    const child = new electron.BrowserWindow({});
    win.webContents.emit('did-create-window', child);
    popups.push(child);
  }
  assert.deepEqual(open({ url: 'https://bank.example/oauth' }), { action: 'deny' }, 'capped');
  // Each popup carries the full guard set.
  const pc = popups[0].webContents;
  assert.equal(pc.navigate('will-navigate', 'file:///x'), true);
  assert.equal(pc.navigate('will-navigate', 'https://bank.example/oauth'), false);
  assert.deepEqual(pc.openHandler({ url: 'chrome://settings' }), { action: 'deny' });
  // The completion address inside a popup finishes too, and everything closes.
  assert.equal(pc.navigate('will-navigate', 'apexdeck-bank://link-complete'), true);
  assert.ok(!popups[0].isDestroyed(), 'popup not destroyed inside its own navigation hook');
  assert.deepEqual(await pending, { outcome: 'completed' });
  assert.ok(popups.every((p) => p.isDestroyed()));
  assert.ok(win.isDestroyed());
});

test('closing the sign-in window by hand also closes its open bank popups', async () => {
  const stub = stubElectron();
  const signIn = createBankSignIn({ electron: stub.electron, randomId: () => 'm' });
  const pending = signIn.open(URL_OK, null);
  const [win] = stub.windows;
  const child = new stub.electron.BrowserWindow({});
  win.webContents.emit('did-create-window', child);
  win.close();
  assert.deepEqual(await pending, { outcome: 'cancelled' });
  assert.ok(child.isDestroyed(), 'popup closed with the window');
  assert.equal(signIn.isOpen(), false);
});

test('the completion address matches case-insensitively on the host only', () => {
  assert.ok(isCompletionUrl('apexdeck-bank://LINK-COMPLETE?x=1'));
  assert.ok(isCompletionUrl('apexdeck-bank://link-complete/'));
  assert.ok(!isCompletionUrl('apexdeck-bank://link-complete/other'));
  assert.ok(!isCompletionUrl('apexdeck-bank://link-completed'));
});
