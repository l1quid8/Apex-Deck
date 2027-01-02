import { channel } from './channel.mjs';
import { installProjectService } from './projectDesktop.mjs';
import { installApexDriver } from './apexDriver.mjs';
// Apex Deck's Electron main process: the windows, the app:// protocol that
// serves the built UI, and a byte pipe between each window and apex-daemon.
// A window speaks the protocol itself (src/daemon/client.ts); main only
// relays lines and does what needs the machine with the screen. Each window
// runs on one host, this Mac or another machine, so two can sit side by side.

import { app, BrowserWindow, clipboard, dialog, ipcMain, Menu, net, powerMonitor, protocol, safeStorage, screen, session, shell, systemPreferences, Tray, WebContentsView, webContents, nativeImage } from 'electron';
import { createBadge } from './badge.mjs';
import { installMachineService } from './machineDesktop.mjs';
import { createTextEditSelection } from './textEditSelection.mjs';
import { VoiceRuntimeManager } from './voiceRuntime.mjs';
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { execFile, spawn } from 'node:child_process';
import http from 'node:http';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { isDeepStrictEqual } from 'node:util';
import { dockedBrowser, flushProfile } from './browser.mjs';
import { siteMemory } from './browserPermissions.mjs';
import { appFile, safeName, snapshotFile, startupFolders, writeNew } from './files.mjs';
import { LOCAL, LOCAL_NAME, openHosts, saveHosts, assertSavable, validHost, assertHostUnused } from './hosts.mjs';
import { openTauriApps, tauriStorage } from './legacy.mjs';
import { savedSshLink, socketLink, sshLink } from './link.mjs';
import { desktopEndpoint, sshControlLink } from './sshControl.mjs';
import { createHostLinks } from './hostLinks.mjs';
import { applyHostUpdate, bindHostIdentity, checkWelcome, probeWelcome, verifiedLink, usesPairedAlfred } from './hostIdentity.mjs';
import { QuitGate, editsElsewhere, unsavedFile } from './quit.mjs';
import { answers, daemonBinary, daemonEndpoint, dataFolder, localDaemon } from './sidecar.mjs';
import { agentPlist, agentPlistPath, daemonBuild, installAgent, removeAgent, startAgentDaemon, usesLaunchAgent } from './launchAgent.mjs';
import { installLogonTask, startLogonTaskDaemon, usesLogonTask } from './winLogonTask.mjs';
import { TRUSTED_DAEMON, bundlePath, isProtectedCopy, launchPlan, plistDaemonBin, runLaunchPlan } from './trustedInstall.mjs';
import { linuxLocalDaemon, resolveLinuxLaunch, launchLinuxUI } from './linuxService.mjs';
import { callDaemon, hasRemoteAccessKey, importSavedRemoteAccess, setPhoneConnections } from './remoteSwitch.mjs';
import { renderDesignExport } from './designExport.mjs';
import { beginPdfExport, pdfPageSize, pdfRequestAllowed } from './pdfExport.mjs';
import * as devTest from './dev-test/profile.mjs';
import { createDeckViewer } from './deckViewer.mjs';
import { assertTrustedStartup, attestFrame, needsAttestation, printGrantMutations, protectWindowsProcess, requestUpdate } from './provenance.mjs';
import { createAlfredEnrollment, enrollmentMenu } from './alfredEnrollment.mjs';
import { printGrantConfirmation } from './printGrantConfirmation.mjs';
import { createLinuxSaves } from './linuxSaves.mjs';
import { Updater, WINDOWS_FEED_URL, disabledReason, fetchDownload, fetchManifest, packageVerifier, teamFrom, windowsInstaller, windowsLauncher, windowsSigner, windowsVerifier } from './updater.mjs';
import { installGeneratedUI } from './generated-ui/host.mjs';
import { assistantFloatBounds, movedAssistantFloatBounds } from './assistantFloatLayout.mjs';
import { PopoutLayoutStore, fitPopoutBounds, trackPopoutWindow } from './popoutLayout.mjs';
import { createConnectionSetup } from './connectionSetup.mjs';
import { createBankSignIn } from './bankSignIn.mjs';
import { createHostPairing, pairedHost } from './hostPairing.mjs';
import { desktopKey, remotePipe, pairedLink } from './pairedLink.mjs';
import { allowMainNavigationExternal, allowPermissionCheck, allowWindowOpenExternal, decideFrameNavigation, isTrustedDisplayMediaRequest, isTrustedUiPermissionRequest, originOf, youtubeEmbedReferer } from './embedSecurity.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '..');
const dist = path.join(repo, 'dist');
const env = process.env;
assertTrustedStartup(app.isPackaged, process.argv, env);
if (app.isPackaged && process.platform === 'win32') protectWindowsProcess();
const smoke = env.APEX_DECK_SMOKE === '1';
const devUrl = env.APEX_DECK_DEV_URL || '';
/** Set for tests and the smoke run: the host's data folder. */
let dataDir = env.APEX_DECK_DATA_DIR || undefined;
const UI_ORIGINS = new Set(['app://deck', devUrl && originOf(devUrl)].filter(Boolean));

app.setName(channel.PRODUCT);
// The browser profile and the saved hosts live here, apart from the host's data.
app.setPath('userData', dataDir ? `${dataDir}-desktop` : path.join(app.getPath('appData'), channel.PROFILE_ID));
protocol.registerSchemesAsPrivileged([
  { scheme: 'app', privileges: { standard: true, secure: true, supportFetchAPI: true, corsEnabled: true } },
]);

let bin = daemonBinary({ packaged: app.isPackaged, resourcesPath: process.resourcesPath, repo, env });

/** Text of a file, or null when it isn't there: the LaunchAgent may not exist yet. */
const readText = (file) => {
  try { return fs.readFileSync(file, 'utf8'); } catch { return null; }
};

/**
 * What this launch does about the protected copy (see trustedInstall.mjs):
 * hand off to it, carry on with the daemon it already runs, or say why the
 * protected data can't be opened instead of quietly downgrading the agent.
 */
let plan = launchPlan({
  packaged: app.isPackaged,
  platform: process.platform,
  dataDir,
  bundle: app.getAppPath(),
  version: app.getVersion(),
  daemon: bin,
  plist: readText(agentPlistPath()),
});
if(app.isPackaged && process.platform==='linux') {
  plan=await resolveLinuxLaunch({plan,bundle:app.getAppPath(),dataDir});
  if(plan.scope?.role==='app' && !plan.protectedSubmissionError) {
    dataDir=plan.dataDir;
    bin=plan.daemon;
    app.setPath('userData',`${dataDir}-desktop`);
  }
}
/** The daemon the LaunchAgent runs: the protected one whenever it is installed. */
const agentBin = plan.daemon;

/** The local daemon, once started or found. */
let local = null;
let starting = null;

/** The app's own settings. The old `remoteAccess` key is imported once, then deleted. */
const desktopSettingsFile = () => path.join(app.getPath('userData'), 'desktop-settings.json');

/** Whether the daemon can run as a LaunchAgent or Windows logon task, which outlives the app. */
const agentMode = process.platform === 'win32'
  ? usesLogonTask({ packaged: app.isPackaged, dataDir })
  : usesLaunchAgent({ packaged: app.isPackaged, dataDir });
/** On a packaged Mac or Windows PC the background service always runs the daemon, phone connections on or off. */
const agentWanted = () => agentMode;
/** Where the agent's daemon writes its output: the app's logs folder. */
const agentLogFile = () => path.join(app.getPath('logs'), 'apex-daemon.log');
/** The daemon's connection address (`apex-daemon endpoint`), whichever way it was started. */
const socketFile = async () => daemonEndpoint(bin, dataDir);
/**
 * Start or find this Mac's daemon as a child of this process. A development
 * build never starts one on the installed app's data folder by itself; see
 * `localDaemon`. `APEX_DECK_ALLOW_PRODUCTION_DAEMON=1` says to do it anyway.
 */
const startLocalDaemon = () => localDaemon({
  bin, dataDir, remote: false,
  development: !app.isPackaged,
  allowProductionData: env.APEX_DECK_ALLOW_PRODUCTION_DAEMON === '1',
  log: (text) => process.stderr.write(`[apex-daemon] ${text}`),
});

/** Install the LaunchAgent or Windows logon task (or leave it as it is) and attach to the daemon it runs. */
async function startAgent() {
  const socket = await socketFile();
  const folder = await dataFolder(bin, dataDir);
  const infoFile = path.join(folder, 'daemon.json');
  const logFile = agentLogFile();
  fs.mkdirSync(path.dirname(logFile), { recursive: true });
  if (process.platform === 'win32') {
    const stampFile = path.join(app.getPath('userData'), 'logon-task.stamp');
    try {
      // The task stays registered even when this start fails, so the next
      // sign-in still starts the daemon; its output goes to logFile.
      const got = await startLogonTaskDaemon({
        socket,
        infoFile,
        bin: agentBin,
        fallbackBin: bin,
        answers,
        install: () => installLogonTask({ bin: agentBin, dataDir, logFile, build: daemonBuild(agentBin), stampFile }),
      });
      if (got === 'foreign') return { socket, owned: false, child: null, alive: () => true, stop: async () => {} };
      return { socket, owned: false, agent: true, child: null, alive: () => true, stop: async () => {} };
    } catch (error) {
      // The task's daemon may still be running: a second one would share its data folder.
      if (error?.fallback === false) throw error;
      console.warn(`apex-daemon: Windows logon task unavailable (${error instanceof Error ? error.message : error}); running daemon as child process.`);
      return startLocalDaemon();
    }
  }
  const plistPath = agentPlistPath();
  const uid = process.getuid();
  const got = await startAgentDaemon({
    socket,
    infoFile,
    uid,
    answers,
    install: () => installAgent({ plistPath, plist: agentPlist({ bin: agentBin, dataDir, logFile, build: daemonBuild(agentBin) }), uid }),
    remove: () => {
      // launchd runs the protected daemon: leaving its job alone is better than
      // taking protected assistants, tasks and conversations out of reach.
      if (plistDaemonBin(readText(plistPath)) === TRUSTED_DAEMON) {
        console.warn('apex-daemon: the protected background service did not answer; its LaunchAgent is left in place.');
        return Promise.resolve();
      }
      return removeAgent({ plistPath, uid });
    },
  });
  // A daemon Deck didn't start keeps its own flags; Settings says so.
  if (got === 'foreign') return { socket, owned: false, child: null, alive: () => true, stop: async () => {} };
  return { socket, owned: false, agent: true, child: null, alive: () => true, stop: async () => {} };
}

