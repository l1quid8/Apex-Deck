// The Electron app: the window talks to apex-daemon through the preload
// bridge (desktop/preload.cjs), which relays protocol lines to and from
// Electron's main process. Commands go over that link with DaemonClient; the
// shell's own jobs go to main through the bridge.

import type { Backend, BrowserApi, DropSnapshot, HostEntry, HostUpdateResult, HostConnectionFields, HostConnectionProbe, ConnectionSetupApi, RemoteAccessState } from "./backend";
import { commandBackend, type Shell, type Transport } from "./commandBackend.ts";
import { createHostBackends, guardHostWrites } from "./hostBackends.ts";
import { hostConnectionStore } from "./hostConnections.ts";
import { LOCAL_HOST_NAME, LOCAL_HOST_REFERENCE } from "./hostFacts.ts";
import { connection } from "./connection.ts";
import { DaemonClient, type Connect, type Link } from "./daemon/client.ts";
import { daemonTransport, fromBase64, toBase64 } from "./daemon/transport.ts";
import { isWindows, pathBase } from "./paths.ts";
import { pathPrompt, type PathRequest } from "./typedPath.ts";
import { recentFiles } from "./recentFiles.ts";
import type { GeneratedApi } from "./interactiveAnswers/generatedRun.ts";
import type { UpdatesApi } from "./updates.ts";
import type { PopoutAction, PopoutSnapshot, PopoutUpdate } from "./popoutModel.ts";
import { clientCapabilitiesForGeneratedRuntime, type ClientCapabilities } from '../shared/generatedUiCapability.mjs';

/** What desktop/preload.cjs puts on `window.apexDeck`. */
export interface DeckBridge {
  machine?: import("./machineFolder").MachineApi;
  projects?: import('./alfred/projectLinks').ProjectDesktop;
  apexDriver?: { available(): Promise<boolean>; reveal(): Promise<boolean> };
  clipboard?: { writeText(text: string): Promise<void> };
  voice?: {
    status(): Promise<{supported:boolean;installed:boolean;installing:boolean;downloadBytes:number;requiredDiskBytes:number;reason?:string}>;
    install(): Promise<unknown>; cancelInstall():Promise<void>;
    start():Promise<import('./voice/types').VoiceRuntime>;warm?():Promise<boolean>;stop():Promise<void>;
    onProgress(cb:(progress:{stage:string;downloaded:number;total:number})=>void):()=>void;
    onSuspend(cb:()=>void):()=>void;
  };
  /** Absent in older desktops; execution capability is checked in main. */
  generatedUI?: GeneratedApi;
  /** Absent in older desktops. */
  updates?: UpdatesApi;
  daemon: {
    connect(hostId: string): Promise<number>;
    send(hostId: string, gen: number, line: string): void;
    close(hostId: string, gen: number): void;
    onLine(cb: (hostId: string, gen: number, line: string) => void): () => void;
    onClose(cb: (hostId: string, gen: number, reason: string) => void): () => void;
  };
  connection: {
    setup?: ConnectionSetupApi;
    current(): Promise<HostEntry & { owned: boolean }>;
    list(): Promise<HostEntry[]>;
    add(host: HostConnectionFields): Promise<HostEntry[]>;
    remove(id: string): Promise<HostEntry[]>;
    references(hostIds: string[]): Promise<void>;
    check(fields: HostConnectionProbe): Promise<{ daemonHostId: string; version: string | null }>;
    update(id: string, fields: HostConnectionFields): Promise<HostUpdateResult>;
  };
  remote: {
    get(): Promise<RemoteAccessState>;
    set(on: boolean): Promise<RemoteAccessState>;
  };
  shell: {
    pickPath(kind: "directory" | "file", title: string): Promise<string | null>;
    /** Ask where, then write it there. Null when cancelled. */
    saveFile(name: string, contents: string): Promise<string | null>;
    /** Into Downloads under a name not yet taken. */
    exportFile(name: string, contents: string): Promise<string>;
    /** Render HTML to a PDF in Downloads. Null is not used; failure throws. */
    exportPdf(name: string, html: string): Promise<string>;
    exportDesign(name: string, html: string, format: "pdf" | "png" | "jpeg", width: number, height: number): Promise<string>;
    /** Write to the exports folder and open in its default app. */
    openArtifact(name: string, contents: string): Promise<void>;
    openExternal(url: string): Promise<void>;
    /** Plaid bank sign-in in its own Apex window. `busy` = one is already open (focused). */
    openBankSignIn?(url: string): Promise<{ outcome: "completed" | "cancelled" | "busy" }>;
    setBadge(count: number): Promise<void>;
    attention(critical: boolean): Promise<void>;
    startupFolders(): Promise<string[]>;
    /** A file on this Mac, to send to a host on another machine. */
    readLocalFile(hostId: string, path: string): Promise<Uint8Array>;
    snapshotDrop(path: string): Promise<DropSnapshot>;
    onFileDrop(cb: (paths: string[], x: number, y: number) => void): () => void;
    onQuitRequested(cb: (request: number) => void): () => void;
    quitHeard(request: number): Promise<void>;
    quitApp(): Promise<void>;
    onMenu(cb: (action: string) => void): () => void;
  };
  browser: BrowserApi & {
    /** What the person chose to remember for sites in the docked browser. */
    sitePermissions(): Promise<{ origin: string; kind: "microphone" | "camera"; allowed: boolean }[]>;
    forgetSitePermission(origin: string, kind: string): Promise<void>;
    /** Key presses in a docked page that the deck owns (desktop/browser-keys.mjs). */
    onShortcut(cb: (press: KeyboardEventInit) => void): () => void;
  };
  popout?: {
    restore(available: { panes: string[]; tabs: string[] }): Promise<{ kind: "pane" | "tab"; id: string }[]>;
    open(snapshot: PopoutSnapshot, bounds?: { x: number; y: number; width: number; height: number }): Promise<{ token: string }>;
    snapshot(token: string): Promise<PopoutSnapshot>;
    close(token: string): Promise<void>;
    assistantLayout?(token: string, presentation: 'pill'|'threads'|'chat'|'minimized'|'menu'): Promise<void>;
    assistantVisibility?(token: string, visible: boolean): Promise<void>;
    moveAssistant?(token: string, delta: {dx:number;dy:number}): Promise<void>;
    update(token: string, patch: PopoutUpdate): Promise<void>;
    sendAction(token: string, action: PopoutAction): Promise<void>;
    onUpdate(cb: (patch: PopoutUpdate) => void): () => void;
    onAction(cb: (token: string, action: PopoutAction) => void): () => void;
    onClosed(cb: (token: string) => void): () => void;
        /** Reads the assistant window's pin, or sets it when `on` is given. */
        alwaysOnTop?(token: string, on?: boolean): Promise<boolean>;
  };
  smoke: boolean;
}

