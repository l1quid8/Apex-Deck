import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { openPhoneHost } from '../../src/phoneBackend.ts';
import { webSocketConnect } from '../../src/daemon/webSocketLink.ts';
import { delay, eventually, workspaceFixture } from './workspace-fixture.mjs';

async function setup(t, replyForPrompt) {
  const f = await workspaceFixture(t, 'adw-alfred', { replyForPrompt });
  const host = await f.host('vps');
  const folder = path.join(f.root, 'files');
  const profile = { ...f.profile, access: 'read' };
  await host.client.call('session_save', { session: { version: 1, profiles: [profile], workspaces: [] } });
  const assistant = await host.client.call('personal_create', { name: 'Alfred', folder, profile, workspaceVersion: 4 });
  assert.equal(assistant.hostId, host.hostId);
  assert.deepEqual(assistant.machines, []);
  const ref = { assistantId: assistant.id };
  const { port } = JSON.parse(fs.readFileSync(path.join(host.data, 'daemon.json'), 'utf8'));
  const url = 'ws://127.0.0.1:' + port;
  const token = fs.readFileSync(path.join(host.data, 'daemon-token'), 'utf8').trim();
  const phone = openPhoneHost({ id: 'server', name: 'Server', kind: 'server', url, token },
    webSocketConnect(url), { quitStopsWork: false });
  t.after(() => phone.close());
  assert.equal((await phone.start()).host_id, host.hostId);
  assert.ok(phone.supports('alfred_worker_health_v1'));
  const status = () => host.client.call('personal_worker_health', ref);
  const read = () => host.client.call('personal_get', ref);
  const ready = await eventually('first worker tick', async () => {
    const current = await phone.backend.call('personal_worker_health', ref);
    return current.worker === 'ready' && current;
  });
  assert.equal(ready.provider, 'unverified');
  assert.ok(ready.lastTickAt > 0);
  return { host, folder, phone, ref, read, status };
}

for (const restart of [false, true]) {
  test(`VPS replies and runs a deferred read with neither client connected, ${restart ? 'with' : 'without'} restart`, { timeout: 60_000 }, async t => {
    const gate = Promise.withResolvers();
    t.after(() => gate.resolve());
    let calls = 0;
    const { host, folder, phone, ref, read, status } = await setup(t, async () => {
      calls++;
      await gate.promise;
      return { reply: 'Read queued.', task: { goal: 'Read the fixture', argv: ['cat', 'note.txt'], startInMinutes: 0.2 } };
    });
    const owner = host.hostId;
    fs.writeFileSync(path.join(folder, 'note.txt'), 'read on the server');
    const message = { ...ref, requestId: 'phone-1', text: 'Read note.txt in a few seconds.' };
    const accepted = await phone.backend.call('personal_send', message);
    assert.equal(accepted.duplicate, false);
    await eventually('provider call', () => calls === 1);
    phone.close();
    host.client.close();
    const disconnected = Date.now();
    gate.resolve();
    let stopping;
    if (restart) {
      await delay(4000);
      stopping = Date.now();
      await host.stop();
      await host.start({ connect: false });
    }
    await delay(Math.max(0, disconnected + 18_000 - Date.now()));
    const reconnected = Date.now();
    await host.connect();
    assert.equal(host.hostId, owner);
    assert.equal((await status()).provider, restart ? 'unverified' : 'succeeded');
    const replay = await host.client.call('personal_send', message);
    assert.ok(replay.duplicate);
    assert.equal(replay.eventId, accepted.eventId);
    const result = await read();
    assert.equal(result.tasks.length, 1);
    const [done] = result.tasks;
    const answer = result.messages.find(m => m.role === 'assistant' && m.text === 'Read queued.');
    assert.ok(answer && answer.at >= disconnected && answer.at <= (stopping ?? reconnected));
    assert.equal(done.fromEvent, accepted.eventId);
    assert.equal(done.status, 'done');
    assert.equal(done.receipts.length, 1);
    const [receipt] = done.receipts;
    assert.ok(receipt.startedAt >= disconnected + 12_000 && receipt.finishedAt <= reconnected);
    if (restart) assert.ok(receipt.startedAt > stopping);
    assert.equal(receipt.phase, 'verified');
    assert.match(receipt.outputExcerpt, /read on the server/);
    assert.equal(calls, 1);
  });
}

test('phone and desktop racing one request produce one turn and one recorded result', async t => {
  let calls = 0;
  const { host, phone, ref, read, status } = await setup(t, () => {
    calls++;
    return 'Server reply';
  });
  const request = { ...ref, requestId: 'same-turn', text: 'Please reply once.' };
  const attempts = await Promise.all(Array.from({ length: 16 }, (_, index) =>
    (index % 2 ? host.client : phone.backend).call('personal_send', request)));
  assert.equal(new Set(attempts.map(result => result.eventId)).size, 1);
  assert.equal(attempts.filter(result => !result.duplicate).length, 1);
  await assert.rejects(phone.backend.call('personal_send', { ...request, text: 'Other request' }), /already used/);
  const result = await eventually('saved response', async () => {
    const a = await read();
    return a.events.some(e => e.id === attempts[0].eventId && e.state === 'done') && a;
  });
  assert.equal(result.messages.filter(m => m.text === 'Server reply').length, 1);
  assert.equal(result.messages.filter(m => m.role === 'human').length, 1);
  assert.equal(calls, 1);
  assert.equal((await status()).provider, 'succeeded');
});

test('provider failure does not disable the worker and a subsequent phone request can recover', async t => {
  let fail = true;
  const { phone, ref, read, status } = await setup(t, () => fail ? new Error('Fixture provider unavailable') : 'Recovered');
  for (const state of ['failed', 'done']) {
    fail = state === 'failed';
    const { eventId } = await phone.backend.call('personal_send', { ...ref, requestId: 'provider-' + state, text: 'Check availability.' });
    await eventually(state, async () => (await read()).events.some(e => e.id === eventId && e.state === state));
    const health = await status();
    assert.equal(health.worker, 'ready');
    assert.equal(health.provider, fail ? 'failed' : 'succeeded');
    assert.equal(health.blockedReason, fail ? 'providerFailed' : null);
    assert.doesNotMatch(JSON.stringify(health), /Fixture provider|127\.0\.0\.1/);
  }
});