/**
 * Move `remoteAccess` out of the desktop settings once the daemon is up.
 * Uses the socket already in hand. A failed call leaves the key, so the next
 * launch tries again. Never calls `ensureLocal` from here.
 */
async function migrateRemoteAccess(socket) {
  const file = desktopSettingsFile();
  if (!hasRemoteAccessKey(file)) return;
  try {
    await importSavedRemoteAccess(file, (cmd, args) => callDaemon(socket, cmd, args));
  } catch (error) {
    console.warn(`apex-daemon: the old Remote access setting was left in place: ${error instanceof Error ? error.message : error}`);
  }
}

/** The daemon on this Mac: the one Deck started if it's still running, else start or find one. */
function ensureLocal() {
  if (local?.owned && local.alive()) return Promise.resolve(local);
  // launchd keeps the agent's daemon up; windows reconnect to it by themselves.
  if (local?.agent && agentWanted()) return Promise.resolve(local);
  starting ??= (process.platform === 'linux' && app.isPackaged
    ? linuxLocalDaemon({ plan, startPortable: () => startLocalDaemon() })
    : agentWanted()
    ? startAgent()
    : startLocalDaemon())
    .then(async (daemon) => {
      local = daemon;
      await migrateRemoteAccess(daemon.socket);
      return daemon;
    })
    .finally(() => { starting = null; });
  return starting;
}

// ------------------------------------------------------------ hosts

const hostsFile = () => path.join(app.getPath('userData'), 'hosts.json');
/**
 * Saved hosts, the one last chosen (`last`) and those with a window open
 * (`windows`, for the next launch); read once the app is ready.
 */
let hosts = { version: 1, hosts: [], last: LOCAL };

/** The saved host `id`, or null for this Mac. */
const remoteHost = (id) => hosts.hosts.find((host) => host.id === id) ?? null;

/** Every host; `open` when a window is on it. */
function hostList() {
  const open = new Set([...windows.values()].map((entry) => entry.host));
  return [
    { id: LOCAL, name: LOCAL_NAME, remote: false, open: open.has(LOCAL) },
    ...hosts.hosts.map(host => ({ ...host, remote: true })),
  ];
}

function knownHost(id) {
  if (id !== LOCAL && !remoteHost(id)) throw new Error('There is no such host.');
}
/** Bring `entry`'s window to the front. */
function front(entry) {
  if (entry.win.isMinimized()) entry.win.restore();
  entry.win.show();
  entry.win.focus();
}

/** Each window can connect to many saved execution hosts. */
const links = createHostLinks({
  open: async (hostId, handlers, contentsId) => {
    knownHost(hostId);
    const remote = remoteHost(hostId);
    return verifiedLink({
      remote,
      open: callbacks => remote ? openRemoteHost(remote, callbacks, contentsId) : ensureLocal().then(d => socketLink(d.socket, callbacks)),
      handlers,
      accept: welcome => {
        if (!remote) { checkWelcome(undefined, welcome); return; }
        const next = bindHostIdentity(hosts, hostId, welcome);
        if (isDeepStrictEqual(next, hosts)) return;
        try {
          saveHosts(hostsFile(), next); // persist before the renderer can send anything
        } catch (error) {
          // A machine already bound to its daemon still connects; only a first binding must be saved.
          if (!remote.daemonHostId) throw error;
          console.warn(`hosts: ${error.message}`);
        }
        hosts = next;
      },
    });
  },
  emit: (contentsId, hostId, gen, channel, value) => {
    if (channel === 'daemon:line' && hostId === LOCAL && linuxSaves?.incoming(contentsId, gen, value)) return;
    emitTo(contentsId, hostId, gen, channel, value);
  },
});
function emitTo(contentsId, hostId, gen, channel, value) {
  const entry = [...windows.values(), ...popoutWindows.values()].find(e => e.win.webContents.id === contentsId);
  if (entry && !entry.win.webContents.isDestroyed()) entry.win.webContents.send(channel, hostId, gen, value);
}
/** The broker-launched Linux window's saves (desktop/linuxSaves.mjs); elsewhere unchanged. */
const linuxSaves = process.platform === 'linux' && app.isPackaged && plan.scope?.role === 'app' && !plan.protectedSubmissionError
  ? createLinuxSaves({
    attest: frame => attestFrame(frame, { dataDir: plan.dataDir }),
    send: (contentsId, gen, line) => links.send(contentsId, LOCAL, gen, line),
    reply: (contentsId, gen, line) => emitTo(contentsId, LOCAL, gen, 'daemon:line', line),
  })
  : null;

/** The Deck window event came from, never a docked page or child frame. Pop-outs count as Deck windows. */
function deckWindow(event) {
  const frame = event.senderFrame;
  if (!frame || frame !== event.sender.mainFrame || !UI_ORIGINS.has(originOf(frame.url))) return null;
  const id = BrowserWindow.fromWebContents(event.sender)?.id;
  return windows.get(id) ?? popoutWindows.get(id) ?? null;
}
const fromUi = event => deckWindow(event) !== null;
const watchedContents = new Set();
// Google sign-in for Gmail and Drive. The system browser does the sign-in; the code comes back to a server on this Mac only.
const GOOGLE_SCOPES = 'https://www.googleapis.com/auth/gmail.readonly https://www.googleapis.com/auth/drive.readonly';
const GOOGLE_SIGN_IN_MS = 5 * 60 * 1000;
const googlePage = (res, message) => {
  res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
  res.end(`<!doctype html><meta charset="utf-8"><title>Apex Deck</title><p style="font-family:system-ui">${message}</p>`);
};
ipcMain.handle('google:signIn', (event, { clientId, clientSecret } = {}) => {
  if (!fromUi(event)) throw new Error('Not the Deck window.');
  if (!clientId || !clientSecret) throw new Error('Enter the OAuth client ID and secret first.');
  return new Promise((resolve, reject) => {
    const state = crypto.randomBytes(16).toString('base64url');
    const verifier = crypto.randomBytes(32).toString('base64url');
    const challenge = crypto.createHash('sha256').update(verifier).digest('base64url');
    const server = http.createServer();
    let redirectUri = '';
    let timer = null;
    let settled = false;
    const finish = (failure, value) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      server.close();
      if (failure) reject(failure);
      else resolve(value);
    };
    server.on('request', async (req, res) => {
      const url = new URL(req.url ?? '/', 'http://127.0.0.1');
      if (url.pathname !== '/') { res.writeHead(404).end(); return; }
      const code = url.searchParams.get('code');
      const failed = url.searchParams.get('error');
      if (failed || !code || url.searchParams.get('state') !== state) {
        googlePage(res, 'Sign-in was not completed. You can close this tab.');
        finish(new Error(failed ? `Google said: ${failed}` : 'Google sign-in did not match this request.'));
        return;
      }
      googlePage(res, 'You can close this tab.');
      try {
        const response = await fetch('https://oauth2.googleapis.com/token', {
          method: 'POST',
          headers: { 'content-type': 'application/x-www-form-urlencoded' },
          body: new URLSearchParams({ client_id: clientId, client_secret: clientSecret, code, code_verifier: verifier, grant_type: 'authorization_code', redirect_uri: redirectUri }),
        });
        const body = await response.json();
        if (!response.ok || !body.refresh_token) throw new Error(body.error_description ?? body.error ?? 'Google did not return a refresh token.');
        finish(null, { refreshToken: body.refresh_token });
      } catch (cause) {
        finish(cause instanceof Error ? cause : new Error(String(cause)));
      }
    });
    timer = setTimeout(() => finish(new Error('Google sign-in timed out. Try again.')), GOOGLE_SIGN_IN_MS);
    server.listen(0, '127.0.0.1', () => {
      redirectUri = `http://127.0.0.1:${server.address().port}`;
      const auth = new URL('https://accounts.google.com/o/oauth2/v2/auth');
      auth.search = new URLSearchParams({
        response_type: 'code', client_id: clientId, redirect_uri: redirectUri, scope: GOOGLE_SCOPES,
        access_type: 'offline', prompt: 'consent', state, code_challenge: challenge, code_challenge_method: 'S256',
      }).toString();
      shell.openExternal(auth.toString()).catch((cause) => finish(cause instanceof Error ? cause : new Error(String(cause))));
    });
  });
});
ipcMain.handle('daemon:connect', async (event, hostId = LOCAL) => {
  if (!fromUi(event)) throw new Error('Not the Deck window.');
  knownHost(hostId);
  const contents = event.sender;
  if (!watchedContents.has(contents.id)) {
    watchedContents.add(contents.id);
    contents.once('destroyed', () => { links.destroy(contents.id); linuxSaves?.forget(contents.id); watchedContents.delete(contents.id); });
    contents.on('did-start-navigation', (_event, _url, _inPlace, mainFrame) => { if (mainFrame) links.destroy(contents.id); });
  }
  return links.connect(contents.id, hostId);
});
async function localSubmission(frame) {
  if (plan.protectedSubmissionError) throw new Error(plan.protectedSubmissionError);
  const folder = plan.scope?.role === 'app' ? plan.dataDir : fs.realpathSync(await dataFolder(bin, dataDir));
  const profile = { platform: process.platform, packaged: app.isPackaged, dataDir: folder, binary: bin, repo };
  if (devTest.hmrSelected(profile)) {
    if (!devTest.hmrAllowed(frame)) throw new Error('Protected actions are disabled in unprivileged Dev HMR mode.');
    return { folder, hmr: true, ordinary: true };
  }
  const testProfile = devTest.selected(profile);
  const ordinary = testProfile && await devTest.ordinaryPost(frame, async id => callDaemon(await socketFile(), 'room_state', { id }));
  if (testProfile && !ordinary) throw new Error('Protected Dev Test actions are disabled.');
  return { folder, hmr: false, ordinary };
}

async function authorizeLocal(frame) {
  const { folder, ordinary } = await localSubmission(frame);
  return ordinary ? frame : attestFrame(frame, { dataDir: folder });
}

