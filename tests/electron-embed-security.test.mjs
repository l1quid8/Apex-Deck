import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import {
  EMBED_FRAME_ORIGINS,
  YOUTUBE_EMBED_REFERER,
  allowMainNavigationExternal,
  allowPermissionCheck,
  allowWindowOpenExternal,
  decideFrameNavigation,
  isTrustedUiPermissionRequest,
  youtubeEmbedReferer,
} from '../desktop/embedSecurity.mjs';
import { FRAME_POLICY } from '../shared/artifactFrame.mjs';
import { runElectronScenario } from './helpers/electron-test.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const UI_ORIGINS = new Set(['app://deck']);

test('Electron permission handlers allow only the Deck main frame and deny all child frames', () => {
  // Trusted Deck main frame
  assert.equal(isTrustedUiPermissionRequest({
    isDeckWindow: true,
    contentsUrl: 'app://deck/',
    details: { isMainFrame: true, requestingUrl: 'app://deck/' },
    uiOrigins: UI_ORIGINS,
  }), true);

  // Embedded provider iframe inside a Deck window: contents.getURL() is still app://deck/,
  // so details.isMainFrame and details.requestingUrl MUST cause denial.
  assert.equal(isTrustedUiPermissionRequest({
    isDeckWindow: true,
    contentsUrl: 'app://deck/',
    details: { isMainFrame: false, requestingUrl: 'https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ' },
    uiOrigins: UI_ORIGINS,
  }), false);

  assert.equal(isTrustedUiPermissionRequest({
    isDeckWindow: true,
    contentsUrl: 'app://deck/',
    details: { requestingUrl: 'https://open.spotify.com/embed/track/4cOdK2wGLETKBW3PvgPWqT' },
    uiOrigins: UI_ORIGINS,
  }), false);

  assert.equal(allowPermissionCheck({
    isDeckWindow: true,
    contentsUrl: 'app://deck/',
    permission: 'media',
    requestingOrigin: 'https://www.youtube-nocookie.com',
    details: { isMainFrame: false, mediaType: 'audio' },
    uiOrigins: UI_ORIGINS,
  }), false);

  assert.equal(allowPermissionCheck({
    isDeckWindow: true,
    contentsUrl: 'app://deck/',
    permission: 'clipboard-sanitized-write',
    requestingOrigin: 'https://open.spotify.com',
    details: { isMainFrame: false },
    uiOrigins: UI_ORIGINS,
  }), false);

  assert.equal(allowPermissionCheck({
    isDeckWindow: true,
    contentsUrl: 'app://deck/',
    permission: 'clipboard-sanitized-write',
    requestingOrigin: 'app://deck',
    details: { isMainFrame: true },
    uiOrigins: UI_ORIGINS,
  }), true);
});

