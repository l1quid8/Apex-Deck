import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, writeFile, rm } from 'node:fs/promises';
import { EventEmitter } from 'node:events';
import os from 'node:os';
import path from 'node:path';
import { grantFolder, executeStep } from '../desktop/machineFiles.mjs';
import { machineLink } from '../desktop/machineLink.mjs';
import { createMachineService } from '../desktop/machineService.mjs';
import { installMachineService, machineStore } from '../desktop/machineDesktop.mjs';
import { verifiedLink, checkWelcome } from '../desktop/hostIdentity.mjs';
import { createHostLinks } from '../desktop/hostLinks.mjs';

const ref = { ownerId: 'owner', assistantId: 'assistant', routeId: 'paired', hostId: 'mac' };
const attempt = { taskId: 'invoice', actionId: 'action', attemptId: 'invoice-1' };

test('desktop copy requires the original current pairing, verified full access and a fresh link', async () => {
  const sent = [];
  const saved = { id: 'paired', hostEndpointId: 'endpoint', daemonHostId: 'owner', transport: 'paired', tier: 'full' };
  const welcome = { protocol: 1, host_id: 'owner', access: { tier: 'full' }, capabilities: ['alfred_machine_v2'] };
  const frame = { id: 2, cmd: 'personal_machine_copy', args: { expectedHostId: 'owner', text: 'reviewed' } };
  let remote = saved, hello = welcome;
  const pool = createHostLinks({
    emit() {},
    open: (_, handlers) => verifiedLink({ handlers, remote, accept: w => checkWelcome('owner', w),
      open: async ({ onLine }) => ({
        close() {},
        send(line) {
          const value = JSON.parse(line);
          if (value.cmd === 'hello') onLine(JSON.stringify({ id: value.id, ok: hello }));
          else sent.push(value);
        },
      }),
    }),
  });
  const send = (gen, fields = {}, copy = frame) => pool.sendPairedAlfred(1, saved.id, gen, copy, { ...saved, ...fields });
  const start = async () => {
    const gen = await pool.connect(1, saved.id);
    assert.equal(send(gen), false);
    pool.send(1, saved.id, gen, JSON.stringify({ cmd: 'hello', id: 1 }));
    return gen;
  };
  for (const [host, ok] of [[{ transport: 'ssh' }, {}], [{ tier: 'read_only' }, {}], [{}, { access: undefined }], [{}, { capabilities: [] }]]) {
    remote = { ...saved, ...host };
    hello = { ...welcome, ...ok };
    assert.equal(send(await start()), false);
  }
  remote = saved;
  hello = welcome;
  const first = await start();
  for (const change of [{ tier: 'read_only' }, { hostEndpointId: 'new' }, { daemonHostId: 'other' }]) {
    assert.equal(send(first, change), false);
  }
  assert.equal(send(first, {}, { ...frame, args: { expectedHostId: 'another' } }), false);
  pool.removeHost(saved.id);
  const second = await start();
  assert.equal(send(first), false);
  assert.equal(send(second), true);
  assert.deepEqual(sent, [frame]);
  pool.destroy(1);
});