const viewerBlocks = new Set();
const viewer = createDeckViewer({
  open: async handlers => socketLink((await ensureLocal()).socket, handlers),
  unlocked: () => !viewerBlocks.size && powerMonitor.getSystemIdleState(300) === 'active',
  confirm: (win, options) => dialog.showMessageBox(win, options),
  changed: () => Menu.setApplicationMenu(menu()),
  report: (win, message) => void dialog.showMessageBox(win, { type: 'info', message }),
  attest: authorizeLocal,
});
ipcMain.on('viewer:region', (event, token, value) => {
  if (fromUi(event)) viewer.region(event.sender, token, value);
});
ipcMain.on('viewer:stop', event => viewer.takeover(event.sender));
app.on('will-quit', viewer.stop);

ipcMain.on('daemon:send', async (event, hostId, gen, line, gitClick) => {
  if (!fromUi(event) || typeof line !== 'string') return;
  let frame; try { frame = JSON.parse(line); } catch { return; }
  if (['deck_viewer_offer', 'deck_viewer_desktop', 'deck_viewer_phone'].includes(frame.cmd)) {
    event.sender.send('daemon:line', hostId, gen, JSON.stringify({ id: frame.id, err: 'Start sharing from the View menu.' }));
    return;
  }
  if (frame.cmd === 'alfred_selection' || frame.cmd === 'personal_machine_service') {
    event.sender.send('daemon:line', hostId, gen, JSON.stringify({ id: frame.id, err: 'Use the folder service on this computer.' }));
    return;
  }
  if (usesPairedAlfred(frame.cmd) && (hostId !== LOCAL || frame.cmd === 'personal_machine_copy' || frame.cmd === 'personal_project_request')) {
    if (frame.cmd === 'personal_transfer') {
      const request = frame.args?.request;
      const route = request?.route ?? request?.approval?.route;
      if (route?.controller != null) {
        try {
          links.bindAgentMove(event.sender.id, LOCAL, undefined, request, () => hosts.hosts, () => desktopEndpoint(remoteKey()));
        } catch (error) {
          event.sender.send('daemon:line', hostId, gen, JSON.stringify({id:frame.id,err:error.message}));
          return;
        }
      }
    }
    links.sendPairedAlfred(event.sender.id, hostId, gen, frame, remoteHost(hostId));
    return;
  }
  if (hostId !== LOCAL && (printGrantMutations.has(frame.cmd) || frame.cmd === 'print_grant_list')) {
    event.sender.send('daemon:line', hostId, gen, JSON.stringify({ id: frame.id, err: 'Print grants are managed on the local computer.' }));
    return;
  }
  if (hostId !== LOCAL && ['session_save', 'settings_save'].includes(frame.cmd)) {
    event.sender.send('daemon:line', hostId, gen, JSON.stringify({ id: frame.id, err: `App preferences are owned by ${LOCAL_NAME}.` }));
    return;
  }
  if (frame.cmd === 'personal_project_bridge') {
    event.sender.send('daemon:line', hostId, gen, JSON.stringify({ id: frame.id, err: 'Link projects on the computer that owns them.' }));
    return;
  }
  if (hostId === LOCAL && linuxSaves?.outgoing(event.sender.id, gen, frame)) return;
  if (needsAttestation(frame.cmd, hostId !== LOCAL)) {
    try {
      if (hostId !== LOCAL) throw new Error('Protected assistant submissions currently require the installed UI on the same Mac as the project host.');
      const verifyMove = frame.cmd === 'personal_transfer'
        ? links.bindAgentMove(event.sender.id, LOCAL, gen, frame.args?.request, () => hosts.hosts, () => desktopEndpoint(remoteKey()))
        : undefined;
      const { folder, hmr: hmrProfile, ordinary } = await localSubmission(frame);
      verifyMove?.();
      if (hmrProfile) {
        if (event.sender.isDestroyed() || !fromUi(event)) return;
        line = JSON.stringify(frame);
      } else {
        if (printGrantMutations.has(frame.cmd)) {
          const entry = deckWindow(event);
          if (!entry) return;
          if (frame.cmd === 'print_grant_create') {
            if (typeof frame.args?.folder !== 'string' || !path.isAbsolute(frame.args.folder)) throw new Error('Choose an absolute workspace directory.');
            const folder = await fs.promises.realpath(frame.args.folder);
            frame.args.folder = path.toNamespacedPath(folder);
          }
          const choice = await dialog.showMessageBox(entry.win, printGrantConfirmation(frame));
          if (choice.response !== 1) throw new Error('Print grant change cancelled.');
          if (event.sender.isDestroyed() || !fromUi(event)) return;
        }
        const outgoing = ordinary ? frame : await attestFrame(frame, { dataDir: folder });
        verifyMove?.();
        if (event.sender.isDestroyed() || !fromUi(event)) return;
        line = JSON.stringify(outgoing);
      }
    } catch (error) {
      if (!event.sender.isDestroyed()) event.sender.send('daemon:line', hostId, gen, JSON.stringify({id:frame.id,err:error.message}));
      return;
    }
  }
  links.send(event.sender.id, hostId, gen, line,
    gitClick === true && frame.cmd === 'room_thread_git_action' && deckWindow(event)?.win.isFocused());
});
ipcMain.on('daemon:close', (event, hostId, gen) => { if (fromUi(event)) links.close(event.sender.id, hostId, gen); });

ipcMain.on('apex:smoke', (event) => { event.returnValue = fromUi(event) && smoke; });

/** What the Tauri app kept in its window's storage, read once for preload.cjs to copy over. */
let tauriItems = null;
ipcMain.on('apex:tauriStorage', (event) => {
  // A test's data folder never takes this Mac's; APEX_DECK_TAURI_HOME gives it a home to read instead.
  const home = dataDir ? env.APEX_DECK_TAURI_HOME : app.getPath('home');
  if (!channel.nightly && fromUi(event) && home) tauriItems ??= tauriStorage(home);
  event.returnValue = (fromUi(event) && tauriItems) || {};
});

// ------------------------------------------------------------ the shell's jobs
// What the person saves or opens lands on this machine, the one with the screen.

/** Every Deck window by BrowserWindow id: `{ win, host, browser, badge }`. */
const windows = new Map();
const badge = createBadge({ app, nativeImage, windows, popouts: () => popoutWindows.values() });
installApexDriver({
  ipcMain, deckWindow, windows,
  enabled: process.platform === 'darwin' && app.isPackaged && channel.name === 'stable' && !devUrl && !dataDir,
  // `npm run desktop:dev` opens the ApexDriver built from this checkout. The file isn't in a packaged app.
  ...(process.platform === 'darwin' && !app.isPackaged && devUrl ? (await import('./driverDev.mjs')).devLauncher({
    repo, page: devUrl, dataDir, binary: bin,
    ask: async entry => (await dialog.showMessageBox(entry.win, {
      type: 'question',
      message: 'Restart the dev backend?',
      detail: 'ApexDriver Dev needs the backend built from your newest code. Agents working in this dev build stop. The installed Apex Deck keeps running.',
      buttons: ['Restart and Open', 'Not Now'], defaultId: 0, cancelId: 1,
    })).response === 0,
    // A window that reconnected first may have started one while the old backend still held the data.
    restart: () => ensureLocal().catch(() => ensureLocal()),
  }) : {}),
});

// Generated code lives in a dedicated host/session, never in the chat renderer.
// Main admits only the independently verified runtime/policy registry tuple.
installGeneratedUI({ electron: { app, ipcMain, powerMonitor, session, WebContentsView, webContents }, deckWindow });

/** Handle `channel` only for a Deck window's own page; `run` gets that window first. */
function handle(channel, run) {
  ipcMain.handle(channel, (event, ...args) => {
    const entry = deckWindow(event);
    if (!entry) throw new Error('Not the Deck window.');
    return run(entry, ...args);
  });
}

const localVoice = new VoiceRuntimeManager({
  root: path.join(app.getPath('appData'), channel.APP_ID, 'voice'),
  source: app.isPackaged ? path.join(process.resourcesPath, 'voice-sidecar') : path.join(repo, 'voice-sidecar'),
  origins: ['app://deck', 'null', ...(devUrl ? [new URL(devUrl).origin] : [])],
  progress: (value) => { for (const {win} of windows.values()) win.webContents.send('voice:progress', value); },
  log: (line) => { fs.promises.appendFile(voiceLog(), `${new Date().toISOString()} [voice helper] ${line}\n`).catch(() => {}); },
});
handle('voice:status', () => localVoice.status());
handle('voice:install', () => localVoice.install());
handle('voice:cancelInstall', () => localVoice.cancelInstall());
handle('voice:start', ({win}) => {
  const id=win.webContents.id;
  win.webContents.once('destroyed', () => void localVoice.stop(id));
  return localVoice.start(id);
});
handle('voice:warm', () => localVoice.warm().catch(() => false));
handle('voice:stop', ({win}) => localVoice.stop(win.webContents.id));
app.on('will-quit', () => void localVoice.shutdown({ permanent: true }));
// Save each "[voice end]" / "[voice event]" line from Deck windows so dropped calls can be traced.
const voiceLog = () => path.join(app.getPath('userData'), 'voice-calls.log');
app.on('web-contents-created', (_event, contents) => {
  contents.on('console-message', (...args) => {
    if (!UI_ORIGINS.has(originOf(contents.getURL()))) return;
    const message = String(args[0]?.message ?? args[2] ?? '');
    if (!/^\[voice (?:end|event|meta (?:end|event))\]/.test(message)) return;
    fs.promises.appendFile(voiceLog(), `${new Date().toISOString()} ${message}\n`).catch(() => {});
  });
});
app.whenReady().then(() => {
  for (const [blocked, restored] of [['suspend', 'resume'], ['lock-screen', 'unlock-screen'], ['user-did-resign-active', 'user-did-become-active']]) {
    powerMonitor.on(blocked, () => { viewerBlocks.add(blocked); viewer.stop(); });
    powerMonitor.on(restored, () => viewerBlocks.delete(blocked));
  }
  powerMonitor.on('suspend', () => {
    for (const {win} of windows.values()) win.webContents.send('voice:suspend');
    void localVoice.shutdown();
  });
  const isDeckContents = (contents) => [...windows.values(), ...popoutWindows.values()].some(e => e.win.webContents === contents);
  session.defaultSession.setPermissionRequestHandler((contents, permission, callback, details) => {
    const trusted = isTrustedUiPermissionRequest({
      isDeckWindow: isDeckContents(contents),
      contentsUrl: contents.getURL(),
      details,
      uiOrigins: UI_ORIGINS,
    });
    // Copy buttons (worktree paths, thread Copy ›) write through navigator.clipboard, which asks here.
    if (trusted && permission === 'clipboard-sanitized-write') { callback(true); return; }
    const audioOnly = permission === 'media' && details.mediaTypes?.includes('audio') && !details.mediaTypes?.includes('video');
    if (!trusted || !audioOnly) { callback(false); return; }
    if (process.platform === 'darwin') void systemPreferences.askForMediaAccess('microphone').then(callback).catch(() => callback(false));
    else callback(true);
  });
  session.defaultSession.setPermissionCheckHandler((contents, permission, requestingOrigin, details) => allowPermissionCheck({
    isDeckWindow: Boolean(contents && isDeckContents(contents)),
    contentsUrl: contents?.getURL?.() ?? '',
    permission,
    requestingOrigin,
    details,
    uiOrigins: UI_ORIGINS,
  }));
  session.defaultSession.setDisplayMediaRequestHandler((request, callback) => {
    const isDeckMainFrame = Boolean(
      request?.frame &&
      [...windows.values(), ...popoutWindows.values()].some((e) => e.win.webContents.mainFrame === request.frame),
    );
    const trusted = isTrustedDisplayMediaRequest({
      isDeckWindow: isDeckMainFrame,
      contentsUrl: request?.frame?.url ?? '',
      request,
      uiOrigins: UI_ORIGINS,
    });
    if (!trusted) {
      callback({});
      return;
    }
    // macOS 15+ uses the native system picker when useSystemPicker is enabled.
    // Never silently auto-select a display source if the native picker is unavailable.
    callback({});
  }, { useSystemPicker: true });
  session.defaultSession.webRequest.onBeforeSendHeaders(
    { urls: ['https://www.youtube-nocookie.com/embed/*', 'https://www.youtube.com/embed/*'] },
    (details, callback) => {
      const current = details.requestHeaders.Referer ?? details.requestHeaders.referer ?? '';
      const referer = youtubeEmbedReferer(details.url, current, UI_ORIGINS);
      if (referer) {
        const requestHeaders = { ...details.requestHeaders, Referer: referer };
        delete requestHeaders.referer;
        callback({ requestHeaders });
        return;
      }
      callback({ requestHeaders: details.requestHeaders });
    },
  );
});

