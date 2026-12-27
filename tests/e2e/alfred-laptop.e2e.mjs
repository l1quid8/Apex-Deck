import assert from 'node:assert/strict';
import { join } from 'node:path';
import test from 'node:test';
import { PersonalAssistantsCollection } from '../../src/usePersonalAssistants.ts';
import { hostConnectionStore } from '../../src/hostConnections.ts';
import { openPhoneHost } from '../../src/phoneBackend.ts';
import { phoneShell } from '../../src/phoneShell.ts';
import { identityFor } from '../../src/phone/pairing.ts';
import { socketLink } from './link.mjs';
import { eventually, workspaceFixture } from './workspace-fixture.mjs';

function storage() {
  const map = new Map();
  return {
    get length() { return map.size; },
    key: index => [...map.keys()][index] ?? null,
    getItem: key => map.get(key) ?? null,
    setItem: (key, value) => map.set(key, value),
    removeItem: key => map.delete(key),
  };
}

for (const os of ['macos', 'windows']) test('single ' + os + ' pairing keeps local Alfred through laptop and phone restarts', { timeout: 60_000 }, async t => {
  const held = Promise.withResolvers();
  const fixture = await workspaceFixture(t, 'ad-laptop', { replyForPrompt: async () => {
    await held.promise;
    return 'Ready on the laptop.';
  } });
  t.after(() => held.resolve());
  const laptop = await fixture.host('laptop');
  const profile = { ...fixture.profile, access: 'read' };
  await laptop.client.call('session_save', { session: { version: 1, profiles: [profile], workspaces: [] } });
  const assistant = await laptop.client.call('personal_create', { name: 'Alfred', folder: fixture.root, profile, workspaceVersion: 4 });
  const ref = { hostId: laptop.hostId, assistantId: assistant.id };
  assert.notEqual(ref.hostId, 'local');
  const read = () => laptop.client.call('personal_get', { assistantId: ref.assistantId });
  const desktopStorage = storage();
  async function desktop() {
    const connection = hostConnectionStore('local', 'Laptop');
    connection.setStatus({ kind: 'connected', hostId: laptop.hostId });
    const backend = { host: { connection, id: 'local' }, supports: cap => laptop.client.hasCapability(cap),
      call: (...args) => laptop.client.call(...args) };
    const collection = new PersonalAssistantsCollection({ bridge: true, deviceStorage: desktopStorage,
      hosts: [{ id: 'local', name: 'Laptop', remote: false }], hostBackend: () => backend, offlineHost: () => false });
    await collection.refresh();
    assert.deepEqual(collection.snapshot().selected, ref);
    assert.equal(collection.snapshot().localHostId, ref.hostId);
    assert.equal(collection.snapshot().assistants.length, 1);
    return collection.lane(ref);
  }
  assert.equal((await desktop()).shared.enabled, false);
  const phoneStorage = storage();
  const endpoint = 'a'.repeat(64);
  const machine = { ...identityFor([], { name: 'Laptop', os, host: endpoint }),
    transport: 'iroh', hostEndpointId: endpoint, addrs: [], pairedAt: 1 };
  const sends = [];
  function phone() {
    const host = openPhoneHost(machine, async () => {
      const link = await socketLink(join(laptop.data, 'daemon.sock'));
      const send = link.send;
      return { ...link, send(line) {
        const { cmd, args } = JSON.parse(line);
        if (cmd === 'personal_send_checked' || cmd === 'personal_send') sends.push({ cmd, args });
        send(line);
      } };
    }, phoneShell({ machineName: machine.name }));
    const collection = new PersonalAssistantsCollection({ deviceStorage: phoneStorage, device: 'phone',
      hosts: [{ id: machine.id, name: machine.name, remote: true, transport: 'paired' }],
      hostBackend: () => host.backend, offlineHost: () => host.connection.get().status.kind !== 'connected' });
    const unwatch = collection.watch();
    const close = () => { unwatch(); host.close(); };
    t.after(close);
    return { close, collection, async connect() {
      await host.start();
      await eventually('the only verified assistant', () => !collection.lane(ref)?.offline && !!collection.lane(ref));
      assert.deepEqual(collection.snapshot().selected, ref);
    } };
  }

  const initial = phone();
  assert.equal(initial.collection.snapshot().queueOffline, undefined);
  await initial.connect();
  initial.collection.lane(ref).shared.set(true);
  assert.equal((await desktop()).shared.enabled, false);
  await laptop.stop();
  await eventually('warm offline lane', () => initial.collection.lane(ref)?.offline);
  await initial.collection.lane(ref).queueMessage('Send after wake one');
  assert.equal(initial.collection.lane(ref).delivery.pending[0].state, 'queued');
  initial.close();

  const cold = phone();
  assert.equal(cold.collection.lane(ref), null);
  assert.deepEqual(cold.collection.snapshot().selected, ref);
  cold.collection.snapshot().queueOffline('Send after wake two');
  const queued = cold.collection.snapshot().sharedDelivery.pending;
  assert.deepEqual(queued.map(item => item.state), ['queued', 'queued']);
  assert.deepEqual(sends, []);
  cold.close();

  await laptop.start();
  assert.equal(laptop.hostId, ref.hostId);
  assert.equal((await read()).events.length, 0);
  const resumed = phone();
  try {
    await resumed.connect();
    await eventually('both items saved', () => resumed.collection.lane(ref).delivery.pending.length === 0);
    assert.deepEqual(sends.map(({ cmd }) => cmd), ['personal_send_checked', 'personal_send_checked']);
    assert.deepEqual(sends.map(({ args }) => args.requestId), queued.map(item => item.id));
    for (const { args } of sends) {
      assert.equal(args.expectedHostId, ref.hostId);
      assert.equal(args.assistantId, ref.assistantId);
    }
    assert.deepEqual((await read()).messages.filter(row => row.role === 'assistant'), assistant.messages.filter(row => row.role === 'assistant'));
  } finally {
    resumed.close();
    held.resolve();
  }
  await eventually('laptop completes after the phone closes', async () => (await read()).messages.filter(row => row.text === 'Ready on the laptop.').length === 2);
  await laptop.stop();
  await laptop.start();
  const final = phone();
  await final.connect();
  const latest = await desktop();
  assert.equal(latest.assistant.messages.filter(row => row.text === 'Ready on the laptop.').length, 2);
  assert.deepEqual(latest.assistant.messages.filter(row => row.role === 'human').map(row => row.text), ['Send after wake one', 'Send after wake two']);
  assert.deepEqual(final.collection.lane(ref).assistant.messages, latest.assistant.messages);
  assert.equal(final.collection.lane(ref).delivery.pending.length, 0);
  assert.equal(sends.length, 2);
  final.close();
});
