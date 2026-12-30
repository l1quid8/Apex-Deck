import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { stripTypeScriptTypes } from 'node:module';
import { hostConnectionStore } from '../src/hostConnections.ts';
import { machineThreadKey } from '../src/phone/chatRoutes.ts';
import { watchThreadReconnect } from '../src/phone/threadReconnect.ts';
import { queueHears, queueSync } from '../src/phoneQueue.ts';
import { ParticipantQueues } from '../src/turnQueue.ts';
import { queuedPair } from './helpers/phone-post.mjs';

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
    syncHostHolds: (holds, syncActivity) => { log.push([label, 'holds', Object.keys(holds)]); syncActivity(); },
    started: id => log.push([label, 'started', id]),
    syncIdle: ids => ids.forEach(id => log.push([label, 'idle', id])),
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
  const queue = {items: [{}], state: {}, activityGuard: () => () => true, syncHostHolds: participants => holds.push(Object.keys(participants))};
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

test('a failed pause refresh keeps the last valid row without releasing queued work', async () => {
  const { queue, sent } = await queuedPair('host');
  const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), queue]]));
  a.connect();
  a.hear('shared', { type: 'state_changed' });
  a.reads[0].resolve(state([]));
  await tick();
  a.reads[1].reject(new Error('Connection lost'));
  await tick();
  assert.deepEqual(a.updates, [[a.key, []]]);
  assert.deepEqual(sent, []);
  a.dispose();
});

test('a pending post protects just its recipient and a live idle still counts before the receipt', async () => {
  const { queue, sent, receipt } = await queuedPair('host');
  queue.started('other');
  queue.idle('bot');
  await tick();
  const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), queue]]));
  a.connect();
  a.reads[0].resolve(state([]));
  await tick();
  assert.equal(queue.state.other, 'idle');
  assert.equal(queue.state.bot, 'working');
  queueHears(queue, { type: 'participant_idle', id: 'bot' });
  receipt.resolve();
  await tick();
  assert.deepEqual(sent, ['one', 'two']);
  a.dispose();
});

for (const delivery of ['host', 'plain']) for (const first of ['snapshot', 'receipt']) {
  test(`a reconnect retry during a ${delivery} post waits for the next idle (${first} first)`, async () => {
    const { queue, sent, receipt } = await queuedPair(delivery);
    const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), queue]]));
    a.connect();
    a.hear('shared', { type: 'state_changed' });
    queue.idle('bot');
    await tick();
    assert.deepEqual(sent, ['one']);
    a.reads[0].resolve(state([]));
    await tick();
    assert.equal(a.reads.length, 2);
    if (first === 'receipt') receipt.resolve();
    else a.reads[1].resolve(state([]));
    await tick();
    if (first === 'snapshot') receipt.resolve();
    else a.reads[1].resolve(state([]));
    await tick();
    assert.deepEqual(sent, ['one']);
    assert.deepEqual(queue.items.map(item => item.text), ['two']);
    queue.idle('bot');
    await tick();
    assert.deepEqual(sent, ['one', 'two']);
    a.dispose();
  });
}

test('a retry cannot release another message after the first post returned but before turn_started', async () => {
  const { queue, sent, receipt } = await queuedPair('host');
  const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), queue]]));
  a.connect();
  a.hear('shared', { type: 'state_changed' });
  receipt.resolve();
  queue.idle('bot');
  await tick();
  assert.deepEqual(sent, ['one']);
  a.reads[0].resolve(state([]));
  await tick();
  a.reads[1].resolve(state([]));
  await tick();
  assert.deepEqual(sent, ['one']);
  a.dispose();
});

for (const delivery of ['plain', 'host']) {
  test(`a new queue's first ${delivery} post can finish before the reconnect retry begins`, async () => {
    const queues = new Map();
    const a = machine('mac', queues);
    a.connect();
    const { queue, sent, receipt } = await queuedPair(delivery);
    queues.set(a.key, queue);
    const idle = { type: 'participant_idle', id: 'bot', recovery_seq: 2 };
    a.hear('shared', idle);
    queueHears(queue, idle);
    receipt.resolve();
    await tick();
    a.reads[0].resolve(state(['bot']));
    await tick();
    a.reads[1].resolve(state([], {}, 3));
    await tick();
    assert.deepEqual(sent, ['one']);
    a.drop();
    a.connect();
    a.reads[2].resolve(state([], {}, 4));
    await tick();
    assert.deepEqual(sent, ['one', 'two'], 'a later reconnect still recovers missed idle');
    a.dispose();
  });
}