// The real clipboard, so a copy never depends on the page's clipboard permission. Smoke runs keep their stand-in.
handle('clipboard:write', (_entry, text) => {
  if (typeof text !== 'string' || process.env.APEX_DECK_SMOKE) throw new Error('Clipboard unavailable.');
  clipboard.writeText(text);
});

handle('connection:current', async ({ host }) => {
  const remote = remoteHost(host);
  if (remote) return { id: remote.id, name: remote.name, remote: true, owned: false };
  const daemon = await ensureLocal().catch(() => null);
  return { id: LOCAL, name: LOCAL_NAME, remote: false, owned: daemon?.owned ?? true };
});

/** Settings → Machines → Phones: the daemon's live phone-connection switch. */
handle('remote:get', async () => {
  const daemon = await ensureLocal();
  const info = await callDaemon(daemon.socket, 'remote_info', {});
  return { on: info?.enabled === true, owned: true };
});
handle('remote:set', async (_entry, on) => {
  const daemon = await ensureLocal();
  const info = await setPhoneConnections({
    enabled: on === true,
    call: (cmd, args) => callDaemon(daemon.socket, cmd, args),
  });
  return { on: info?.enabled === true, owned: true };
});

handle('shell:pickPath', async ({ win }, kind, title) => {
  const picked = await dialog.showOpenDialog(win, {
    title: String(title || ''),
    properties: [kind === 'directory' ? 'openDirectory' : 'openFile', 'createDirectory'],
  });
  return picked.canceled ? null : (picked.filePaths[0] ?? null);
});

handle('shell:saveFile', async ({ win }, name, contents) => {
  const picked = await dialog.showSaveDialog(win, { defaultPath: path.join(app.getPath('downloads'), safeName(name)) });
  if (picked.canceled || !picked.filePath) return null;
  await fs.promises.writeFile(picked.filePath, String(contents));
  return picked.filePath;
});

handle('shell:exportFile', async (_entry, name, contents) => {
  try {
    return writeNew(app.getPath('downloads'), name, String(contents));
  } catch (e) {
    throw new Error(`Could not save the export: ${e.message}`);
  }
});

handle('shell:exportPdf', async (_entry, name, html) => {
  const documentUrl = `data:text/html;charset=utf-8,${encodeURIComponent(String(html ?? ''))}`;
  const partition = `pdf-export-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
  const ses = session.fromPartition(partition);
  const block = (details, callback) => callback({ cancel: !pdfRequestAllowed(details.url, documentUrl) });
  ses.webRequest.onBeforeRequest(block);
  ses.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
  ses.setPermissionCheckHandler(() => false);
  const win = new BrowserWindow({
    show: false,
    webPreferences: {
      devTools: !app.isPackaged,
      partition,
      javascript: false,
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
      webSecurity: true,
    },
  });
  const contents = win.webContents;
  const stopNav = (event) => event.preventDefault();
  contents.setWindowOpenHandler(() => ({ action: 'deny' }));
  contents.on('will-navigate', stopNav);
  contents.on('will-redirect', stopNav);
  contents.on('will-attach-webview', stopNav);
  ses.on('will-download', stopNav);
  const job = beginPdfExport();
  try {
    const printed = await new Promise((resolve, reject) => {
      job.arm(30_000, () => {
        if (!win.isDestroyed()) win.destroy();
        reject(new Error('Making the PDF took too long.'));
      });
      win.loadURL(documentUrl).then(() => contents.printToPDF({
        printBackground: true,
        pageSize: pdfPageSize(app.getLocale()),
        margins: { marginType: 'none' },
      })).then(resolve, reject);
    });
    if (!job.commit()) throw new Error('Making the PDF took too long.');
    return writeNew(app.getPath('downloads'), name, Buffer.from(printed));
  } finally {
    job.abort();
    if (!win.isDestroyed()) win.destroy();
  }
});

handle('shell:exportDesign', async (_entry, name, html, format, width, height) => {
  const bytes = await renderDesignExport(html, format, width, height);
  return writeNew(app.getPath('downloads'), name, bytes);
});

handle('shell:openArtifact', async (_entry, name, contents) => {
  // Opened in its default app, outside the sandbox; kept apart from Downloads.
  const file = writeNew(path.join(app.getPath('userData'), 'exports'), name, String(contents));
  const problem = await shell.openPath(file);
  if (problem) throw new Error(problem);
});

handle('shell:openExternal', async (_entry, url) => openExternally(url));

// Finance → Link a bank: Plaid's sign-in in its own locked-down window (desktop/bankSignIn.mjs).
const bankSignIn = createBankSignIn({ electron: { BrowserWindow, session }, randomId: () => crypto.randomBytes(12).toString('hex') });
handle('finance:openBankSignIn', (entry, url) => bankSignIn.open(String(url ?? ''), entry.win));

/** The most a dropped file sent to another machine may be. */
const SEND_LIMIT = 20 * 1024 * 1024;

handle('shell:snapshotDrop', async (_entry, file) => snapshotFile(String(file), SEND_LIMIT));

handle('shell:readLocalFile', async (_entry, host, file) => {
  // Only for sending a dropped file to another machine.
  const remote = remoteHost(host);
  if (!remote) throw new Error(`${LOCAL_NAME} reads its own files.`);
  const info = await fs.promises.stat(String(file));
  if (info.isDirectory()) throw new Error(`Folders can't be sent to ${remote.name}; drop the files in it instead.`);
  if (info.size > SEND_LIMIT) throw new Error(`${path.basename(String(file))} is over 20 MB, too large to send to ${remote.name}.`);
  return fs.promises.readFile(String(file));
});

