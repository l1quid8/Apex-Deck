import test from 'node:test';
import assert from 'node:assert/strict';
import { hostConnectionStore } from '../src/hostConnections.ts';
import { machineThreadKey } from '../src/phone/chatRoutes.ts';
import { watchThreadReconnect } from '../src/phone/threadReconnect.ts';
import { queueHears } from '../src/phoneQueue.ts';
import { ParticipantQueues } from '../src/turnQueue.ts';

const tick = () => new Promise(resolve => setImmediate(resolve));
const state = (active, holds = {}, seq = 1) => ({
  active, snapshot: { participantHolds: { participants: holds } }, recovery_seq: seq,
});

function machine(id, queues = new Map(), rooms = () => ['shared']) {
  const connection = hostConnectionStore(id, id);
  const reads = [], updates = [];
  const host = { machine: { id }, connection, backend: {
    roomState(room) {
      const request = Promise.withResolvers();
      reads.push({ room, ...request });
      return request.promise;
    },
  } };
  const watcher = watchThreadReconnect(host, rooms, queues, (key, active) => updates.push([key, active]));
  return { ...watcher, reads, updates, connection, key: machineThreadKey(id, 'shared'),
    connect: () => connection.setStatus({ kind: 'connected', hostId: id }),
    drop: () => connection.setStatus({ kind: 'reconnecting' }),
  };
}

test('overlapping reconnects on machines with identical room IDs settle independently in either order', async () => {
  for (const first of ['mac', 'vps']) {
    const a = machine('mac'), b = machine('vps');
    a.connect();
    b.connect();
    a.connection.rename('Studio');
    b.connect();
    assert.deepEqual([a.reads.length, b.reads.length], [1, 1]);
    const clear = () => a.reads[0].resolve(state([]));
    const start = () => b.reads[0].resolve(state(['worker']));
    (first === 'mac' ? clear : start)();
    await tick();
    (first === 'mac' ? start : clear)();
    await tick();
    assert.deepEqual(a.updates, [[a.key, []]]);
    assert.deepEqual(b.updates, [[b.key, ['worker']]]);
    a.dispose();
    b.dispose();
  }
});

test('a reconnect within one render rejects the old result, a later disconnect and disposal reject pending reads', async () => {
  const a = machine('mac');
  a.connect();
  a.drop();
  a.connect();
  a.reads[1].resolve(state(['new']));
  a.reads[0].resolve(state([]));
  await tick();
  a.drop();
  a.connect();
  a.drop();
  a.reads[2].reject(new Error('no group chat with id shared'));
  await tick();
  a.connect();
  a.dispose();
  a.reads[3].resolve(state(['late']));
  a.drop();
  a.connect();
  await tick();
  assert.equal(a.reads.length, 4);
  assert.deepEqual(a.updates, [[a.key, ['new']]]);
});

test('events during a slow read keep new work and remove only the workers that finished', async () => {
  const a = machine('mac');
  a.connect();
  a.hear('other', {type: 'idle'});
  a.hear('shared', {type: 'participant_idle', id: 'done', recovery_seq: 3});
  a.hear('shared', {type: 'turn_started', id: 'new', recovery_seq: 4});
  a.hear('shared', {type: 'activity', id: 'new', recovery_seq: 5});
  a.reads[0].resolve(state(['done', 'continuing'], {}, 2));
  await tick();
  a.drop();
  a.connect();
  a.hear('shared', {type: 'idle', recovery_seq: 6});
  a.reads[1].resolve(state(['later'], {}, 7));
  await tick();
  a.drop();
  a.connect();
  a.hear('shared', {type: 'idle'});
  a.hear('shared', {type: 'turn_started', id: 'latest'});
  a.reads[2].resolve(state(['old']));
  await tick();
  assert.deepEqual(a.updates, [[a.key, ['continuing', 'new']], [a.key, ['later']], [a.key, ['latest']]]);
  a.dispose();
});

test('a transient read error never invents idle or releases queued work, a missing thread clears only the row', async () => {
  const sent = [];
  const queue = new ParticipantQueues(async () => ['worker'], async text => { sent.push(text); }, async () => {}, () => {});
  queue.started('worker');
  await queue.send('waiting');
  const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), queue]]));
  a.connect();
  a.reads[0].reject(new Error('Connection lost'));
  await tick();
  assert.deepEqual(a.updates, []);
  a.drop();
  a.connect();
  a.reads[1].reject(new Error('no group chat with id shared'));
  await tick();
  assert.deepEqual(a.updates, [[a.key, []]]);
  assert.deepEqual(sent, []);
  assert.equal(queue.state.worker, 'working');
  a.dispose();
});