test('Electron frame navigation and window-open policies lock down top-level and child frames', () => {
  // Main frame cannot navigate outside UI origins
  assert.equal(decideFrameNavigation({ url: 'app://deck/index.html', isMainFrame: true, isTopLevelSubframe: false, uiOrigins: UI_ORIGINS }), 'allow');
  assert.equal(decideFrameNavigation({ url: 'https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ', isMainFrame: true, isTopLevelSubframe: false, uiOrigins: UI_ORIGINS }), 'deny');
  assert.equal(decideFrameNavigation({ url: 'https://evil.example/', isMainFrame: true, isTopLevelSubframe: false, uiOrigins: UI_ORIGINS }), 'deny');

  // Direct child frames may load about: (artifacts), UI origins (AppearancePreview), or the 5 allowlisted embed origins
  assert.equal(decideFrameNavigation({ url: 'about:srcdoc', isMainFrame: false, isTopLevelSubframe: true, uiOrigins: UI_ORIGINS }), 'allow');
  assert.equal(decideFrameNavigation({ url: 'about:blank', isMainFrame: false, isTopLevelSubframe: true, uiOrigins: UI_ORIGINS }), 'allow');
  assert.equal(decideFrameNavigation({ url: 'app://deck/?preview=1', isMainFrame: false, isTopLevelSubframe: true, uiOrigins: UI_ORIGINS }), 'allow');
  for (const origin of EMBED_FRAME_ORIGINS) {
    assert.equal(decideFrameNavigation({ url: `${origin}/embed/test`, isMainFrame: false, isTopLevelSubframe: true, uiOrigins: UI_ORIGINS }), 'allow');
  }
  for (const bad of [
    'https://evil.example/embed',
    'http://www.youtube-nocookie.com/embed/dQw4w9WgXcQ',
    'file:///etc/passwd',
    'javascript:alert(1)',
    'data:text/html,<script>alert(1)</script>',
  ]) {
    assert.equal(decideFrameNavigation({ url: bad, isMainFrame: false, isTopLevelSubframe: true, uiOrigins: UI_ORIGINS }), 'deny', `expected deny for ${bad}`);
  }

  // Nested subframes inside providers cannot load non-https or local schemes
  assert.equal(decideFrameNavigation({ url: 'https://accounts.google.com/o/oauth2', isMainFrame: false, isTopLevelSubframe: false, uiOrigins: UI_ORIGINS }), 'allow');
  assert.equal(decideFrameNavigation({ url: 'app://deck/', isMainFrame: false, isTopLevelSubframe: false, uiOrigins: UI_ORIGINS }), 'deny');
  assert.equal(decideFrameNavigation({ url: 'file:///Users/me/secret', isMainFrame: false, isTopLevelSubframe: false, uiOrigins: UI_ORIGINS }), 'deny');
  assert.equal(decideFrameNavigation({ url: 'http://127.0.0.1:7777/', isMainFrame: false, isTopLevelSubframe: false, uiOrigins: UI_ORIGINS }), 'deny');

  // Window opens and main-navigation forwarding refuse requests initiated by provider frames
  assert.equal(allowWindowOpenExternal({ url: 'https://example.com', referrerUrl: 'https://www.youtube-nocookie.com/embed/abc', uiOrigins: UI_ORIGINS }), false);
  assert.equal(allowWindowOpenExternal({ url: 'https://example.com', referrerUrl: 'app://deck/', uiOrigins: UI_ORIGINS }), true);
  assert.equal(allowWindowOpenExternal({ url: 'https://example.com', referrerUrl: '', uiOrigins: UI_ORIGINS }), true);
  assert.equal(allowWindowOpenExternal({ url: 'file:///etc/passwd', referrerUrl: 'app://deck/', uiOrigins: UI_ORIGINS }), false);

  assert.equal(allowMainNavigationExternal({ url: 'https://evil.example', initiator: 'https://open.spotify.com', uiOrigins: UI_ORIGINS }), false);
  assert.equal(allowMainNavigationExternal({ url: 'https://example.com', initiator: 'app://deck', uiOrigins: UI_ORIGINS }), true);
});

test('YouTube embed referer helper supplies an HTTPS referer only for app:// or empty referer on embed paths', () => {
  assert.equal(youtubeEmbedReferer('https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ', '', UI_ORIGINS), YOUTUBE_EMBED_REFERER);
  assert.equal(youtubeEmbedReferer('https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ', 'app://deck/', UI_ORIGINS), YOUTUBE_EMBED_REFERER);
  assert.equal(youtubeEmbedReferer('https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ', 'https://localhost:5173/', UI_ORIGINS), null);
  assert.equal(youtubeEmbedReferer('https://open.spotify.com/embed/track/123', 'app://deck/', UI_ORIGINS), null);
  assert.equal(youtubeEmbedReferer('https://www.youtube-nocookie.com/watch?v=123', 'app://deck/', UI_ORIGINS), null);
});

