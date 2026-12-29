import fs from 'node:fs';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import { isDeepStrictEqual as same } from 'node:util';
import { verifiedCalls } from './verifiedCalls.mjs';
import { capability, candidates, changed, checkBinding, present, selectable, selection } from './projectBinding.mjs';
import { createProjectBridge } from './projectBridge.mjs';

function encryptedList(file, safeStorage) {
  function canOpen() {
    if (!safeStorage.isEncryptionAvailable()) throw new Error('Unlock this computer to check project links.');
  }
  return {
    load() {
      if (!fs.existsSync(file)) return [];
      canOpen();
      const rows = JSON.parse(safeStorage.decryptString(fs.readFileSync(file)));
      if (!Array.isArray(rows) || !rows.every(row => present(row?.grantId) && present(row?.assistantId) && present(row?.computerId))) throw changed();
      return rows;
    },
    save(rows) {
      canOpen();
      const tmp = file + '.' + randomUUID();
      try {
        fs.writeFileSync(tmp, safeStorage.encryptString(JSON.stringify(rows)), { flag: 'wx', mode: 0o600, flush: true });
        fs.renameSync(tmp, file);
      } finally { fs.rmSync(tmp, { force: true }); }
    },
  };
}

const belongs = (row, ref) => row.assistantId === ref?.assistantId && row.ownerId === ref?.ownerId && row.routeId === ref?.routeId;
const match = (host, ref) => present(ref?.assistantId) && present(ref?.ownerId) && present(ref?.routeId) &&
  host?.transport === 'paired' && host.id === ref.routeId && host.tier === 'full' && present(host.hostEndpointId) &&
  host.daemonHostId === ref.ownerId && host.hostEndpointId === ref.hostEndpointId;
const envelope = (row, request) => ({ assistantId: row.assistantId, expectedHostId: row.ownerId, grantId: row.grantId, request });