handle('connection:list', async () => hostList());
handle('connection:add', async (_entry, host) => {
  assertSavable(hostsFile());
  const valid = validHost(host ?? {}, hosts.hosts.map((h) => h.name));
  const next = { ...hosts, hosts: [...hosts.hosts, { id: `h-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`, ...valid }] };
  saveHosts(hostsFile(), next);
  hosts = next;
  Menu.setApplicationMenu(menu());
  return hostList();
});
/** Say hello at candidate SSH settings; nothing else runs there. */
const connectionKnownHosts = () => path.join(app.getPath('userData'), 'ssh_known_hosts');
const remoteKey = () => desktopKey(app.getPath('userData'));
function openRemoteHost(host, handlers, contentsId) {
  if (host.transport === 'paired') return pairedLink(bin, remoteKey(), host, handlers);
  const openSsh = callbacks => savedSshLink({ ...host, knownHostsFile: connectionKnownHosts() }, callbacks);
  if (process.platform !== 'darwin' || !app.isPackaged) return openSsh(handlers);
  return sshControlLink({
    handlers, openSsh,
    current: () => remoteHost(host.id),
    device: () => desktopEndpoint(remoteKey()),
    pair: (link, receive) => remotePipe(bin, remoteKey(), { op: 'pair', link, label: 'This Mac · Apex Deck desktop' }, receive),
    openPaired: (target, callbacks, signal) => pairedLink(bin, remoteKey(), target, callbacks, signal),
    focused: () => {
      const contents = webContents.fromId(contentsId);
      return !!contents && !!BrowserWindow.fromWebContents(contents)?.isFocused();
    },
    confirm: async saved => {
      const contents = webContents.fromId(contentsId);
      const win = contents && BrowserWindow.fromWebContents(contents);
      if (!win?.isFocused()) return false;
      const choice = await dialog.showMessageBox(win, {
        type: 'question', buttons: ['Cancel', 'Enable Control'], cancelId: 0, defaultId: 0,
        message: `Enable Control for this Mac on ${saved.ssh}?`,
        detail: 'Deck will use your saved SSH connection to pair this Mac with full access to all threads and run the requested action. You can revoke access on the host under Machines.',
      });
      return choice.response === 1;
    },
  });
}
const folders = installMachineService({
  selection: process.platform === 'darwin' && app.isPackaged ? createTextEditSelection({
    open: async handlers => socketLink((await ensureLocal()).socket, handlers),
    attest: authorizeLocal,
  }) : null,
  app, Menu, Tray, dialog, safeStorage, powerMonitor, handle, route: remoteHost,
  open: (host, handlers, signal) => pairedLink(bin, remoteKey(), host, handlers, signal),
  localId: async signal => checkWelcome(undefined, await probeWelcome(
    async handlers => socketLink((await ensureLocal()).socket, handlers), { signal })),
  showWindow: () => {
    if (finishing || systemQuitting) return;
    const entry = windows.values().next().value;
    if (entry) front(entry); else createWindow(LOCAL);
  },
  onIdle: () => {
    if (!windows.size && !unsavedFile(unsavedEdits, openWindow) && !systemQuitting && !folders.background()) void finishQuit();
  },
});
const probeHost = (host, signal) => probeWelcome((handlers) => sshLink({ ...host, knownHostsFile: connectionKnownHosts() }, handlers), { signal });
const hostPairings = new Map();
function hostPairing(entry) {
  let pairing = hostPairings.get(entry);
  if (pairing) return pairing;
  pairing = createHostPairing({
    open: (link, onEvent, options) => {
      const trimmed = typeof link === 'string' ? link.trim().replace(/^apexdeck-dev:\/\/pair\?p=/, 'apexdeck://pair?p=') : '';
      if (!trimmed || trimmed.length > 16384 || (!trimmed.startsWith('apexdeck://pair?p=') && !trimmed.startsWith('apexdeck-nightly://pair?p='))) {
        throw new Error('Paste an Apex Deck pairing invitation.');
      }
      return remotePipe(
        bin,
        remoteKey(),
        { op: 'pair', link: trimmed, label: `${LOCAL_NAME} · Apex Deck desktop`, ...(options?.allowCustomRelay === true ? { allowCustomRelay: true } : {}) },
        onEvent,
      );
    },
    verify: async (made, signal) => checkWelcome(made.hostId, await probeWelcome(handlers => pairedLink(bin, remoteKey(), made, handlers, signal))),
    save: (made, id) => {
      const host = pairedHost(made, hosts.hosts, id);
      const next = { ...hosts, hosts: [...hosts.hosts, host] };
      saveHosts(hostsFile(), next); hosts = next;
      Menu.setApplicationMenu(menu());
      return hostList();
    },
  });
  hostPairings.set(entry, pairing);
  entry.win.once('closed', () => { pairing.cancel(); hostPairings.delete(entry); });
  entry.win.webContents.on('did-start-navigation', (_event, _url, _inPlace, mainFrame) => { if (mainFrame) pairing.cancel(); });
  return pairing;
}
handle('connection:pairStart', async (entry, link, options) => {
  assertSavable(hostsFile());
  hostPairing(entry).start(link, options);
});
handle('connection:pairStatus', async entry => hostPairing(entry).status());
handle('connection:pairCancel', async entry => hostPairing(entry).cancel());
const connectionSetups = new Map();
function connectionSetup(entry) {
  let setup = connectionSetups.get(entry);
  if (setup) return setup;
  setup = createConnectionSetup({
    sshOptions: ['-o', `GlobalKnownHostsFile="${connectionKnownHosts().replace(/\\/g, '/').replace(/"/g, '\\"')}" /etc/ssh/ssh_known_hosts /etc/ssh/ssh_known_hosts2`],
    async remember(line) { await fs.promises.appendFile(connectionKnownHosts(), line, { mode: 0o600 }); },
    async verify(host, signal) {
      const welcome = await probeHost(host, signal);
      return { daemonHostId: checkWelcome(undefined, welcome) };
    },
    async save(host) {
      const valid = validHost(host, hosts.hosts.map(h => h.name));
      if (hosts.hosts.some(h => h.daemonHostId === host.daemonHostId)) throw new Error('This machine is already saved under another host.');
      const next = { ...hosts, hosts: [...hosts.hosts, { ...valid, daemonHostId: host.daemonHostId, id: `h-${crypto.randomUUID()}` }] };
      saveHosts(hostsFile(), next);
      hosts = next;
      Menu.setApplicationMenu(menu());
      return hostList();
    },
  });
  connectionSetups.set(entry, setup);
  entry.win.once('closed', () => { setup.dispose(); connectionSetups.delete(entry); });
  return setup;
}
handle('connection:setupCheck', async (entry, fields) => {
  assertSavable(hostsFile());
  const setup = connectionSetup(entry);
  setup.dispose();
  return setup.check(fields);
});
handle('connection:setupTrust', async (entry, ticket) => {
  assertSavable(hostsFile());
  return connectionSetup(entry).trust(ticket);
});
handle('connection:setupFinish', async (entry, ticket) => {
  assertSavable(hostsFile());
  return connectionSetup(entry).finish(ticket);
});
handle('connection:setupCancel', async (entry) => connectionSetup(entry).dispose());
/** Edit connection's Test: which daemon answers at these settings. Saves nothing. */
handle('connection:check', async (_entry, fields) => {
  const valid = validHost({ name: 'check', ...(fields ?? {}) }, []);
  const welcome = await probeHost(valid);
  return { daemonHostId: checkWelcome(undefined, { protocol: 1, ...welcome }), version: typeof welcome?.version === 'string' ? welcome.version : null };
});
/**
 * Edit connection's Save. A new address or command is probed first, and the
 * edit is applied to the hosts saved when the probe returns, so a rename,
 * removal or second edit made meanwhile is never overwritten.
 */
handle('connection:update', async (_entry, id, fields) => {
  try { assertSavable(hostsFile()); }
  catch (e) { return { ok: false, reason: 'invalid', words: e.message }; }
  const host = remoteHost(id);
  if (!host) return { ok: false, reason: 'changed', words: 'There is no such server.' };
  if (host.transport === 'paired') return { ok: false, reason: 'invalid', words: 'This host uses a paired connection. Remove it and pair again to change its connection.' };
  const before = { name: host.name, ssh: host.ssh, command: host.command, port: host.port, sshOs: host.sshOs };
  let valid;
  try { valid = validHost({ ...fields, sshOs: host.sshOs }, hosts.hosts.filter((h) => h.id !== id).map((h) => h.name)); }
  catch (e) { return { ok: false, reason: 'invalid', words: e.message }; }
  let probed = null;
  if (valid.ssh !== host.ssh || valid.command !== host.command || valid.port !== host.port) {
    try { probed = await probeHost(valid); }
    catch (e) { return { ok: false, reason: 'unreachable', words: `Couldn't reach ${valid.ssh}: ${e.message} Nothing is saved until Deck can check that it is the same machine.` }; }
  }
  try {
    const next = applyHostUpdate(hosts, id, fields, { before, probed });
    saveHosts(hostsFile(), next);
    hosts = next;
    Menu.setApplicationMenu(menu());
    return { ok: true, hosts: hostList() };
  } catch (e) {
    return { ok: false, reason: e.code ?? 'invalid', words: e.message };
  }
});
handle('connection:references', async (entry, ids) => {
  if (!Array.isArray(ids) || ids.some(id => typeof id !== 'string')) throw new Error('Invalid workspace host references.');
  entry.references = [...new Set(ids)];
});
handle('connection:remove', async (entry, id) => {
  knownHost(id);
  await ensureLocal();
  const file = path.join(await dataFolder(bin, dataDir), 'saved-chats-v1', 'session.json');
  let session;
  try { session = JSON.parse(await fs.promises.readFile(file, 'utf8')); }
  catch (error) { if (error.code === 'ENOENT') session = { workspaces: [] }; else throw new Error('Could not read the saved workspace list; the server was kept.'); }
  assertHostUnused(id, session, entry.references);
  const next = { ...hosts, hosts: hosts.hosts.filter(h => h.id !== id), last: LOCAL, windows: [LOCAL] };
  const changes = [];
  try {
    changes.push(projects?.prepareRemoval(id));
    changes.push(folders?.prepareRemoval(id));
    saveHosts(hostsFile(), next);
  } catch (error) {
    let lost = false;
    for (const change of changes) {
      try { change?.rollback(); }
      catch { change.commit(); lost = true; }
    }
    if (lost) throw new Error('The server was kept. Some Alfred links could not be restored. Check folder and project access in Alfred.');
    throw error;
  }
  hosts = next;
  for (const change of changes) change?.commit();
  links.removeHost(id);
  Menu.setApplicationMenu(menu());
  return hostList();
});

/** The app icon's count: what every window is waiting on. */
handle('shell:setBadge', async (entry, count) => {
  entry.badge = Math.max(0, Number(count) || 0);
  badge.update();
});

handle('shell:attention', async ({ win }, critical) => {
  if (process.platform === 'darwin') app.dock?.bounce(critical ? 'critical' : 'informational');
  else win.flashFrame(true);
});

handle('shell:startupFolders', async () => startupFolders(process.argv, app.isPackaged, (folder) => {
  try {
    return fs.statSync(folder).isDirectory();
  } catch {
    return false;
  }
}));

// ------------------------------------------------------------ quitting

/** Set once quitting is under way. */
let finishing = false;

/** Quit now: the person chose to, nothing was running, the window never answered, or the system is logging out. */
let projects;
async function finishQuit() {
  if (finishing) return;
  finishing = true;
  viewer.stop();
  folders?.shutdown();
  projects?.shutdown();
  gate.confirm();
  // app.exit() skips will-quit; stop the voice helper on this path too.
  await localVoice.shutdown({ permanent: true });
  // Sign-ins in the docked browser last: app.exit doesn't wait for Chromium to save them.
  await flushProfile();
  // The daemon Deck started ends with it; a daemon it found, or the LaunchAgent, goes on.
  if (local?.owned) await local.stop();
  app.exit(0);
}

/**
 * A window that never answered can't ask about its unsaved edits, so ask here;
 * false keeps Deck open. Logging out never comes this way: it is never held.
 */
function quitUnanswered() {
  const file = unsavedFile(unsavedEdits, openWindow);
  if (file && dialog.showMessageBoxSync({
    type: 'warning',
    message: 'Quit and lose unsaved changes?',
    detail: `${file} has changes that haven't been saved.`,
    buttons: ['Quit', 'Cancel'],
    defaultId: 1,
    cancelId: 1,
  }) !== 0) return false;
  void finishQuit();
}

const gate = new QuitGate({ letThrough: quitUnanswered });

/**
 * Hold a close or quit and ask a window; false when nothing holds it. Quitting
 * asks `entry`, else the window holding unsaved edits (it asks about its own),
 * else a window on this Mac (its work is what stops), else the one in front.
 * Edits that window can't ask about stop it before any question.
 */