for (const idle of ['participant', 'room', 'room during read']) {
  test(`reconnect before turn_started waits for the accepted message (idle: ${idle})`, async () => {
    const { queue, sent, receipt } = await queuedPair('host');
    const first = queue.items[0];
    const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), queue]]));
    a.connect();
    a.reads[0].resolve(state(['bot']));
    await tick();
    queue.idle('bot');
    receipt.resolve('running');
    await tick();
    assert.ok(first.hostMessageId);
    a.drop();
    const snapshot = status => ({
      ...state([]),
      snapshot: { clientMessages: {
        [first.hostMessageId]: { state: status, replySeqs: [] },
        unrelated: { state: 'running', replySeqs: [] },
      } },
    });
    a.connect();
    if (idle === 'room during read') a.hear('shared', { type: 'idle', recovery_seq: 2 });
    a.reads[1].resolve(snapshot('running'));
    await tick();
    assert.deepEqual(sent, ['one']);
    if (idle === 'participant') {
      queue.started('bot');
      queue.idle('bot');
    } else {
      // The participant could have finished offline just before the host
      // saved the terminal receipt. Room idle alone cannot release a post.
      if (idle === 'room') a.hear('shared', { type: 'idle', recovery_seq: 2 });
      assert.deepEqual(sent, ['one']);
      assert.equal(a.reads.length, 3);
      a.reads[2].resolve(snapshot('done'));
    }
    await tick();
    assert.deepEqual(sent, ['one', 'two']);
    a.dispose();
  });
}

test('a room idle receipt check cannot release a different worker or a newer post', async () => {
  const { queue, sent, receipt } = await queuedPair('host');
  const first = queue.items[0];
  const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), queue]]));
  a.connect();
  a.reads[0].resolve(state(['bot', 'other']));
  await tick();
  queue.idle('bot');
  receipt.resolve('running');
  await tick();
  a.hear('shared', { type: 'idle' });
  assert.equal(a.reads.length, 2);
  queue.idle('bot');
  await tick();
  assert.deepEqual(sent, ['one', 'two']);
  a.reads[1].resolve({ ...state([]), snapshot: { clientMessages: { [first.hostMessageId]: {state: 'done'} } } });
  await tick();
  assert.equal(queue.state.other, 'working');
  assert.equal(queue.state.bot, 'working');
  a.dispose();
});

for (const order of ['before', 'after', 'new pause']) {
  test(`two snapshots of a transfer distinguish the pause ID (${order} receipt)`, async () => {
    const { queue, sent, receipt } = await queuedPair('host');
    const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), queue]]));
    const b = machine('mac', new Map([[a.key, queue]]));
    const paused = pauseId => state([], { bot: { pauseId, queue: [] } });
    a.connect();
    b.connect();
    a.reads[0].resolve(paused('original'));
    await tick();
    assert.deepEqual(sent, ['one']);
    if (order === 'after') {
      receipt.resolve('running');
      await tick();
    }
    b.reads[0].resolve(paused(order === 'new pause' ? 'replacement' : 'original'));
    await tick();
    receipt.resolve('running');
    await tick();
    assert.deepEqual(sent, order === 'new pause' ? ['one', 'two'] : ['one']);
    queue.idle('bot');
    await tick();
    assert.deepEqual(sent, ['one', 'two']);
    a.dispose();
    b.dispose();
  });
}

for (const newerPause of [false, true]) {
  test(`a running transfer receipt invalidates only its old pause (new pause: ${newerPause})`, async () => {
    const { queue, sent, receipt } = await queuedPair('host');
    queue.syncHostHolds(['bot']);
    await tick();
    const guard = queue.activityGuard();
    if (newerPause) queue.syncHostHolds(['bot']);
    receipt.resolve('running');
    await tick();
    assert.deepEqual(sent, newerPause ? ['one', 'two'] : ['one']);
    queueSync(queue, [], guard, {});
    await tick();
    assert.deepEqual(sent, newerPause ? ['one', 'two'] : ['one']);
    queue.idle('bot');
    await tick();
    assert.deepEqual(sent, ['one', 'two']);
  });
}

for (const result of ['running', 'held', 'live idle']) {
  test(`an unpause snapshot during a transfer respects the ${result} outcome`, async () => {
    const { queue, sent, receipt } = await queuedPair('host');
    queue.syncHostHolds(['bot']);
    await tick();
    assert.deepEqual(sent, ['one']);
    queueSync(queue, [], queue.activityGuard(), {});
    if (result === 'live idle') queue.idle('bot');
    receipt.resolve(result === 'held' ? 'held' : 'running');
    await tick();
    assert.deepEqual(sent, result === 'running' ? ['one'] : ['one', 'two']);
    queue.idle('bot');
    await tick();
    assert.deepEqual(sent, ['one', 'two']);
  });
}