declare global {
  interface Window {
    apexDeck?: DeckBridge;
    /** Set for the smoke test (desktop/smoke.mjs) only. */
    __deck?: { backend: Backend; recentFiles?: typeof recentFiles };
  }
}

/** Each connect gets a new generation from main; lines and closes for older ones are ignored. */
export function bridgeConnect(bridge: Pick<DeckBridge, "daemon">, hostId = "local"): Connect & { dispose(): void } {
  let current: { gen: number; line?: (line: string) => void; close?: (reason: string) => void; closed?: string } | null = null;
  // A close can come before the link is handed over; it's kept for then.
  let early: { gen: number; reason: string } | null = null;
  const offLine = bridge.daemon.onLine((incomingHost, gen, line) => {
    if (incomingHost !== hostId) return;
    if (current?.gen === gen) current.line?.(line);
  });
  const offClose = bridge.daemon.onClose((incomingHost, gen, reason) => {
    if (incomingHost !== hostId) return;
    if (current?.gen === gen) {
      if (current.close) current.close(reason);
      else current.closed = reason;
    } else if (!current || gen > current.gen) {
      early = { gen, reason };
    }
  });
  const connect: Connect = async () => {
    const gen = await bridge.daemon.connect(hostId).catch((error: unknown) => { throw new Error(ipcWords(error)); });
    const me: NonNullable<typeof current> = { gen };
    current = me;
    if (early?.gen === gen) me.closed = early.reason;
    early = null;
    const link: Link = {
      send: (line) => bridge.daemon.send(hostId, gen, line),
      close: () => bridge.daemon.close(hostId, gen),
      onLine: (cb) => { me.line = cb; },
      onClose: (cb) => {
        me.close = cb;
        if (me.closed !== undefined) {
          const reason = me.closed;
          queueMicrotask(() => cb(reason));
        }
      },
    };
    return link;
  };
  return Object.assign(connect, { dispose: () => { offLine(); offClose(); current = null; } });
}