function askToQuit(entry) {
  if (gate.confirmed) return false;
  const all = [...windows.values()];
  const asked = entry ?? all.find((e) => unsavedEdits.has(e.win.id)) ?? all.find((e) => e.host === LOCAL) ?? windows.get(BrowserWindow.getFocusedWindow()?.id) ?? all[0];
  const blocked = asked && editsBlockingQuit(asked.win.id);
  if (blocked) {
    void dialog.showMessageBox(asked.win, { type: 'warning', message: "Deck didn't quit", detail: blocked });
    return true;
  }
  const request = gate.request();
  if (asked && !asked.win.isDestroyed()) asked.win.webContents.send('quit-requested', request);
  return true;
}

/** Each Deck window's file with unsaved edits, by window id. Quitting with app.exit skips the editor's unload warning. */
const unsavedEdits = new Map();
handle('updates:unsavedEdit', async ({ win }, file) => {
  if (typeof file === 'string' && file) unsavedEdits.set(win.id, file.slice(0, 200));
  else unsavedEdits.delete(win.id);
});
const openWindow = (id) => windows.has(id) || popoutWindows.has(id);
/** Why window `asking` can't quit Deck yet: another open window, pop-outs included, holds unsaved edits. */
const editsBlockingQuit = (asking) => editsElsewhere(unsavedEdits, asking, openWindow);

handle('shell:quitHeard', async (_entry, request) => gate.heard(Number(request)));
// The asking window has already asked about its own unsaved edits and stopping work.
handle('shell:quitApp', async ({ win }) => {
  const blocked = editsBlockingQuit(win.id);
  if (blocked) throw new Error(blocked);
  await finishQuit();
});

// ------------------------------------------------------------ updates
// Checks and downloads run here (updater.mjs); the window shows them and asks
// before "Restart to update", which quits only once the broker has queued it.

/** A command's output, or a rejection with what it printed. */
const runCommand = (command, args, { stdoutOnly = false, ...options } = {}) => new Promise((resolve, reject) => {
  execFile(command, args, { encoding: 'utf8', maxBuffer: 4 << 20, ...options }, (error, stdout, stderr) => {
    if (error) reject(new Error(String(stderr || error.message).trim()));
    else resolve(stdoutOnly ? stdout : `${stdout}${stderr}`);
  });
});

/** Null until the app is ready; the window asks again when it hears `updates:changed`. */
let updater = null;

/** The options that differ on Windows: its feed, its signature check and its installer. */
async function windowsUpdates() {
  const signer = app.isPackaged ? await windowsSigner(runCommand, process.execPath) : null;
  const installed = path.join(process.env.ProgramW6432 ?? process.env.ProgramFiles ?? '', channel.PRODUCT, `${channel.PRODUCT}.exe`);
  const verify = windowsVerifier({ run: runCommand, signer });
  const resultFile = path.join(app.getPath('userData'), 'windows-update-result.json');
  return {
    protectedCopy: process.execPath.toLowerCase() === installed.toLowerCase(),
    team: signer?.subject ?? null,
    options: {
      feedUrl: WINDOWS_FEED_URL,
      extension: '.exe',
      resultFile,
      verify,
      requestInstall: windowsInstaller({ launch: windowsLauncher(spawn), verify, resultFile, app: process.execPath }),
    },
  };
}

async function startUpdates() {
  const onWindows = process.platform === 'win32';
  const running = bundlePath(app.getAppPath());
  const signed = app.isPackaged && process.platform === 'darwin';
  const win32 = onWindows ? await windowsUpdates() : null;
  const team = win32 ? win32.team : signed ? teamFrom(await runCommand('/usr/bin/codesign', ['-d', '--verbose=2', running]).catch(() => '')) : null;
  const folder = path.join(app.getPath('cache'), channel.PROFILE_ID, 'updates');
  const fetchWithNet = (url, init) => net.fetch(url, init);
  updater = new Updater({
    current: app.getVersion(),
    arch: process.arch,
    osVersion: process.getSystemVersion(),
    cacheDir: path.join(folder, 'downloads'),
    stateFile: path.join(app.getPath('userData'), 'updates.json'),
    disabled: disabledReason({ packaged: app.isPackaged, platform: process.platform, dataDir, smoke, protectedCopy: win32 ? win32.protectedCopy : signed && isProtectedCopy(running), team }),
    fetchJson: fetchManifest(fetchWithNet),
    download: fetchDownload(fetchWithNet),
    verify: packageVerifier({ run: runCommand, team, scratch: path.join(folder, 'checks') }),
    requestInstall: (ready) => requestUpdate(ready),
    ...win32?.options,
    onChange: (status) => {
      for (const { win } of windows.values()) if (!win.isDestroyed()) win.webContents.send('updates:changed', status);
    },
  });
  updater.start();
  for (const { win } of windows.values()) if (!win.isDestroyed()) win.webContents.send('updates:changed', updater.status());
}

handle('updates:status', async () => updater?.status() ?? null);
handle('updates:check', async () => updater?.check({ manual: true }) ?? null);
handle('updates:later', async () => updater?.later());
handle('updates:dismissResult', async () => updater?.dismissResult());
// The asking window has already asked about its own unsaved edits and stopping
// work, and saved its session; edits in any other window, pop-outs included, stop the restart.
handle('updates:restart', async ({ win }) => {
  if (!updater) throw new Error('Updates are still starting.');
  const blocked = editsBlockingQuit(win.id);
  if (blocked) throw new Error(blocked);
  await updater.restart();
  void finishQuit();
});

// ------------------------------------------------------------ the docked browser

const BOUNDS = (b) => ({ x: Math.round(Number(b?.x) || 0), y: Math.round(Number(b?.y) || 0), width: Math.max(0, Math.round(Number(b?.width) || 0)), height: Math.max(0, Math.round(Number(b?.height) || 0)) });
handle('browser:show', async ({ browser }, pane, bounds, url) => browser.show(String(pane), BOUNDS(bounds), String(url ?? '')));
handle('browser:hide', async ({ browser }, pane, snapshot) => browser.hide(String(pane), Boolean(snapshot)));
handle('browser:navigate', async ({ browser }, pane, url) => browser.navigate(String(pane), String(url)));
handle('browser:reload', async ({ browser }, pane) => browser.reload(String(pane)));
handle('browser:back', async ({ browser }, pane) => browser.back(String(pane)));
handle('browser:forward', async ({ browser }, pane) => browser.forward(String(pane)));
handle('browser:close', async ({ browser }, pane) => browser.close(String(pane)));
let siteAnswers = null;
const sites = () => (siteAnswers ??= siteMemory(path.join(app.getPath('userData'), 'browser-sites.json')));
handle('browser:sitePermissions', async () => sites().list());
handle('browser:forgetSitePermission', async (_entry, origin, kind) => sites().forget(String(origin), String(kind)));
ipcMain.on('browser:bounds', (event, pane, bounds) => {
  deckWindow(event)?.browser.bounds(String(pane), BOUNDS(bounds));
});

/** The Deck window in front, or any. */
const frontWindow = () => windows.get(BrowserWindow.getFocusedWindow()?.id) ?? [...windows.values()].at(-1) ?? null;

// Keep a single owner across menu rebuilds and windows. Never route these
// local decisions through a renderer, remote server or a fallback window.
const localAlfred = app.isPackaged && !smoke && !devUrl && !plan.protectedSubmissionError
  && (process.platform === 'linux' ? plan.scope?.role === 'app' : !dataDir && plan.kind === 'run')
  ? enrollmentMenu({
    focused: () => windows.get(BrowserWindow.getFocusedWindow()?.id)?.win,
    open: async win => createAlfredEnrollment(win, plan.scope?.role === 'app' ? plan.dataDir : await dataFolder(bin, dataDir)),
    dialog,
  }) : [];

function menu() {
  const toWindow = (action) => () => frontWindow()?.win.webContents.send('menu', action);
  const checkForUpdates = () => {
    void updater?.check({ manual: true });
    toWindow('updates')();
  };
  const mac = process.platform === 'darwin';
  return Menu.buildFromTemplate([
    ...(mac ? [{
      label: app.name,
      submenu: [
        { role: 'about' },
        {
          label: 'Check for Updates…',
          click: checkForUpdates,
        },
        { type: 'separator' },
        { label: 'Settings…', accelerator: 'CmdOrCtrl+,', click: toWindow('settings') },
        { type: 'separator' },
        { role: 'services' },
        { type: 'separator' },
        { role: 'hide' },
        { role: 'hideOthers' },
        { role: 'unhide' },
        { type: 'separator' },
        { role: 'quit' },
      ],
    }] : process.platform === 'win32' ? [{
      label: 'File',
      role: 'fileMenu',
      submenu: [
        { label: 'Settings…', accelerator: 'Ctrl+Shift+,', click: toWindow('settings') },
        { type: 'separator' },
        { role: 'quit' },
      ],
    }] : []),
    {
      label: 'Edit',
      submenu: [
        { role: 'undo' }, { role: 'redo' }, { type: 'separator' },
        { role: 'cut' }, { role: 'copy' }, { role: 'paste' }, { role: 'pasteAndMatchStyle' }, { role: 'delete' }, { role: 'selectAll' },
      ],
    },
    {
      label: 'View',
      submenu: [
        ...(mac || process.platform === 'win32' ? [{
          label: viewer.active() ? 'Stop sharing Alfred' : 'Share Alfred…',
          click: () => viewer.active() ? viewer.stop() : void viewer.start(windows.get(BrowserWindow.getFocusedWindow()?.id)?.win),
        }, { type: 'separator' }] : []),
        { role: 'reload' }, ...(!app.isPackaged ? [{ role: 'toggleDevTools' }] : []), { type: 'separator' },
        { role: 'resetZoom' }, { role: 'zoomIn' }, { role: 'zoomOut' }, { type: 'separator' }, { role: 'togglefullscreen' },
      ],
    },
    { label: 'Servers', submenu: [{ label: 'Manage Servers…', click: toWindow('hosts') }, ...localAlfred] },
    { role: 'windowMenu' },
    ...(process.platform === 'win32' ? [{
      label: 'Help',
      role: 'help',
      submenu: [
        { role: 'about' },
        {
          label: 'Check for Updates…',
          click: checkForUpdates,
        },
      ],
    }] : []),
  ]);
}

function openExternally(url) {
  try {
    if (['http:', 'https:'].includes(new URL(url).protocol)) void shell.openExternal(url);
  } catch {
    // Not a URL; nothing to open.
  }
}