test('pause changes during recipient lookup invalidate a held snapshot', async () => {
  const targets = Promise.withResolvers(), sent = [];
  const queue = new ParticipantQueues(() => targets.promise, async () => {}, async () => {}, () => {},
    undefined, undefined, false, null, null, {
      enabled: () => true,
      post: async item => { sent.push(item.text); return { state: 'running' }; },
    });
  queue.started('bot');
  const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), queue]]));
  a.connect();
  const sending = queue.send('one');
  a.hear('shared', { type: 'state_changed' });
  targets.resolve(['bot']);
  await sending;
  a.reads[0].resolve(state(['bot'], { bot: {} }));
  await tick();
  assert.deepEqual(sent, []);
  a.reads[1].resolve(state([]));
  await tick();
  assert.deepEqual(sent, ['one']);
  a.dispose();
});

for (const status of ['running', 'held']) {
  test(`a reconnect transfers a held message before voice and respects its ${status} receipt`, async () => {
    const sent = [];
    const queue = new ParticipantQueues(async () => ['bot'], async text => { sent.push(text); }, async () => {}, () => {},
      undefined, undefined, false, null, null, {
        enabled: () => true,
        post: async item => { sent.push(item.text); return { state: status }; },
      });
    // Even when another worker finishes first, do not drain a half-applied snapshot.
    queue.started('other');
    queue.started('bot');
    await queue.send('typed');
    await queue.sendTo('voice', ['bot'], { requestId: 'spoken' });
    const a = machine('mac', new Map([[machineThreadKey('mac', 'shared'), queue]]));
    a.connect();
    a.reads[0].resolve(state([], { bot: {} }));
    await tick();
    assert.deepEqual(sent, status === 'running' ? ['typed'] : ['typed', 'voice']);
    queue.idle('bot');
    await tick();
    assert.deepEqual(sent, ['typed', 'voice']);
    a.dispose();
  });
}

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

test('a fresh queue read covers a first send still resolving recipients', async () => {
  const queues = new Map(), sent = [], targets = Promise.withResolvers();
  const a = machine('mac', queues);
  a.connect();
  const q = new ParticipantQueues(() => targets.promise, async text => { sent.push(text); }, async () => {}, () => {});
  q.started('bot');
  queues.set(a.key, q);
  const sending = q.send('first');
  await tick();
  assert.equal(q.items.length, 0);
  a.reads[0].resolve(state([]));
  await tick();
  targets.resolve(['bot']);
  await sending;
  assert.deepEqual(sent, []);
  assert.equal(a.reads.length, 2);
  a.reads[1].resolve(state([]));
  await tick();
  assert.deepEqual(sent, ['first']);
  a.dispose();
});

test('an older list read does not request another idle after the open thread released a message', async () => {
  const queues = new Map(), sent = [];
  const a = machine('mac', queues);
  a.connect();
  const q = new ParticipantQueues(async () => ['bot'], async text => { sent.push(text); }, async () => {}, () => {});
  q.started('bot');
  queues.set(a.key, q);
  await q.send('one');
  await q.send('two');
  queueSync(q, [], q.activityGuard());
  await tick();
  a.reads[0].resolve(state([]));
  await tick();
  assert.equal(a.reads.length, 1);
  assert.deepEqual(sent, ['one']);
  a.dispose();
});

test('leaving an open thread before reconnect finishes still clears the list row on its machine', async () => {
  const source = readFileSync(new URL('../src/phone/PhoneApp.tsx', import.meta.url), 'utf8');
  const start = source.indexOf('  const reconnectRooms =');
  const end = source.indexOf('  // Every machine reports', start);
  assert.ok(start >= 0 && end > start);
  const key = machineThreadKey('mac', 'shared');
  const openPaneRef = {current: key};
  const queues = new Map();
  const rooms = new Function('useEffectEvent', 'session', 'linkOfPane', 'queueKey', 'busy', 'queues', 'openPaneRef',
    stripTypeScriptTypes(source.slice(start, end)) + 'return reconnectRooms;')(
      fn => fn, {panes: [{id: 'shared', owner: 'mac'}, {id: 'shared', owner: 'vps'}, {id: 'quiet', owner: 'mac'}]},
      pane => ({id: pane.owner}), machineThreadKey, {[key]: ['worker']}, {current: queues}, openPaneRef);
  const a = machine('mac', queues, rooms);
  a.connect();
  openPaneRef.current = null;
  assert.deepEqual(a.reads.map(read => read.room), ['shared']);
  assert.deepEqual(rooms('vps'), []);
  a.reads[0].resolve(state([]));
  await tick();
  assert.deepEqual(a.updates, [[key, []]]);
  a.dispose();
});