test('HTML CSP, main process wiring, iOS guard and artifact frame policy stay aligned', () => {
  for (const rel of ['index.html', 'phone.html']) {
    const html = fs.readFileSync(path.join(ROOT, rel), 'utf8');
    assert.match(html, /http-equiv="Content-Security-Policy"/, `${rel} must define a CSP`);
    assert.match(html, /object-src 'none'/, `${rel} must block plugins`);
    assert.match(html, /base-uri 'self'/, `${rel} must restrict base-uri`);
    for (const origin of EMBED_FRAME_ORIGINS) {
      assert.ok(html.includes(origin), `${rel} CSP frame-src must include ${origin}`);
    }
  }

  // Existing artifact frame policy in shared/artifactFrame.mjs must remain offline and untouched
  assert.match(FRAME_POLICY, /default-src 'none'/);
  assert.doesNotMatch(FRAME_POLICY, /https?:|\*/);

  const mainJs = fs.readFileSync(path.join(ROOT, 'desktop/main.mjs'), 'utf8');
  assert.match(mainJs, /nodeIntegrationInSubFrames:\s*false/);
  assert.match(mainJs, /will-frame-navigate/);
  assert.match(mainJs, /will-attach-webview/);
  assert.match(mainJs, /setPermissionCheckHandler/);
  assert.match(mainJs, /isTrustedUiPermissionRequest/);

  const sceneSwift = fs.readFileSync(path.join(ROOT, 'iphone/App/App/SceneDelegate.swift'), 'utf8');
  assert.match(sceneSwift, /ApexMediaEmbedsPlugin/);
  assert.match(sceneSwift, /ApexFrameGuardUIDelegate/);
  assert.match(sceneSwift, /guard frame\.isMainFrame else \{\s*decisionHandler\(\.deny\)/);
});

const headlessLinux = process.platform === 'linux' && !process.env.DISPLAY && !process.env.WAYLAND_DISPLAY;

test('Electron runtime isolates sandboxed provider iframe from preload bridge, top navigation, popups and permissions', {
  skip: headlessLinux ? 'Electron requires DISPLAY or WAYLAND_DISPLAY on Linux' : false,
  timeout: 120000,
}, async () => {
  const require = createRequire(import.meta.url);
  const electron = require('electron');
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'apex-embed-security-'));
  const embedSecurityUrl = new URL('../desktop/embedSecurity.mjs', import.meta.url).href;

  fs.writeFileSync(path.join(temp, 'preload.cjs'), `
    const { contextBridge } = require('electron');
    contextBridge.exposeInMainWorld('apexDeck', { secret: 'deck-only' });
  `);

  fs.writeFileSync(path.join(temp, 'main.mjs'), `
    import { app, BrowserWindow, session } from 'electron';
    import http from 'node:http';
    import path from 'node:path';
    import {
      allowPermissionCheck,
      allowWindowOpenExternal,
      decideFrameNavigation,
      isTrustedUiPermissionRequest,
      originOf,
    } from ${JSON.stringify(embedSecurityUrl)};

    app.whenReady().then(async () => {
      const uiServer = http.createServer((_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(\`<!doctype html><html><body>
          <p id="status">deck-ui</p>
          <iframe id="embed"
            sandbox="allow-scripts allow-same-origin allow-presentation"
            referrerpolicy="strict-origin-when-cross-origin"
            src="http://127.0.0.1:\${providerPort}/embed"></iframe>
        </body></html>\`);
      });
      const providerServer = http.createServer((_req, res) => {
        res.setHeader('Content-Type', 'text/html');
        res.end(\`<!doctype html><html><body><script>
          window.__probe = (async () => {
            const hasBridge = typeof window.apexDeck !== 'undefined';
            let topNavBlocked = false;
            try { window.top.location = 'http://127.0.0.1:' + location.port + '/hijack'; } catch { topNavBlocked = true; }
            const popup = window.open('https://example.com', '_blank');
            let mediaDenied = false;
            try {
              await navigator.mediaDevices.getUserMedia({ audio: true });
            } catch {
              mediaDenied = true;
            }
            let parentDomBlocked = false;
            try { void window.parent.document.body.textContent; } catch { parentDomBlocked = true; }
            return { hasBridge, topNavBlocked, popupNull: popup === null, mediaDenied, parentDomBlocked };
          })();
        </script></body></html>\`);
      });

      await new Promise((r) => providerServer.listen(0, '127.0.0.1', r));
      const providerPort = providerServer.address().port;
      await new Promise((r) => uiServer.listen(0, '127.0.0.1', r));
      const uiPort = uiServer.address().port;
      const uiOrigins = new Set(['http://127.0.0.1:' + uiPort]);

      const permissionRequests = [];
      let externalOpens = 0;
      let win;

      session.defaultSession.setPermissionRequestHandler((contents, permission, callback, details) => {
        const trusted = isTrustedUiPermissionRequest({
          isDeckWindow: contents === win?.webContents,
          contentsUrl: contents.getURL(),
          details,
          uiOrigins,
        });
        permissionRequests.push({ permission, requestingUrl: details.requestingUrl, isMainFrame: details.isMainFrame, trusted });
        callback(trusted);
      });
      session.defaultSession.setPermissionCheckHandler((contents, permission, requestingOrigin, details) => allowPermissionCheck({
        isDeckWindow: contents === win?.webContents,
        contentsUrl: contents?.getURL?.() ?? '',
        permission,
        requestingOrigin,
        details,
        uiOrigins,
      }));

      win = new BrowserWindow({
        show: false,
        webPreferences: {
          preload: path.join(${JSON.stringify(temp)}, 'preload.cjs'),
          sandbox: true,
          contextIsolation: true,
          nodeIntegration: false,
          nodeIntegrationInSubFrames: false,
        },
      });
      win.webContents.on('will-navigate', (event, url) => {
        if (!uiOrigins.has(originOf(url))) event.preventDefault();
      });
      win.webContents.on('will-frame-navigate', (details) => {
        if (details.isMainFrame && decideFrameNavigation({ url: details.url, isMainFrame: true, isTopLevelSubframe: false, uiOrigins }) !== 'allow') {
          details.preventDefault();
        }
      });
      win.webContents.setWindowOpenHandler((details) => {
        if (allowWindowOpenExternal({ url: details.url, referrerUrl: details.referrer?.url, uiOrigins })) externalOpens++;
        return { action: 'deny' };
      });

      let exitCode = 1;
      try {
        await win.loadURL('http://127.0.0.1:' + uiPort + '/');
        await new Promise((r) => setTimeout(r, 400));
        const mainHasBridge = await win.webContents.executeJavaScript('window.apexDeck?.secret === "deck-only"');
        const child = win.webContents.mainFrame.frames[0];
        if (!child) throw new Error('Expected child frame');
        const probe = await child.executeJavaScript('window.__probe');
        const finalUrl = win.webContents.getURL();
        const ok = mainHasBridge
          && probe.hasBridge === false
          && probe.topNavBlocked === true
          && probe.popupNull === true
          && probe.mediaDenied === true
          && probe.parentDomBlocked === true
          && externalOpens === 0
          && finalUrl === 'http://127.0.0.1:' + uiPort + '/'
          && permissionRequests.every((r) => r.trusted === false);
        console.log(JSON.stringify({ ok, mainHasBridge, probe, externalOpens, finalUrl, permissionRequests }));
        exitCode = ok ? 0 : 1;
      } catch (error) {
        console.error(error.stack || error);
      } finally {
        win.destroy();
        uiServer.close();
        providerServer.close();
        app.exit(exitCode);
      }
    });
  `);

  try {
    const result = await runElectronScenario(electron, path.join(temp, 'main.mjs'), temp, { timeoutMs: 60000 });
    assert.equal(result.code, 0, `Electron embed security check failed:\n${result.output}`);
  } finally {
    fs.rmSync(temp, { recursive: true, force: true });
  }
});