/** Guard a Deck window's navigation, child frames, webviews and popups. */
function guardDeckWebContents(contents) {
  contents.on('will-attach-webview', (event) => event.preventDefault());
  // The UI never navigates away from itself; links from Deck open in the browser.
  contents.on('will-navigate', (event, url) => {
    if (UI_ORIGINS.has(originOf(url))) return;
    event.preventDefault();
    if (allowMainNavigationExternal({ url, initiator: event.initiator, mainFrame: contents.mainFrame, uiOrigins: UI_ORIGINS })) {
      openExternally(url);
    }
  });
  contents.on('will-frame-navigate', (details) => {
    if (details.isMainFrame) return;
    const decision = decideFrameNavigation({
      url: details.url,
      isMainFrame: false,
      isTopLevelSubframe: details.frame?.parent === contents.mainFrame,
      uiOrigins: UI_ORIGINS,
    });
    if (decision !== 'allow') details.preventDefault();
  });
  contents.setWindowOpenHandler((details) => {
    if (allowWindowOpenExternal({ url: details.url, referrerUrl: details.referrer?.url, uiOrigins: UI_ORIGINS })) {
      openExternally(details.url);
    }
    return { action: 'deny' };
  });
}

/** A Deck window on host `host`, a step down and right of `beside` when given. */
function createWindow(host, beside) {
  const near = beside && !beside.win.isDestroyed() ? beside.win.getBounds() : null;
  const win = new BrowserWindow({
    width: near?.width ?? 1400,
    height: near?.height ?? 900,
    ...(near ? { x: near.x + 28, y: near.y + 28 } : {}),
    minWidth: 900,
    minHeight: 600,
    title: channel.PRODUCT,
    ...(process.platform === 'darwin' ? { titleBarStyle: 'hiddenInset' } : {}),
    show: !smoke,
    webPreferences: {
      devTools: !app.isPackaged,
      preload: path.join(here, 'preload.cjs'),
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
      nodeIntegrationInSubFrames: false,
    },
  });
  // Keep the window's own name rather than the page's.
  win.on('page-title-updated', (event) => event.preventDefault());
  guardDeckWebContents(win.webContents);
  const browser = dockedBrowser({
    memory: sites(),
    win,
    send: (channel, ...args) => { if (!win.isDestroyed()) win.webContents.send(channel, ...args); },
    downloads: () => app.getPath('downloads'),
  });
  const entry = { win, host: LOCAL, browser, badge: 0, references: null };
  windows.set(win.id, entry);
  badge.attach(win);
  // The window reloading takes the pages down with it; it shows them again as it comes back.
  win.webContents.on('did-start-navigation', (details, _url, inPlace, mainFrame) => {
    if ((details.isMainFrame ?? mainFrame) && !(details.isSameDocument ?? inPlace)) browser.hideAll();
  });
  // Closing the last window asks it first, like Quit. Any other just closes:
  // its host's work goes on, there or in this Mac's daemon.
  win.on('close', (event) => {
    if (folders?.background() && !unsavedFile(unsavedEdits, openWindow) && !gate.confirmed) return;
    if (windows.size === 1 && askToQuit(entry)) event.preventDefault();
  });
  win.on('closed', () => {
    browser.closeAll();
    closePopoutsOf(win.id);
    windows.delete(win.id);
    if (!gate.confirmed && windows.size > 0) {
      badge.update();
      Menu.setApplicationMenu(menu());
    }
  });
  // Unsaved edits in the file editor ask the page to stay open. Electron blocks it
  // silently unless the app answers, so ask here.
  win.webContents.on('will-prevent-unload', (event) => {
    const choice = dialog.showMessageBoxSync(win, {
      type: 'warning',
      message: 'Discard unsaved changes?',
      detail: "A file you're editing has changes that haven't been saved.",
      buttons: ['Leave', 'Stay'],
      defaultId: 1,
      cancelId: 1,
    });
    if (choice === 0) event.preventDefault();
  });
  win.on('focus', () => Menu.setApplicationMenu(menu()));
  if (smoke) {
    // On screen, so pages can be captured, but invisible, click-through and
    // never focused, so a smoke run doesn't get in the way.
    win.setOpacity(0);
    win.setIgnoreMouseEvents(true);
    win.showInactive();
  }
  void win.loadURL(devUrl || 'app://deck/');
  return entry;
}

/** External views stay separate from Deck owners, badges and quit prompts. */
const popoutWindows = new Map();
const popoutLayout = new PopoutLayoutStore(path.join(app.getPath('userData'), 'popout-layout.json'));
let popoutLayoutRestored = false;
/** What the owner handed each pop-out, by token from its `?popout=` query. */
const popoutSnapshots = new Map();

/** A pop-out token looks like 32 hex characters. */
const validToken = (token) => typeof token === 'string' && /^[0-9a-f]{32}$/.test(token);

/** Where a pop-out opens: where it was dropped, else centred on a screen the Deck window isn't on. */
function popoutBounds(ownerEntry, bounds) {
  const wanted = bounds && Number.isFinite(bounds.width) && Number.isFinite(bounds.height) && bounds.width > 0 && bounds.height > 0
    ? { x: Math.round(bounds.x ?? 0), y: Math.round(bounds.y ?? 0), width: Math.round(bounds.width), height: Math.round(bounds.height) }
    : null;
  if (wanted) return fitPopoutBounds(wanted, [screen.getPrimaryDisplay(), ...screen.getAllDisplays()].map(d => d.workArea));
  const owner = !ownerEntry.win.isDestroyed() ? ownerEntry.win.getBounds() : null;
  const displays = screen.getAllDisplays();
  const here = owner ? screen.getDisplayMatching(owner) : screen.getPrimaryDisplay();
  const elsewhere = displays.find((d) => d.id !== here.id) ?? here;
  const width = 760;
  const height = 560;
  return {
    x: elsewhere.bounds.x + Math.max(0, Math.round((elsewhere.bounds.width - width) / 2)),
    y: elsewhere.bounds.y + Math.max(0, Math.round((elsewhere.bounds.height - height) / 2)),
    width,
    height,
  };
}

/**
 * Open one pane or side-panel tab in its own window. The owner stays the only
 * saver of layout and session; the pop-out is a view that sends actions back.
 */
function createPopout(ownerEntry, snapshot, bounds) {
  if (!snapshot || !['pane', 'tab', 'assistant'].includes(snapshot.kind) || typeof snapshot.id !== 'string' || typeof snapshot.title !== 'string') {
    throw new Error('That pop-out has nothing to show.');
  }
  const float = snapshot.kind === 'assistant';
  // The owning renderer tracks one float. Keep that contract here too, so a
  // different assistant never leaves a visible window without a live owner.
  const floats = float ? [...popoutWindows.values()].filter(e => e.ownerId === ownerEntry.win.id && e.floatId && !e.win.isDestroyed()) : [];
  const open = floats.find(e => e.floatId === snapshot.id);
  if (open) { open.win.show(); open.win.focus(); return open.token; }
  // Floats are views only: their conversation, draft and call live in Deck.
  // Destroy synchronously before returning a replacement handle to the owner.
  for (const previous of floats) previous.win.destroy();
  const token = crypto.randomBytes(16).toString('hex');
  const saved = popoutLayout.get(snapshot.kind, snapshot.id);
  const wanted = bounds ?? saved?.bounds ?? (float ? {x:40,y:80,width:298,height:104} : undefined);
  const at = float ? assistantFloatBounds(wanted,snapshot.float?.presentation??'pill',screen.getAllDisplays().map(d=>d.workArea)) ?? {x:40,y:80,width:298,height:104} : popoutBounds(ownerEntry,wanted);
  const win = new BrowserWindow({
    ...at,
    minWidth: float ? 76 : 360,
    minHeight: float ? 76 : 240,
    ...(float ? { frame:false, transparent:true, backgroundColor:'#00000000', hasShadow:false, resizable:false, maximizable:false, fullscreenable:false, alwaysOnTop:saved?.alwaysOnTop===true } : {}),
    title: `Deck: ${snapshot.title}`,
    ...(!float && process.platform === 'darwin' ? { titleBarStyle: 'hiddenInset' } : {}),
    show: !smoke,
    webPreferences: {
      devTools: !app.isPackaged,
      preload: path.join(here, 'preload.cjs'),
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
      nodeIntegrationInSubFrames: false,
    },
  });
  win.on('page-title-updated', (event) => event.preventDefault());
  guardDeckWebContents(win.webContents);
  const browser = dockedBrowser({
    memory: sites(),
    win,
    send: (channel, ...args) => { if (!win.isDestroyed()) win.webContents.send(channel, ...args); },
    downloads: () => app.getPath('downloads'),
  });
  const ownerId = ownerEntry.win.id;
  popoutWindows.set(win.id, { win, browser, ownerId, token, role: 'popout', ...(float ? { floatId: snapshot.id } : {}) });
  popoutSnapshots.set(token, snapshot);
  badge.attach(win);
  trackPopoutWindow(win, snapshot, popoutLayout, () => float || gate.confirmed || ownerEntry.win.isDestroyed());
  if (!float && !bounds && saved?.maximized) win.maximize();
  win.webContents.on('did-start-navigation', (details, _url, inPlace, mainFrame) => {
    if ((details.isMainFrame ?? mainFrame) && !(details.isSameDocument ?? inPlace)) browser.hideAll();
  });
  // A pop-out never asks before quitting; closing it returns the pane to the Deck window.
  win.on('closed', () => {
    browser.closeAll();
    popoutWindows.delete(win.id);
    popoutSnapshots.delete(token);
    const owner = windows.get(ownerId);
    if (owner && !owner.win.isDestroyed()) owner.win.webContents.send('popout:closed', token);
  });
  win.webContents.on('will-prevent-unload', (event) => {
    const choice = dialog.showMessageBoxSync(win, {
      type: 'warning',
      message: 'Discard unsaved changes?',
      detail: "A file you're editing has changes that haven't been saved.",
      buttons: ['Leave', 'Stay'],
      defaultId: 1,
      cancelId: 1,
    });
    if (choice === 0) event.preventDefault();
  });
  if (smoke) {
    win.setOpacity(0);
    win.setIgnoreMouseEvents(true);
    win.showInactive();
  }
  const query = devUrl.includes('?') ? '&' : '?';
  const route = float ? 'assistant-float' : 'popout';
  void win.loadURL(devUrl ? `${devUrl}${query}${route}=${token}` : `app://deck/?${route}=${token}`);
  return token;
}