async function fixture(t) {
  const folder = await mkdtemp(path.join(os.tmpdir(), 'deck-service-'));
  t.after(() => rm(folder, { recursive: true, force: true }));
  await writeFile(path.join(folder, 'invoice.txt'), 'Invoice A 123');
  const f = {
    local: 'mac', mode: 'ready', reads: 0, steps: [], results: new Set(), linked: false,
    remote: { name: 'Server', transport: 'paired', tier: 'full', hostEndpointId: 'paired-device', daemonHostId: 'owner' },
    welcome: { protocol: 1, host_id: 'owner', access: { tier: 'full' }, capabilities: ['alfred_machine_v2'] },
    confirm: async () => grantFolder(folder),
  };
  f.folder = folder;
  f.safeStorage = {
    isEncryptionAvailable: () => f.mode === 'ready',
    encryptString: data => Buffer.from(data),
    decryptString: data => data.toString(),
  };
  f.store = machineStore(path.join(folder, '.grant'), f.safeStorage);
  const open = f.open = async ({ onLine, onClose }) => ({
    close() {},
    send(line) {
      const { id, cmd, args } = JSON.parse(line);
      const reply = ok => onLine(JSON.stringify({ id, ok }));
      if (cmd === 'hello') return reply(f.welcome);
      assert.equal(cmd, 'personal_machine_service');
      assert.equal(args.assistantId, ref.assistantId);
      assert.equal(args.hostId, ref.hostId);
      assert.ok(!line.includes(folder));
      const { request, grantId } = args;
      f.steps.push(request);
      if (request.kind === 'review') return reply({ kind: 'review', name: 'Alfred', existing: f.linked,
        linked: f.linked && grantId === f.grantId, allowed: !f.private });
      if (request.kind === 'link') { f.linked = true; f.grantId = grantId; return reply({ kind: 'accepted' }); }
      assert.equal(grantId, f.grantId);
      if (request.kind === 'revoke') { f.linked = false; return reply({ kind: 'accepted' }); }
      if (request.kind === 'poll') {
        if (f.private) return reply({ kind: 'blocked' });
        if (request.availability !== 'ready' || f.results.size) return reply({ kind: 'idle' });
        return reply({ kind: 'reserved', ...attempt, deadlineAt: Date.now() + 30000, step: { kind: 'read', name: 'invoice.txt' } });
      }
      if (request.kind === 'start') {
        if (f.drop === 'start') { f.drop = null; return onClose('lost start'); }
        return reply({ kind: 'started', deadlineAt: 1, leaseMs: f.lease ?? 30000 });
      }
      assert.equal(request.kind, 'result');
      assert.deepEqual(request, { kind: 'result', ...attempt, outcome: { kind: 'text', text: 'Invoice A 123' } });
      const drop = f.drop;
      f.drop = null;
      if (drop === 'result') return onClose('offline');
      f.results.add(request.actionId);
      if (drop === 'ack') return onClose('offline');
      reply({ kind: 'accepted' });
    },
  });
  f.boot = () => {
    f.next = undefined;
    f.service = createMachineService({
      store: f.store,
      route: () => f.remote, localId: async () => f.local,
      connect: (host, signal) => machineLink({ ownerId: host.daemonHostId, open, signal }),
      name: 'Mac', availability: () => f.mode, schedule: next => { f.next = next; },
      execute: async (...args) => {
        await f.beforeRead?.();
        args[2]();
        f.reads++;
        return executeStep(...args);
      },
    });
    f.service.power();
  };
  f.boot();
  t.after(() => f.service.shutdown());
  return f;
}

test('native confirmation, system tray stop and power events work outside a Deck window', {
  skip: !['darwin', 'win32'].includes(process.platform),
}, async t => {
  const f = await fixture(t);
  const app = Object.assign(new EventEmitter(), {
    getPath: () => f.folder, hasSingleInstanceLock: () => true,
    getFileIcon: async () => ({ resize: () => ({ isEmpty: () => false }) }),
  });
  const powerMonitor = Object.assign(new EventEmitter(), { getSystemIdleState: () => 'active' });
  let menu, confirmation = 0, opened = 0;
  const handlers = {};
  await writeFile(path.join(f.folder, 'alfred-folder.v2'), 'unreadable');
  const desktop = installMachineService({
    app, powerMonitor, safeStorage: f.safeStorage,
    Tray: class {
      setContextMenu(entries) { menu = entries; }
      setToolTip() {}
      destroy() { menu = undefined; }
    },
    Menu: { buildFromTemplate: entries => entries },
    dialog: {
      showOpenDialog: async () => ({ filePaths: [f.folder] }),
      showMessageBox: async (_, input) => {
        assert.equal(input.defaultId, 0);
        if (input.type === 'warning') return { response: confirmation };
        assert.match(input.message, /Alfred on Server/);
        assert.match(input.detail, /4 KB/);
        return { response: confirmation };
      },
    },
    handle: (key, action) => { handlers[key] = action; },
    localId: async () => f.local, route: () => f.remote, open: (_, args) => f.open(args),
    showWindow: () => { opened++; },
  });
  t.after(() => desktop.shutdown());
  const win = { isFocused: () => true, isDestroyed: () => false };
  await desktop.boot();
  assert.equal(handlers['machine:status']({}, ref).state, 'unreadable');
  assert.throws(() => desktop.prepareRemoval(ref.routeId), /folder/i);
  await assert.rejects(handlers['machine:remove']({ win }, ref), /did not change/);
  confirmation = 1;
  assert.equal((await handlers['machine:remove']({ win }, ref)).state, 'off');
  confirmation = 0;
  await assert.rejects(handlers['machine:start']({ win }, ref), /cancelled/);
  assert.equal(f.linked, false);
  assert.equal(app.listenerCount('window-all-closed'), 0);
  confirmation = 1;
  await handlers['machine:start']({ win }, ref);
  assert.equal(desktop.background(), true);
  assert.equal(app.listenerCount('window-all-closed'), 1);
  app.emit('window-all-closed');
  powerMonitor.emit('lock-screen');
  assert.match(menu[0].label, /locked/);
  assert.throws(() => handlers['machine:status']({}, ref), /Unlock/);
  powerMonitor.emit('suspend');
  assert.match(menu[0].label, /asleep/);
  powerMonitor.emit('resume');
  assert.match(menu[0].label, /locked/);
  powerMonitor.emit('unlock-screen');
  desktop.projectMenu.update(2);
  assert.ok(menu.some(item => /2 projects linked/.test(item.label)));
  assert.equal(app.listenerCount('window-all-closed'), 1);
  menu.find(item => item.label === 'Stop folder access').click();
  assert.equal(opened, 1);
  assert.equal(desktop.background(), true);
  assert.ok(!menu.some(item => /folder access/.test(item.label)));
  desktop.projectMenu.update(0);
  assert.equal(desktop.background(), false);
  assert.equal(menu, undefined);
  assert.equal(app.listenerCount('window-all-closed'), 0);
  assert.equal(handlers['machine:status']({}, ref).state, 'stopped');
  assert.equal(f.results.size, 0);
});