test('only the current queue on the receiving machine gets holds before active workers are reconciled', async () => {
  const log = [];
  const queue = label => ({
    items: [{}], state: {old: 'working'}, activityGuard: () => () => true,
    syncHostHolds: ids => log.push([label, 'holds', ids]),
    started: id => log.push([label, 'started', id]),
    idle: id => log.push([label, 'idle', id]),
  });
  const queues = new Map(['mac', 'vps'].map(id => [machineThreadKey(id, 'shared'), queue(id)]));
  const a = machine('mac', queues);
  a.connect();
  a.reads[0].resolve(state(['new'], {paused: {}}));
  await tick();
  a.drop();
  a.connect();
  queues.set(a.key, queue('replacement'));
  a.reads[1].resolve(state([]));
  await tick();
  assert.deepEqual(log, [['mac', 'holds', ['paused']], ['mac', 'started', 'new'], ['mac', 'idle', 'old']]);
  a.dispose();
});

test('a pause change during reconnect refreshes the pending queue without losing the finished row', async () => {
  const holds = [];
  const queue = {items: [{}], state: {}, activityGuard: () => () => true, syncHostHolds: ids => holds.push(ids)};
  const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), queue]]));
  a.connect();
  a.hear('shared', {type: 'state_changed'});
  a.hear('shared', {type: 'state_changed'});
  a.reads[0].resolve(state(['old']));
  await tick();
  assert.deepEqual(holds, []);
  assert.equal(a.reads.length, 2);
  a.reads[1].resolve(state([], {paused: {}}));
  await tick();
  assert.deepEqual(holds, [['paused']]);
  assert.deepEqual(a.updates, [[a.key, []]]);
  a.dispose();
});

test('one idle during a slow read releases only one queued message, even after the room idle', async () => {
  const sent = [];
  const q = new ParticipantQueues(async () => ['bot'], async text => { sent.push(text); }, async () => {}, () => {});
  q.started('bot');
  await q.send('one');
  await q.send('two');
  const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), q]]));
  a.connect();
  for (const event of [{ type: 'participant_idle', id: 'bot', recovery_seq: 2 }, { type: 'idle', recovery_seq: 3 }]) {
    a.hear('shared', event);
    queueHears(q, event);
  }
  await tick();
  assert.deepEqual(sent, ['one']);
  a.reads[0].resolve(state([]));
  await tick();
  assert.deepEqual(a.updates, [[a.key, []]]);
  assert.deepEqual(sent, ['one']);
  queueHears(q, { type: 'participant_idle', id: 'bot' });
  await tick();
  assert.deepEqual(sent, ['one', 'two']);
  a.dispose();
});

test('a bot reply hides activity but only recipient idle frees the queue', async () => {
  const sent = [];
  const q = new ParticipantQueues(async () => ['bot'], async text => { sent.push(text); }, async () => {}, () => {});
  q.started('bot');
  await q.send('waiting');
  const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), q]]));
  a.connect();
  const reply = {type: 'message_added', message: {speaker: {kind: 'bot', id: 'bot'}}};
  a.hear('shared', reply);
  queueHears(q, reply);
  a.reads[0].resolve(state(['bot']));
  await tick();
  assert.deepEqual(a.updates, [[a.key, []]]);
  assert.deepEqual(sent, []);
  a.dispose();
});

test('a first send during reconnect waits for a fresh snapshot of its new queue', async () => {
  const queues = new Map(), sent = [];
  const a = machine('mac', queues);
  a.connect();
  const q = new ParticipantQueues(async () => ['bot'], async text => { sent.push(text); }, async () => {}, () => {});
  q.started('bot');
  queues.set(a.key, q);
  await q.send('first');
  a.reads[0].resolve(state([]));
  await tick();
  assert.deepEqual(sent, []);
  assert.equal(a.reads.length, 2);
  a.reads[1].resolve(state([]));
  await tick();
  assert.deepEqual(sent, ['first']);
  a.dispose();
});