/** Close every pop-out owned by `ownerId`. Closing the Deck window returns its panes. */
function closePopoutsOf(ownerId) {
  for (const entry of [...popoutWindows.values()]) {
    if (entry.ownerId === ownerId && !entry.win.isDestroyed()) entry.win.close();
  }
}

handle('popout:open', async (entry, snapshot, bounds) => {
  if (entry.role === 'popout') throw new Error('A pop-out cannot open another window.');
  return { token: createPopout(entry, snapshot, bounds) };
});
handle('popout:restore', async (entry, available) => {
  if (entry.role === 'popout' || popoutLayoutRestored) return [];
  popoutLayoutRestored = true;
  return popoutLayout.restore(available ?? {});
});
handle('popout:snapshot', async (entry, token) => {
  if (!validToken(token)) throw new Error('That pop-out has nothing to show.');
  const target=[...popoutWindows.values()].find(e=>e.token===token);
  if(!target || (entry!==target && entry.win.id!==target.ownerId)) throw new Error('That pop-out belongs to another window.');
  const snapshot = popoutSnapshots.get(token);
  if (!snapshot) throw new Error('That pop-out has nothing to show.');
  return snapshot;
});
handle('popout:update', async (entry, token, patch) => {
  if (!validToken(token)) return;
  const popout = [...popoutWindows.values()].find((e) => e.token === token);
  if (!popout || popout.win.isDestroyed()) return;
  if (entry.role === 'popout' || entry.win.id!==popout.ownerId) return;
  const existing=popoutSnapshots.get(token);if(existing)popoutSnapshots.set(token,{...existing,...patch});
  popout.win.webContents.send('popout:update', patch ?? {});
});
handle('popout:action', async (entry, token, action) => {
  if (!validToken(token)) return;
  if (entry.role !== 'popout') return;
  const owner = windows.get(entry.ownerId);
  if (!owner || owner.win.isDestroyed()) return;
  // The token must be the sender's own: a window speaks only for itself.
  if (entry.floatId && (token !== entry.token)) return;
  if (entry.floatId && (action?.type === 'assistant-return' || action?.type === 'assistant-details')) { owner.win.show(); owner.win.focus(); }
  owner.win.webContents.send('popout:action', token, action);
});
// Token, sender, kind and owner are checked before every native float move.
function ownAssistantFloat(entry,token){
 if(!validToken(token))return null;
 const target=[...popoutWindows.values()].find(e=>e.token===token);
 return target?.floatId&&!target.win.isDestroyed()&&(entry===target||entry.win.id===target.ownerId)?target:null;
}
handle('popout:assistant-layout',async(entry,token,presentation)=>{
 const target=ownAssistantFloat(entry,token);if(!target)return;
 const bounds=assistantFloatBounds(target.win.getBounds(),presentation,screen.getAllDisplays().map(d=>d.workArea));
 if(bounds)target.win.setBounds(bounds,false);
});
handle('popout:assistant-visibility',async(entry,token,visible)=>{
 const target=ownAssistantFloat(entry,token);if(!target||typeof visible!=='boolean')return;
 if(visible){target.win.show();target.win.focus();}else target.win.hide();
});
handle('popout:assistant-move',async(entry,token,delta)=>{
 const target=ownAssistantFloat(entry,token);if(!target)return;
 const bounds=movedAssistantFloatBounds(target.win.getBounds(),delta,screen.getAllDisplays().map(d=>d.workArea));
 if(bounds)target.win.setBounds(bounds,false);
});
handle('popout:always-on-top', async (entry, token, on) => {
  if (!validToken(token)) return false;
  const popout = [...popoutWindows.values()].find((e) => e.token === token);
  if (!popout?.floatId || popout.win.isDestroyed() || (entry !== popout && entry.win.id !== popout.ownerId)) return false;
  if (typeof on === 'boolean') popout.win.setAlwaysOnTop(on, 'floating');
  return popout.win.isAlwaysOnTop();
});
handle('popout:close', async (entry, token) => {
  if (!validToken(token)) return;
  // The owner closes its own pop-out (its pane is already back); a pop-out closes itself with its window.
  if (entry.role === 'popout') return;
  const popout = [...popoutWindows.values()].find((e) => e.token === token);
  if (popout && entry.win.id===popout.ownerId && !popout.win.isDestroyed()) popout.win.close();
});

/** Said out loud, before any window: the protected data needs the trusted install, not a quiet downgrade. */
function showProtectedInstallNotice({ message, detail }) {
  dialog.showMessageBoxSync({
    type: 'warning',
    title: message,
    message,
    detail,
    buttons: ['Continue'],
    defaultId: 0,
    cancelId: 0,
  });
}

/**
 * Whether no Tauri Apex Deck is open, asking for it to be quit while one is.
 * v0.4.0 and before keep no lock on the data folder, so with both open each
 * would save over the other's threads and settings.
 */
function oldAppClosed() {
  while (openTauriApps().length > 0) {
    const choice = dialog.showMessageBoxSync({
      type: 'warning',
      message: 'Quit the older Apex Deck first',
      detail: 'An older Apex Deck (0.4.0 or before) is open. Both save the same threads and settings, so with both open, '
        + 'changes in one can overwrite the other. Quit it, then choose Continue.',
      buttons: ['Continue', 'Quit'],
      defaultId: 0,
      cancelId: 1,
    });
    if (choice === 1) return false;
  }
  return true;
}

/**
 * The saved machines for this run, saying what was left out; null to quit.
 * A smoke run never waits on a message.
 */
async function openSavedHosts() {
  const file = hostsFile();
  for (;;) {
    const { state, warnings, failure, skipped } = await openHosts(file);
    warnings.forEach((warning) => console.warn(`hosts: ${warning}`));
    if (smoke || (!failure && !skipped)) return state;
    if (failure?.kind === 'unreadable') {
      const choice = dialog.showMessageBoxSync({
        type: 'warning',
        message: "Your saved machines couldn't be read. Nothing was erased.",
        detail: `${warnings.join('\n')}\n\nIf you continue without them, machines can't be changed until you restart Deck.`,
        buttons: ['Try again', 'Continue without them', 'Quit'],
        defaultId: 0,
        cancelId: 2,
        noLink: true,
      });
      if (choice === 0) continue;
      return choice === 1 ? state : null;
    }
    let message = 'Some saved machines were left out.';
    let detail = `${warnings.slice(0, 10).join('\n')}${warnings.length > 10 ? `\nand ${warnings.length - 10} more.` : ''}`
      + `\n\nThe original is at ${file}. Deck keeps a backup copy beside it before changing the list.`;
    if (failure) {
      message = 'Your saved machines file is damaged. No saved machines were loaded.';
      detail = failure.aside
        ? `The original was moved to ${failure.aside}.`
        : `The original is still at ${file}. It couldn't be moved, so machines can't be changed until you restart Deck.`;
    }
    dialog.showMessageBoxSync({ type: 'warning', message, detail, buttons: ['Continue'], defaultId: 0, cancelId: 0 });
    return state;
  }
}

app.whenReady().then(async () => {
  if (process.platform === 'darwin' && !app.isPackaged && devUrl) {
    app.dock.setIcon(path.join(repo, 'build', 'icons', 'dev-dock.png'));
  }
  // A copy the broker can't trust never touches the daemon or the LaunchAgent:
  // it opens the protected copy and steps aside (trustedInstall.mjs).
  if (!await runLaunchPlan(plan, {
    open: (target) => process.platform==='linux' ? launchLinuxUI({scope:plan.scope}) : shell.openPath(target),
    quit: () => app.exit(0),
    notice: showProtectedInstallNotice,
  })) return;
  protocol.handle('app', (request) => {
    const file = appFile(dist, request.url);
    if (!file) return new Response('Not found', { status: 404 });
    return net.fetch(pathToFileURL(file).toString());
  });
  if (!channel.nightly && !dataDir && !oldAppClosed()) {
    app.exit(0);
    return;
  }
  const state = await openSavedHosts();
  if (!state) {
    app.exit(0);
    return;
  }
  hosts = state;
  projects = installProjectService({
    app, dialog, safeStorage, powerMonitor, handle, route: remoteHost, projectMenu: folders?.projectMenu,
    openLocal: async handlers => socketLink((await ensureLocal()).socket, handlers),
    openPaired: (host, handlers, signal) => pairedLink(bin, remoteKey(), host, handlers, signal),
    authorize: authorizeLocal,
  });
  await folders?.boot();
  Menu.setApplicationMenu(menu());
  // The LaunchAgent always runs on a packaged Mac. The daemon reads whether phone connections are on.
  if (agentWanted()) ensureLocal().catch((e) => console.warn(`apex-daemon: ${e.message}`));
  // Each window a step down from the one before, so none hides another.
  const first = createWindow(LOCAL);
  Menu.setApplicationMenu(menu());
  startUpdates().catch((e) => console.warn(`updates: ${e.message}`));
  if (smoke) {
    const { runSmoke } = env.APEX_DECK_ANSWERS_SMOKE ? await import('./answers-smoke.mjs') : env.APEX_DECK_MULTI_HOST_ROOT ? { runSmoke: (await import('./multi-host-smoke.mjs')).runMultiHostSmoke } : await import('./smoke.mjs');
    const code = await runSmoke(first.win, { sidecar: () => local, browser: first.browser }).catch((e) => {
      console.error(`smoke: ${e.stack ?? e}`);
      return 1;
    });
    // null: the smoke run ended by quitting the way the person would.
    if (code !== null) {
      await local?.stop?.();
      app.exit(code);
    }
  }
});

// ⌘Q and Quit in the menu ask the window first. Once quitting is decided,
// it goes the one way that stops the daemon Deck started.
app.on('before-quit', (event) => {
  if (systemQuitting) return;
  if (gate.confirmed || (windows.size === 0 && folders?.background())) {
    if (finishing) return;
    event.preventDefault();
    void finishQuit();
    return;
  }
  if (askToQuit()) event.preventDefault();
});

// Logging out, restarting or shutting down is never held, not even to wait
// for the daemon: holding it would cancel the logout. The daemon Deck started
// stops by itself when its stdin closes with the app.
let systemQuitting = false;
app.whenReady().then(() => powerMonitor.on('shutdown', () => {
  systemQuitting = true;
  viewer.stop();
  folders?.shutdown();
  projects?.shutdown();
  gate.confirm();
}));