/** An error from main, without the "Error invoking remote method …" Electron puts in front. */
export function ipcWords(error: unknown): string {
  return String(error instanceof Error ? error.message : error).replace(/^Error invoking remote method '[^']+': (?:Error: )?/, "");
}

export { daemonTransport, fromBase64, toBase64 };

/** `api` with each function's rejections in plain words (`ipcWords`). */
function plainErrors<T extends object>(api: T): T {
  return Object.fromEntries(Object.entries(api).map(([key, value]) => [key, typeof value !== "function" ? value
    : (...args: unknown[]) => {
      const result = value(...args);
      return result instanceof Promise ? result.catch((error: unknown) => { throw new Error(ipcWords(error)); }) : result;
    }])) as T;
}

/**
 * The shell's jobs: what the person saves or opens lands on this machine.
 * On a host on another machine, paths there are picked from its folders (`ask`), its files
 * aren't opened here, and dropped files are sent there.
 * On a Windows PC, folders here are picked with `ask` too, for its drive and New folder buttons.
 */
export function electronShell(
  bridge: Pick<DeckBridge, "shell">,
  transport: Pick<Transport, "call" | "saveAttachment">,
  host: { id?: string; owned: boolean; remote: boolean; name: string },
  ask: (request: PathRequest) => Promise<string | null>,
  windows = isWindows,
): Shell & Pick<Backend, "onMenu"> {
  const call = transport.call.bind(transport);
  const shell = plainErrors(bridge.shell);
  if (host.remote) {
    return {
      ...electronShell(bridge, transport, { ...host, remote: false }, ask, windows),
      // The work is on the other machine and goes on after this app quits.
      quitStopsWork: false,
      startupFolders: async () => [],
      pickFolder: () => ask({ hostId: host.id ?? "local", kind: "directory", title: "Add a workspace folder" }),
      pickPath: (kind, title) => ask({ hostId: host.id ?? "local", kind, title }),
      openTarget: async (target) => {
        if (/^https?:\/\//i.test(target)) return shell.openExternal(target);
        throw new Error(`That file is on ${host.name}; Deck can't open it on ${LOCAL_HOST_REFERENCE}.`);
      },
      copyAttachment: async (room, path) => {
        const bytes = await shell.readLocalFile(host.id ?? "local", path);
        return transport.saveAttachment(room, pathBase(path) || "file", bytes);
      },
    };
  }
  const pickPath: Shell["pickPath"] = (kind, title) =>
    windows && kind === "directory" ? ask({ hostId: host.id ?? "local", kind, title }) : shell.pickPath(kind, title);
  return {
    quitStopsWork: host.owned,
    startupFolders: () => shell.startupFolders(),
    pickFolder: () => pickPath("directory", "Add a workspace folder"),
    pickPath,
    artifactSave: (name, contents) => shell.saveFile(name, contents),
    artifactOpenExternal: (name, contents) => shell.openArtifact(name, contents),
    exportThread: (fileName, contents) => shell.exportFile(fileName, contents),
    exportPdf: (fileName, html) => shell.exportPdf(fileName, html),
    // The host opens files on this Mac, as it always has.
    openTarget: (target, cwd, reveal) => call("open_target", { target, cwd, reveal }),
    copyAttachment: (room, path) => call("copy_attachment", { room, path }),
    flagAttention: async (count, nudge) => {
      await shell.setBadge(count);
      if (nudge) await shell.attention(false);
    },
    requestCriticalAttention: () => shell.attention(true),
    onFileDrop: async (cb) => shell.onFileDrop(cb),
    snapshotDrop: (path) => shell.snapshotDrop(path),
    onQuitRequested: async (cb) => shell.onQuitRequested(cb),
    quitHeard: (request) => shell.quitHeard(request),
    quitApp: () => shell.quitApp(),
    onMenu: async (cb) => shell.onMenu(cb),
  };
}

/** Connect to the host and build the Backend on it. Resolves once connected. */
export async function electronBackend(bridge: DeckBridge): Promise<Backend> {
  // Each hello asks afresh (a session limit can disable Run), but the local
  // and remote clients reconnecting together share one query to main.
  let asking: Promise<ClientCapabilities | undefined> | null = null;
  const clientCapabilities = () => asking ??= (async () => clientCapabilitiesForGeneratedRuntime(await bridge.generatedUI?.capability()))()
    .finally(() => { asking = null; });
  const client = new DaemonClient(bridgeConnect(bridge), { clientCapabilities });
  client.onStatus((status) => {
    connection.setStatus(status);

  });
  // Named before connecting, so a host that can't be reached is called by its own name.
  const current = await bridge.connection.current();
  connection.setHost(current.name);
  await client.start();
  connection.setRetry(() => client.retryNow());
  const transport = daemonTransport(client);
  const { onMenu, ...shell } = electronShell(bridge, transport, current, (request) => pathPrompt.ask(request));
  const hosts = {
    setup: bridge.connection.setup,
    current: () => bridge.connection.current(),
    list: () => bridge.connection.list(),
    add: (host: HostConnectionFields) => bridge.connection.add(host),
    remove: (id: string) => bridge.connection.remove(id),
    references: (hostIds: string[]) => bridge.connection.references(hostIds),
    check: (fields: HostConnectionProbe) => bridge.connection.check(fields),
    update: (id: string, fields: HostConnectionFields) => bridge.connection.update(id, fields),
  };
  // A deck shortcut pressed in a docked page reaches the deck as if pressed here.
  bridge.browser.onShortcut((press) => window.dispatchEvent(new KeyboardEvent("keydown", { ...press, bubbles: true, cancelable: true })));
  const { onShortcut: _keys, ...browser } = bridge.browser;
  const localConnection = hostConnectionStore("local", LOCAL_HOST_NAME);
  localConnection.setRetry(() => client.retryNow());
  client.onStatus(status => {
    if (status.kind === "connected") localConnection.setHelper(client.helperVersion, client.helperBuild);
    localConnection.setStatus(status);
  });
  localConnection.setFinishResync(() => client.finishResync());
  const remoteAccess = plainErrors({ get: () => bridge.remote.get(), set: (on: boolean) => bridge.remote.set(on) });
  const backend: Backend = guardHostWrites({ ...commandBackend(transport, shell), gatewayAdmin: true, onMenu, hosts, browser, remoteAccess,
    host: { id: "local", name: LOCAL_HOST_NAME, connection: localConnection } }, localConnection);
  const machines = createHostBackends({ local: backend, hosts: await hosts.list(), make: (host, state) => {
    const connect = bridgeConnect(bridge, host.id);
    const remoteClient = new DaemonClient(connect, { clientCapabilities });
    state.setRetry(() => remoteClient.retryNow());
    remoteClient.onStatus(status => {
      // The version first, so the card never shows a connected host with last session's helper.
      if (status.kind === "connected") state.setHelper(remoteClient.helperVersion, remoteClient.helperBuild);
      state.setStatus(status);
      if (status.kind === "connected") void machines.discover(host.id).catch(() => {});
    });
    state.setFinishResync(() => remoteClient.finishResync());
    const remoteTransport = daemonTransport(remoteClient);
    const remoteShell = electronShell(bridge, remoteTransport, { ...host, owned: false }, request => pathPrompt.ask(request));
    return { backend: commandBackend(remoteTransport, remoteShell), connection: state,
      start: () => remoteClient.start(), close: () => { remoteClient.close(); connect.dispose(); } };
  } });
  backend.machines = machines;
  const registerHosts = (list: HostEntry[]) => { machines.setHosts(list); return list; };
  const setup = hosts.setup;
  if (setup) hosts.setup = {
    ...setup,
    finish: async ticket => registerHosts(await setup.finish(ticket)),
    async pairStatus() {
      const result = await setup.pairStatus();
      return result.kind === "done" ? { ...result, hosts: registerHosts(await hosts.list()) } : result;
    },
  };
  const oldAdd = hosts.add;
  hosts.add = async host => registerHosts(await oldAdd(host));
  const oldUpdate = hosts.update;
  hosts.update = async (id, fields) => {
    const result = await oldUpdate(id, fields);
    if (result.ok) {
      registerHosts(result.hosts);
      // A server that couldn't be reached tries its new address now.
      const kind = machines.connection(id).get().status.kind;
      if (kind === "reconnecting" || kind === "failed") machines.connection(id).retryNow();
    }
    return result;
  };
  const oldRemove = hosts.remove;
  hosts.remove = async id => { const list = await oldRemove(id); machines.dispose(id); return registerHosts(list); };
  if (bridge.smoke) window.__deck = { backend, recentFiles };
  return backend;
}