test('a failed save while stopping cannot leave an enabled on-disk grant', async t => {
  const f = await fixture(t);
  await f.service.start(ref, f.confirm);
  f.mode = 'locked';
  assert.throws(() => f.service.stop(ref), /stopped/);
  f.mode = 'ready';
  f.service.power();
  await f.next();
  assert.equal(f.service.active(), false);
  assert.equal(f.store.load(), null);
  assert.equal(f.reads, 0);
});

test('failed folder stop and deletion retain the grant for cleanup before the route can be forgotten', async t => {
  const f = await fixture(t);
  await f.service.start(ref, f.confirm);
  const save = f.store.save;
  f.store.save = () => { throw new Error('disk unavailable'); };
  assert.throws(() => f.service.stop(ref, true), /disk unavailable/);
  assert.equal(f.service.active(), false);
  assert.throws(() => f.service.prepareRemoval(ref.routeId), /disk unavailable/);
  f.store.save = save;
  f.service.prepareRemoval(ref.routeId).commit();
  assert.equal(f.store.load(), null);
});

test('lost start acknowledgment, invalid lease and different server clock do not cause duplicate reads', async t => {
  const f = await fixture(t);
  await f.service.start(ref, f.confirm);
  f.drop = 'start';
  await f.next();
  assert.equal(f.reads, 0);
  f.lease = 30_001;
  await f.next();
  assert.equal(f.reads, 0);
  f.lease = 30_000;
  await f.next();
  await f.next();
  assert.equal(f.reads, 1);
  assert.equal(f.results.size, 1);
});

for (const drop of ['result', 'ack']) {
  test('a lost ' + drop + ' is reconciled after a desktop restart without another invoice read', async t => {
    const f = await fixture(t);
    await f.service.start(ref, f.confirm);
    f.drop = drop;
    await Promise.all(Array.from({ length: 20 }, () => f.next()));
    assert.equal(f.reads, 1);
    assert.equal(f.store.load().pending.outcome.text, 'Invoice A 123');
    assert.equal(f.service.status(ref).state, 'disconnected');
    f.service.shutdown();
    f.boot();
    await f.next();
    await f.next();
    assert.equal(f.results.size, 1);
    assert.equal(f.reads, 1);
    assert.equal(f.store.load().pending, null);
    const submissions = f.steps.filter(request => request.kind === 'result');
    assert.equal(submissions.length, 2);
    assert.deepEqual(submissions[0], submissions[1]);
  });
}

