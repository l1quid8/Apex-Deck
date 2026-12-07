// Bank sign-in in its own Apex window (Finance → Link a bank).
//
// Plaid's Hosted Link page runs in a locked-down window: a fresh in-memory
// session that is wiped on close, sandboxed, no preload, no Node, nothing
// allowed (camera, notifications, downloads, webviews). When Plaid sends the
// page to Deck's fixed completion address the window closes itself and the
// caller learns sign-in ended; the daemon then checks the result itself, so
// nothing from the completion address is trusted or passed on.
//
// Kept apart from main.mjs and embedSecurity.mjs: this window never shows
// Deck's own UI, so none of Deck's window rules apply to it.

/** Must match `IN_APP_COMPLETION_REDIRECT` in crates/apex-host/src/finance.rs. */
export const COMPLETION_SCHEME = 'apexdeck-bank:';
export const COMPLETION_HOST = 'link-complete';
/** Bank OAuth popups at once; real banks use one. */
export const MAX_POPUPS = 2;

const parse = (url) => {
  try { return new URL(String(url)); } catch { return null; }
};

/** Where the window may start: Plaid over https, no credentials in the URL. */
export function isPlaidSignInUrl(url) {
  const u = parse(url);
  if (!u || u.protocol !== 'https:' || u.username || u.password) return false;
  const host = u.hostname.toLowerCase();
  return host === 'plaid.com' || host.endsWith('.plaid.com');
}

/** Plaid finished (or the person exited Link): `apexdeck-bank://link-complete`, any query. */
export function isCompletionUrl(url) {
  const u = parse(url);
  return !!u && u.protocol === COMPLETION_SCHEME && u.host.toLowerCase() === COMPLETION_HOST && (u.pathname === '' || u.pathname === '/');
}

/** Pages the window and its popups may move to: any https site (banks), nothing else. */
export function isAllowedPage(url) {
  const u = parse(url);
  return !!u && u.protocol === 'https:' && !u.username && !u.password;
}

/** Blank pages a bank popup or frame starts on before it loads its real page. */
const isBlank = (url) => url === '' || url === 'about:blank' || url === 'about:srcdoc';

/** Electron's own name in the user agent makes some banks refuse sign-in. */
export function plainUserAgent(ua) {
  return String(ua).replace(/\s(?:Electron|[\w.-]*apex[\w .-]*?)\/\S+/gi, '');
}

/**
 * `electron` supplies BrowserWindow and session (stubbed in tests).
 * `randomId` names each in-memory partition.
 */
export function createBankSignIn({ electron, randomId }) {
  const { BrowserWindow, session } = electron;
  let active = null;

  const open = (url, parent) => {
    if (!isPlaidSignInUrl(url)) return Promise.reject(new Error('That is not a Plaid sign-in page.'));
    if (active && !active.win.isDestroyed()) {
      active.win.show();
      active.win.focus();
      return Promise.resolve({ outcome: 'busy' });
    }

    // No `persist:` prefix: the session lives in memory only.
    const partition = `bank-signin-${randomId()}`;
    const ses = session.fromPartition(partition);
    ses.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
    ses.setPermissionCheckHandler(() => false);
    ses.on('will-download', (event, item) => {
      event.preventDefault();
      item?.cancel?.();
    });
    ses.setUserAgent(plainUserAgent(ses.getUserAgent()));

    const webPreferences = {
      partition,
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
      nodeIntegrationInSubFrames: false,
      webviewTag: false,
      spellcheck: false,
    };

    const win = new BrowserWindow({
      width: 480,
      height: 760,
      minWidth: 380,
      minHeight: 560,
      title: 'Link a bank',
      ...(parent && !parent.isDestroyed?.() ? { parent } : {}),
      autoHideMenuBar: true,
      show: false,
      webPreferences,
    });

    return new Promise((resolve) => {
      const popups = new Set();
      let outcome = null;
      const closePopups = () => {
        for (const child of [...popups]) if (!child.isDestroyed()) child.destroy();
        popups.clear();
      };
      // Called from inside navigation hooks: record the outcome now (later events are
      // ignored) but tear windows down on the next tick, after Electron's hook returns.
      const finish = (result) => {
        if (outcome) return;
        outcome = result;
        setImmediate(() => {
          closePopups();
          if (!win.isDestroyed()) win.close();
        });
      };

      const guard = (contents) => {
        const onNavigate = (event, maybeUrl) => {
          const target = event?.url ?? maybeUrl;
          if (isCompletionUrl(target)) {
            event.preventDefault();
            finish('completed');
            return;
          }
          if (!isAllowedPage(target)) event.preventDefault();
        };
        contents.on('will-navigate', onNavigate);
        contents.on('will-redirect', onNavigate);
        contents.on('will-frame-navigate', (details) => {
          if (details.isMainFrame) return; // will-navigate covers it
          const target = details.url;
          if (isCompletionUrl(target)) {
            details.preventDefault();
            finish('completed');
            return;
          }
          if (!isBlank(target) && !isAllowedPage(target)) details.preventDefault();
        });
        contents.on('will-attach-webview', (event) => event.preventDefault());
        contents.setWindowOpenHandler(({ url: next }) => {
          if (isCompletionUrl(next)) {
            finish('completed');
            return { action: 'deny' };
          }
          if (popups.size >= MAX_POPUPS || !(isBlank(next) || isAllowedPage(next))) return { action: 'deny' };
          return {
            action: 'allow',
            overrideBrowserWindowOptions: {
              parent: win,
              width: 480,
              height: 720,
              autoHideMenuBar: true,
              webPreferences,
            },
          };
        });
        contents.on('did-create-window', (child) => {
          popups.add(child);
          child.on('closed', () => popups.delete(child));
          guard(child.webContents);
        });
      };

      guard(win.webContents);
      win.on('page-title-updated', (event) => event.preventDefault());
      win.once('ready-to-show', () => { if (!win.isDestroyed()) win.show(); });
      win.on('closed', () => {
        if (active?.win === win) active = null;
        closePopups();
        // In memory already; clearing drops anything left before the partition is gone.
        Promise.resolve(ses.clearStorageData?.()).catch(() => {});
        Promise.resolve(ses.clearCache?.()).catch(() => {});
        resolve({ outcome: outcome ?? 'cancelled' });
      });

      active = { win };
      Promise.resolve(win.loadURL(url)).catch(() => {
        // A failed first load leaves an empty window; the person closes it (cancelled).
        if (!win.isDestroyed() && !win.isVisible()) win.show();
      });
    });
  };

  return { open, isOpen: () => !!active && !active.win.isDestroyed() };
}