export function installProjectService({ app, dialog, safeStorage, powerMonitor, handle, route, openLocal, openPaired, authorize, projectMenu, platform = process.platform }) {
  if (!['darwin','win32'].includes(platform)) return;
  const store = encryptedList(path.join(app.getPath('userData'), 'alfred-projects.v1'), safeStorage);
  const computer = platform === 'win32' ? 'PC' : 'Mac';
  const connections = new Map(), busy = new Map(), last = new Map(), linking = new Map();
  let rows, quitting = false, asleep = false, inactive = false, locked = false, epoch = new AbortController();
  const awake = () => !(quitting || asleep || inactive || locked) && ['active', 'idle'].includes(powerMonitor.getSystemIdleState(60));
  const active = (win, signal) => {
    if (!awake() || signal?.aborted || (win && (win.isDestroyed() || !win.isFocused()))) throw new Error('Open Deck on this computer and unlock it to continue.');
  };
  function setRows(next) {
    rows = next;
    projectMenu?.update(rows.filter(row => !row.revoking).length);
  }
  function init() {
    active();
    if (rows) return;
    if (!app.hasSingleInstanceLock() && !app.requestSingleInstanceLock()) throw new Error('Use the copy of Deck that owns these project links.');
    setRows(store.load());
  }
  function read(id) { return rows?.find(row => row.grantId === id); }
  function save(row, remove = false) {
    const next = rows.filter(v => v.grantId !== row.grantId);
    if (!remove) next.push(row);
    store.save(next);
    setRows(next);
  }
  function disconnect() {
    epoch.abort();
    epoch = new AbortController();
    busy.clear();
    for (const connection of connections.values()) connection.close();
    connections.clear();
  }
  function status(row) {
    return { grantId: row.grantId, computer, project: row.project, worker: row.worker, thread: row.binding?.thread,
      isolated: row.isolated, state: 'connecting', ...last.get(row.grantId), ...(row.revoking ? { state: 'removing', review: undefined } : {}) };
  }
  async function connect(row, side, signal) {
    active(null, signal);
    const paired = side === 'owner';
    const key = side + ':' + row.grantId;
    const host = route(row.routeId);
    if (!match(host, row) || row.ownerId === row.computerId) throw changed();
    const existing = connections.get(key);
    if (existing?.connected) return existing;
    const wire = await verifiedCalls({
      open: paired ? handlers => openPaired(host, handlers, signal) : openLocal,
      hostId: paired ? row.ownerId : row.computerId, capability, paired, signal,
    });
    if (signal.aborted || !match(route(row.routeId), row) || !awake()) { wire.close(); throw changed(); }
    connections.set(key, wire);
    return wire;
  }
  async function update(id, win, expected) {
    init();
    if (busy.has(id)) {
      if (!win) return;
      await busy.get(id).pending.catch(() => {});
    }
    if (busy.has(id)) throw new Error('This project is already being checked.');
    const row = read(id);
    if (!row && expected) throw changed();
    if (!row) return;
    let prompted = false;
    const controller = new AbortController();
    const signal = AbortSignal.any([epoch.signal, controller.signal]);
    const guard = ref => {
      active(null, signal);
      if (read(id) !== ref || !match(route(ref.routeId), ref)) throw changed();
    };
    const run = async () => {
      guard(row);
      const owner = await connect(row, 'owner', signal);
      const remote = (ref, request) => owner.call('personal_project_bridge', envelope(ref, request), undefined, () => guard(ref));
      if (row.revoking) {
        const receipt = await remote(row, { kind: 'revoke' });
        guard(row);
        if (receipt.kind !== 'revoked') throw changed();
        save(row, true);
        closeRow(id);
        return;
      }
      if (!row.registered) {
        const home = await connect(row, 'home', signal);
        await checkBinding(home, row.binding);
        const reply = await remote(row, { kind: 'register', computerId: row.computerId, computer, project: row.project, worker: row.worker, isolated: row.isolated });
        guard(row);
        if (reply.kind === 'revoked') { save(row, true); closeRow(id); return; }
        if (reply.kind !== 'accepted') throw changed();
        save({ ...row, registered: true });
      }
      const bridge = createProjectBridge({
        read, save, remote, local: ref => connect(ref, 'home', signal),
        connected: ref => !signal.aborted && awake() && match(route(ref.routeId), ref) && owner.connected,
        authorize: async frame => {
          active(win, signal);
          if (!win || !['assistant_task_action', 'room_answer'].includes(frame.cmd)) throw changed();
          const checked = await authorize(frame);
          active(win, signal);
          return checked;
        },
        confirm: async ({ link, job, status, action }) => {
          active(win, signal);
          if (!win || !expected || job.id !== expected.jobId || job.revision !== expected.revision ||
              Boolean(job.pending) !== expected.pending) throw changed();
          const report = action.report && Buffer.byteLength(action.report) > 4000
            ? 'Preview only. Check the full report on this computer before marking it reviewed.\n\n' + status.summary
            : action.report ?? status.summary;
          const preview = [link.project + ' · ' + link.worker + ' · ' + link.binding.thread, link.binding.identity.real,
            job.mode === 'isolated' ? 'Isolated changes. Review and apply the result here.' : 'Read only.',
            'Requested via ' + route(link.routeId).name,
            action.args?.action === 'steer' ? 'This stops the current worker turn. Review the follow-up separately before sending it.' : '',
            'Request\n' + link.receipt.input.originalRequest, report, action.args?.text ?? action.args?.answers?.[0]?.[0],
            action.args?.action === 'steer' ? job.pending.control.text : '',
            !job.pending && job.context.length ? 'Selected messages\n' + link.receipt.input.context.filter(c => c.source === 'selectedMessage').map(q => q.role + ' · ' + q.text).join('\n') : '',
            !job.pending && link.receipt.input.context.some(c => c.source === 'ownerAttachmentReference') ? 'Attachments stay on the assistant host. Only their names are included.' : '',
            !job.pending && link.useNotes ? 'Local project notes\n' + link.receipt.input.context.filter(c => c.source === 'localProject').map(c => c.text).join('\n') : '',
          ].filter(Boolean).join('\n\n');
          const choice = await dialog.showMessageBox(win, { type: 'question', buttons: ['Go back', action.label, ...(job.pending ? ['Decline response'] : [])],
            defaultId: 0, cancelId: 0, message: action.label + ' for ' + link.assistant + '?', detail: preview });
          active(win, signal);
          prompted = true;
          return ['back','accept','decline'][choice.response];
        },
      });
      const result = await bridge.sync(read(id), !!win && !!expected, expected);
      if (signal.aborted || read(id)?.revoking) return;
      if (result.state === 'revoked') { save(row, true); closeRow(id); }
      else last.set(id, result);
    };
    const pending = run();
    busy.set(id, { pending, controller });
    try { await pending; }
    catch (error) {
      if (!signal.aborted && read(id) && !read(id).revoking) {
        last.set(id, { state: 'unavailable', summary: 'Reconnect and check the original project, thread and worker on this computer.' });
      }
      if (win) throw error;
    } finally { if (busy.get(id)?.pending === pending) busy.delete(id); }
    if (expected && !prompted) throw changed();
  }
  function closeRow(id) {
    busy.get(id)?.controller.abort();
    busy.delete(id);
    last.delete(id);
    for (const side of ['home','owner']) {
      const key = side + ':' + id;
      connections.get(key)?.close();
      connections.delete(key);
    }
  }
  function poll() {
    if (!awake()) return disconnect();
    if (!rows && !fs.existsSync(path.join(app.getPath('userData'), 'alfred-projects.v1'))) return;
    try { init(); } catch { return; }
    for (const row of rows) void update(row.grantId).catch(() => {});
  }
  function target(ref) {
    const host = route(ref?.routeId);
    const row = { assistantId: ref?.assistantId, ownerId: ref?.ownerId, routeId: ref?.routeId, hostEndpointId: host?.hostEndpointId };
    if (!match(host, row)) throw new Error('Connect to the original paired host with full access.');
    return row;
  }
  async function withLocal(routeId, run) {
    const controller = new AbortController();
    const signal = AbortSignal.any([epoch.signal, controller.signal]);
    linking.set(controller, routeId);
    let local;
    try {
      local = await verifiedCalls({ open: openLocal, signal, capability });
      return await run(local, signal);
    } finally { linking.delete(controller); local?.close(); }
  }
  handle('projects:status', (_entry, ref) => {
    if (!rows && !fs.existsSync(path.join(app.getPath('userData'), 'alfred-projects.v1'))) return [];
    init();
    return rows.filter(row => belongs(row, ref)).map(status);
  });
  handle('projects:choices', ({ win }, ref) => {
    active(win);
    const to = target(ref);
    return withLocal(to.routeId, async (local, signal) => {
      if (local.hostId === to.ownerId) throw changed();
      const list = await candidates(local);
      active(win, signal);
      return list.map(selectable);
    });
  });
  handle('projects:link', async ({ win }, ref, choice, options) => {
    active(win);
    init();
    const to = target(ref);
    return withLocal(to.routeId, async (local, signal) => {
      const found = (await candidates(local)).filter(v => same(selectable(v), choice));
      if (found.length !== 1 || local.hostId === to.ownerId) throw changed();
      const { binding } = found[0];
      const row = { ...to, grantId: randomUUID(), binding, computerId: local.hostId, isolated: options?.isolated === true,
        useNotes: options?.useNotes === true, project: binding.project, worker: binding.worker };
      try {
        const host = route(row.routeId);
        const owner = await connect(row, 'owner', signal);
        const list = await owner.call('personal_list', {});
        const assistant = list.find(a => a.id === row.assistantId && a.hostId === row.ownerId);
        if (!assistant || assistant.paused || assistant.archivedAt || assistant.privacy?.localOnly) throw changed();
        row.assistant = assistant.name;
        const background = await projectMenu?.prepare();
        active(win, signal);
        const choice = await dialog.showMessageBox(win, { type: 'question', buttons: ['Cancel', 'Link project'], defaultId: 0, cancelId: 0,
          message: 'Link ' + row.project + ' to ' + row.assistant + ' on ' + host.name + '?',
          detail: [binding.identity.real, binding.thread + ' · ' + binding.worker,
            row.isolated ? 'Read-only or isolated work. Review changes here before applying.' : 'Read-only work.',
            row.useNotes ? 'Include current project decisions and preferences in each local proposal.' : '',
            'Every job needs your approval on this computer. The project and worker names, status, questions and up to 4 KB of each result go to the paired host. The model there can read them. Only link projects you want to share.',
            background ? 'While the Deck icon is in the ' + (platform === 'win32' ? 'system tray' : 'menu bar') + ', closing the window keeps project sync running.' : 'Keep Deck open on this computer to sync project updates.',
            'Locking, sleeping or quitting pauses project sync. Jobs already running may continue.',
          ].filter(Boolean).join('\n\n') });
        if (choice.response !== 1) return false;
        await checkBinding(local, binding);
        active(win, signal);
        if (!owner.connected || !match(route(row.routeId), row)) throw changed();
        if (rows.some(v => belongs(v, row) && v.binding && same(selection(v.binding), selection(binding)))) {
          throw new Error('This project and worker are already linked. Remove the existing link before changing it.');
        }
        save(row);
        await update(row.grantId, win);
        return true;
      } finally { if (!read(row.grantId)) closeRow(row.grantId); }
    });
  });
  handle('projects:review', async ({ win }, ref, id, expected) => {
    active(win);
    init();
    const row = read(id);
    if (!row || row.revoking || !belongs(row, ref)) throw changed();
    if (!present(expected?.jobId) || !Number.isSafeInteger(expected.revision) || typeof expected.pending !== 'boolean') throw changed();
    await update(id, win, expected);
  });
  handle('projects:remove', async ({ win }, ref, id) => {
    active(win);
    init();
    const row = read(id);
    if (!row || !belongs(row, ref)) throw changed();
    if (row.revoking && busy.has(id)) return busy.get(id).pending.catch(() => {});
    const { routeId, ownerId, assistantId, hostEndpointId, computerId, grantId, project, worker } = row;
    save({ routeId, ownerId, assistantId, hostEndpointId, computerId, grantId, project, worker, revoking: true });
    closeRow(id);
    await update(id);
  });
  const transitions = {
    'lock-screen': () => { locked = true; }, 'unlock-screen': () => { locked = false; },
    'user-did-resign-active': () => { inactive = true; }, 'user-did-become-active': () => { inactive = false; },
    suspend: () => { asleep = true; }, resume: () => { asleep = false; },
  };
  for (const [event, change] of Object.entries(transitions)) powerMonitor.on(event, () => { change(); poll(); });
  const timer = setInterval(poll, 5000);
  timer.unref();
  const shutdown = () => { quitting = true; clearInterval(timer); disconnect(); projectMenu?.update(0); };
  app.once('will-quit', shutdown);
  poll();
  return {
    shutdown,
    prepareRemoval(routeId) {
      if (!rows && !fs.existsSync(path.join(app.getPath('userData'), 'alfred-projects.v1'))) return;
      init();
      const removed = rows.filter(row => row.routeId === routeId);
      if (removed.some(row => !row.revoking)) throw new Error('Remove this host’s project links in Alfred chat before removing it.');
      const next = rows.filter(row => row.routeId !== routeId);
      if (removed.length) store.save(next);
      return {
        rollback() { if (removed.length) store.save(rows); },
        commit() {
          setRows(next);
          for (const { grantId } of removed) closeRow(grantId);
          for (const [controller, id] of linking) if (id === routeId) controller.abort();
        },
      };
    },
  };
}