test('no file work before consent, on old hosts or when local or paired identity changes', async t => {
  const f = await fixture(t);
  await assert.rejects(f.service.start(ref, async () => null), /cancelled/);
  assert.equal(f.store.load(), null);
  for (const change of [
    () => { f.welcome.host_id = 'other'; },
    () => { f.welcome.capabilities = []; },
    () => { f.welcome.access = { tier: 'read_only' }; },
    () => { f.remote.transport = 'ssh'; },
    () => { f.local = 'different'; },
    () => { f.private = true; },
  ]) {
    const { welcome, remote, local, private: localOnly } = structuredClone({ welcome: f.welcome, remote: f.remote, local: f.local, private: f.private });
    change();
    await assert.rejects(f.service.start(ref, f.confirm));
    Object.assign(f, { welcome, remote, local, private: localOnly });
  }
  assert.equal(f.reads, 0);
  assert.equal(f.linked, false);
  await f.service.start(ref, f.confirm);
  assert.equal(f.service.status({ ...ref, ownerId: 'same-name' }).state, 'other');
  f.remote.hostEndpointId = 'changed';
  await f.next();
  assert.equal(f.reads, 0);
  assert.equal(f.service.status(ref).state, 'disconnected');
  f.remote.hostEndpointId = 'paired-device';
  f.welcome.capabilities = [];
  await f.next();
  assert.equal(f.reads, 0);
});

test('locked, sleeping and stopped sessions do not execute, including after restart, and revocation before wake removes the grant', async t => {
  const f = await fixture(t);
  await f.service.start(ref, f.confirm);
  for (const mode of ['locked', 'asleep']) {
    f.mode = mode;
    f.service.power();
    assert.equal(f.service.status(ref).state, mode);
    await f.next();
    assert.equal(f.reads, 0);
    f.service.shutdown();
    f.boot();
    assert.equal(f.next, undefined);
    f.mode = 'ready';
    f.service.power();
  }
  f.service.stop(ref);
  f.boot();
  assert.equal(f.next, undefined);
  assert.equal(f.service.status(ref).state, 'stopped');
  await f.service.start(ref, f.confirm);
  f.service.stop(ref, true);
  assert.equal(f.store.load().folder, null);
  await f.next();
  assert.equal(f.store.load(), null);
  assert.equal(f.linked, false);
  assert.equal(f.reads, 0);
});

test('re-pairing the same host cannot revive a folder consent prompt', async t => {
  const f = await fixture(t);
  const entered = Promise.withResolvers(), choice = Promise.withResolvers();
  const starting = f.service.start(ref, () => { entered.resolve(); return choice.promise; });
  await Promise.race([entered.promise, starting.then(() => assert.fail('missing confirmation'))]);
  f.service.prepareRemoval(ref.routeId).commit();
  f.remote = { ...f.remote };
  choice.resolve(await f.confirm());
  await assert.rejects(starting);
  assert.equal(f.linked, false);
  assert.equal(f.store.load(), null);
});

test('removal revokes immediately while an interrupted read is pending and ignores its eventual completion', async t => {
  const f = await fixture(t);
  await f.service.start(ref, f.confirm);
  const entered = Promise.withResolvers(), release = Promise.withResolvers();
  f.beforeRead = () => { entered.resolve(); return release.promise; };
  const reading = f.next();
  await entered.promise;
  f.service.stop(ref, true);
  const revoke = f.next();
  try {
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(f.linked, false);
    assert.equal(f.store.load(), null);
  } finally {
    release.resolve();
    await Promise.all([reading, revoke]);
  }
  assert.equal(f.steps.filter(s => s.kind === 'revoke').length, 1);
  assert.equal(f.reads, 0);
  assert.equal(f.results.size, 0);
});

test('locking or removing the saved host while a step is in flight prevents file access and delivery', async t => {
  for (const mode of ['locked', 'forget']) {
    const f = await fixture(t);
    await f.service.start(ref, f.confirm);
    f.beforeRead = () => {
      if (mode === 'forget') f.service.prepareRemoval(ref.routeId).commit();
      else { f.mode = 'locked'; f.service.power(); }
    };
    await f.next();
    assert.equal(f.reads, 0);
    assert.equal(f.results.size, 0);
    if (mode === 'forget') assert.equal(f.store.load(), null);
  }
});
