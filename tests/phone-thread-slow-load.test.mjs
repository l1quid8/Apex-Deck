import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { interruptedWorkReplies } from '../src/workParticipantHolds.ts';
import { applyTurnEvent, busyAfter } from '../src/phoneWorking.ts';
import { needsFirstQueueRead, queueHears, queueSync } from '../src/phoneQueue.ts';
import { ParticipantQueues } from '../src/turnQueue.ts';
import { queuedPair } from './helpers/phone-post.mjs';
import { createRequire } from 'node:module';

// A big thread on a slow link must still arrive, however long it takes. These run PhoneApp's own load
// effect, sliced from the source, against a stand-in machine and a fake clock.
const { transform } = createRequire(import.meta.url)('sucrase');
const source = fs.readFileSync(new URL('../src/phone/PhoneApp.tsx', import.meta.url), 'utf8');
const slice = (s, e) => { const at = source.indexOf(s), end = source.indexOf(e, at); assert.ok(at >= 0 && end > at, s); return source.slice(at, end); };
const effect = transform(slice('  useEffect(() => {\n    if (!openPane || !openWorkspace)', '\n  // Who the message as typed'), { transforms: ['typescript'] }).code;
const settle = async () => { for (let i = 0; i < 5; i++) await new Promise((resolve) => setImmediate(resolve)); };
const thread = (count) => ({ snapshot: { transcript: Array.from({ length: count }, (_, i) => ({ seq: i + 1 })), participants: [], options: { policy: 'everyone' } }, approvals: [], active: [], live: true, cwd: '/p' });

/** Opens thread "big" on a stand-in Mac. `answer(n)` is what the Mac's nth thread request returns. */
async function openBigThread(t, answer, queue) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { createRoomRecovery, createRoomTotalsRefresh, representedRoomEvent } = await import(new URL('../src/roomRecovery.ts', import.meta.url).href);
  const { createStepsIndexLoader } = await import(new URL('../src/workSteps.ts', import.meta.url).href);
  const helpers = await import(new URL('../src/phone/threadCopies.ts', import.meta.url).href);
  const progress = await import(new URL('../src/turnProgress.ts', import.meta.url).href);
  const access = await import(new URL('../src/accessChange.ts', import.meta.url).href);
  const seen = { requests: 0, checks: [], loads: [] };
  const host = {
    machine: { id: 'mac', name: 'Mac' },
    supports: () => false,
    connection: { get: () => ({ status: { kind: 'connected' } }) },
    // "Are you there?": the Mac is busy sending the thread, so it can't answer in time.
    check: async (ms) => { seen.checks.push(ms); return 'replaced'; },
    backend: { roomSteps: async () => null, onRoomEvent: async receive => { seen.receive = event => receive('big', event); return () => {}; } },
  };
  const env = {
    ...helpers, ...progress, ...access, accessHeld: new Map(), keepAccessHeld: () => {}, interruptedWorkReplies, cardSession: 'mac-session',
    openPane: { id: 'big', workspaceId: 'ws', title: 'Big thread' }, openWorkspace: { id: 'ws' }, openHostId: 'mac', openLink: { id: 'mac', status: 'online' }, openPath: '/p', viewingPending: false,
    room: null, roomRef: { current: null }, questionLink: null,
    setRoom: (next) => { env.room = typeof next === 'function' ? next(env.room) : next; env.roomRef.current = env.room; },
    phoneHost: () => host, toLink: (status) => status.kind === 'connected' ? 'online' : 'offline', isChatSpace: () => false,
    threadKey: (pane, hostId) => `${hostId}:${pane.id}`, queueKey: (hostId, id) => JSON.stringify([hostId, id]),
    threadCopies: { current: { get: () => undefined } }, bgWatchers: { current: new Map() }, approvalWatchers: { current: new Map() },
    setThreadLoad: (next) => seen.loads.push(next), retryThreadLoad: { current: () => {} },
    loadRoomState: () => answer(++seen.requests), NEW_THREAD: {}, LOST: 'lost',
    createRoomRecovery, createRoomTotalsRefresh, representedRoomEvent, createStepsIndexLoader,
    loadedSteps: { current: new Map() }, refreshSteps: { current: () => {} }, setSavedSteps: () => {},
    setWaiting: () => {}, setBusy: update => { seen.busy = update(seen.busy ?? {}); }, setCuts: () => {},
    queues: { current: new Map(queue ? [[JSON.stringify(['mac', 'big']), queue]] : []) },
    applyTurnEvent, busyAfter, needsFirstQueueRead, queueSync, applyQuestionEvent: asks => asks,
    restoreQuestions: () => ({}), NO_ASKS: {}, workingFrom: () => ({}), toPerson: (config) => config,
    phoneTrace: () => ({ add() {} }), roughKb: () => 0, words: (error) => String(error?.message ?? error),
    requestAnimationFrame: () => 0, setNotice: () => {}, useEffect: (run) => run(),
  };
  new Function('env', `with(env){${effect}}`)(env);
  await settle();
  return { env, seen, wait: async (ms) => { t.mock.timers.tick(ms); await settle(); } };
}

test('a thread still loading after 10 s says so and waits for the same answer, without asking the Mac if it is there', async (t) => {
  let arrive;
  const { env, seen, wait } = await openBigThread(t, () => new Promise((resolve) => { arrive = resolve; }));
  assert.equal(seen.requests, 1);
  await wait(10_000);
  // Before: the Mac was asked "are you there?" behind the thread it was still sending, looked dead,
  // and the phone dialed again, threw the download away and started over every 10 s.
  assert.deepEqual(seen.checks, [], 'no are-you-there check while the thread is on its way');
  assert.deepEqual(seen.loads.at(-1), { key: JSON.stringify(['mac', 'big']), failed: null, slow: true }, 'says it is still loading');
  await wait(50_000);
  assert.equal(seen.requests, 1, 'the same download is kept, not asked for again');
  assert.deepEqual(seen.checks, []);
  assert.equal(env.room, null);
  // A minute in, the thread lands and replaces the loading screen.
  arrive(thread(3));
  await settle();
  assert.equal(env.room?.messages.length, 3);
  assert.equal(seen.loads.at(-1), null);
});

test('a thread load that really fails is tried again after a wait', async (t) => {
  const { env, seen, wait } = await openBigThread(t, (n) => n === 1 ? Promise.reject(new Error('refused')) : Promise.resolve(thread(2)));
  assert.deepEqual(seen.loads.at(-1), { key: JSON.stringify(['mac', 'big']), failed: 'refused' });
  assert.equal(seen.requests, 1);
  await wait(2000);
  assert.equal(seen.requests, 2);
  assert.equal(env.room?.messages.length, 2);
  assert.equal(seen.loads.at(-1), null);
  assert.deepEqual(seen.checks, []);
});

test('the open thread and list retain a newer turn while a delayed snapshot cannot release a second message', async t => {
  const sent = [];
  const queue = new ParticipantQueues(async () => ['bot'], async text => { sent.push(text); }, async () => {}, () => {});
  queue.started('bot');
  await queue.send('first');
  await queue.send('second');
  const read = Promise.withResolvers();
  const {env, seen} = await openBigThread(t, () => read.promise, queue);
  for (const event of [{ type: 'participant_idle', id: 'bot', recovery_seq: 2 }, { type: 'turn_started', id: 'other', recovery_seq: 3 }]) {
    queueHears(queue, event);
    seen.receive(event);
  }
  await settle();
  assert.deepEqual(sent, ['first']);
  read.resolve({ ...thread(1), recovery_seq: 1 });
  await settle();
  assert.deepEqual(Object.keys(env.room.working), ['other']);
  assert.deepEqual(seen.busy[JSON.stringify(['mac', 'big'])], ['other']);
  assert.deepEqual(sent, ['first']);
});

for (const delivery of ['host', 'plain']) for (const first of ['snapshot', 'receipt']) {
  test(`opening during a ${delivery} post waits for the next idle (${first} first)`, async t => {
    const { queue, sent, receipt } = await queuedPair(delivery);
    queue.idle('bot');
    await settle();
    assert.deepEqual(sent, ['one']);
    const read = Promise.withResolvers();
    await openBigThread(t, () => read.promise, queue);
    if (first === 'receipt') receipt.resolve();
    else read.resolve(thread(1));
    await settle();
    if (first === 'snapshot') receipt.resolve();
    else read.resolve(thread(1));
    await settle();
    assert.deepEqual(sent, ['one']);
    queue.idle('bot');
    await settle();
    assert.deepEqual(sent, ['one', 'two']);
  });
}

for (const delivery of ['plain', 'host']) {
  test(`opening just after a ${delivery} receipt still waits for the worker to start`, async t => {
    const { queue, sent, receipt } = await queuedPair(delivery);
    receipt.resolve();
    queue.idle('bot');
    await settle();
    await openBigThread(t, async () => thread(1), queue);
    assert.deepEqual(sent, ['one']);
    queue.started('bot');
    queue.idle('bot');
    await settle();
    assert.deepEqual(sent, ['one', 'two']);
  });

  test(`the first open-thread retry cannot release a second ${delivery} post before turn_started`, async t => {
    const first = Promise.withResolvers(), fresh = Promise.withResolvers();
    const { env, seen } = await openBigThread(t, n => n === 1 ? first.promise : fresh.promise);
    const { queue, sent, receipt } = await queuedPair(delivery);
    env.queues.current.set(JSON.stringify(['mac', 'big']), queue);
    const idle = { type: 'participant_idle', id: 'bot', recovery_seq: 2 };
    queueHears(queue, idle);
    seen.receive(idle);
    receipt.resolve();
    await settle();
    first.resolve({ ...thread(1), active: ['bot'], recovery_seq: 1 });
    await settle();
    assert.equal(seen.requests, 2);
    fresh.resolve({ ...thread(2), recovery_seq: 3 });
    await settle();
    assert.deepEqual(sent, ['one']);
    queue.idle('bot');
    await settle();
    assert.deepEqual(sent, ['one', 'two']);
  });
}

test('opening after a disconnect checks the accepted post before releasing its follow-up', async t => {
  let online = true;
  const sent = [];
  const queue = new ParticipantQueues(async () => ['bot'], async () => {}, async () => {}, () => {},
    undefined, () => online, false, null, null, {
      enabled: () => true,
      post: async (item, id) => { sent.push([item.text, id]); return { state: 'running' }; },
    });
  await queue.send('one');
  await queue.send('two');
  await settle();
  online = false;
  queue.availabilityChanged();
  online = true;
  queue.availabilityChanged();
  const snapshot = thread(1);
  snapshot.snapshot.clientMessages = { [sent[0][1]]: { state: 'running', replySeqs: [] } };
  await openBigThread(t, async () => snapshot, queue);
  assert.deepEqual(sent.map(([text]) => text), ['one']);
  queue.started('bot');
  queue.idle('bot');
  await settle();
  assert.deepEqual(sent.map(([text]) => text), ['one', 'two']);
});

test('a thread reopened after missing the entire turn can send again without a list refresh', async t => {
  let online = true;
  const sent = [];
  const queue = new ParticipantQueues(async () => ['bot'], async text => { sent.push(text); },
    async () => {}, () => {}, undefined, () => online);
  await queue.send('one');
  online = false;
  queue.availabilityChanged();
  online = true;
  queue.availabilityChanged();
  await openBigThread(t, async () => thread(2), queue);
  await queue.send('two');
  assert.deepEqual(sent, ['one', 'two']);
});

for (const paused of [true, false]) {
  test(`a pause change during load invalidates old ${paused ? 'held' : 'idle'} state until the latest refresh`, async t => {
    const { queue, sent, receipt } = await queuedPair('host');
    receipt.resolve();
    const read = Promise.withResolvers(), next = Promise.withResolvers(), latest = Promise.withResolvers();
    const { env, seen } = await openBigThread(t, () => read.promise, queue);
    const host = env.phoneHost();
    host.supports = capability => capability === 'participant_holds_v1';
    const requests = [next, latest];
    host.backend.call = () => requests.shift().promise;
    seen.receive({ type: 'state_changed', recovery_seq: 2 });
    seen.receive({ type: 'turn_started', id: 'other', recovery_seq: 3 });
    const old = thread(1);
    if (paused) old.snapshot.participantHolds = { participants: { bot: { pauseId: 'old' } } };
    read.resolve({ ...old, active: paused ? ['bot'] : [], recovery_seq: 1 });
    await settle();
    assert.deepEqual(sent, []);
    assert.ok(!env.room.holds?.participants.bot);
    assert.ok(seen.busy[JSON.stringify(['mac', 'big'])].includes('other'));
    seen.receive({ type: 'state_changed', recovery_seq: 4 });
    next.resolve({ ...old, active: [], recovery_seq: 3 });
    await settle();
    assert.deepEqual(sent, []);
    latest.resolve({ ...thread(2), active: ['other'], recovery_seq: 4 });
    await settle();
    assert.deepEqual(sent, ['one']);
    assert.deepEqual(queue.items.map(item => item.text), ['two']);
  });
}

test('a queue first created while the thread loads reconciles once from a fresh read', async t => {
  const first = Promise.withResolvers(), fresh = Promise.withResolvers(), sent = [];
  const {env, seen} = await openBigThread(t, n => n === 1 ? first.promise : fresh.promise);
  const queue = new ParticipantQueues(async () => ['bot'], async text => { sent.push(text); }, async () => {}, () => {});
  queue.started('bot');
  env.queues.current.set(JSON.stringify(['mac', 'big']), queue);
  await queue.send('new reply');
  first.resolve(thread(1));
  await settle();
  assert.deepEqual(sent, []);
  assert.equal(seen.requests, 2);
  fresh.resolve(thread(2));
  await settle();
  assert.deepEqual(sent, ['new reply']);
  assert.equal(seen.requests, 2);
});

test('a first send still resolving recipients at load time does not get stuck on cached activity', async t => {
  const first = Promise.withResolvers(), fresh = Promise.withResolvers(), targets = Promise.withResolvers(), sent = [];
  const {env, seen} = await openBigThread(t, n => n === 1 ? first.promise : fresh.promise);
  const queue = new ParticipantQueues(() => targets.promise, async text => { sent.push(text); }, async () => {}, () => {});
  queue.started('bot');
  env.queues.current.set(JSON.stringify(['mac', 'big']), queue);
  const sending = queue.send('first');
  await settle();
  assert.equal(queue.items.length, 0);
  first.resolve(thread(1));
  await settle();
  targets.resolve(['bot']);
  await sending;
  assert.deepEqual(sent, []);
  assert.equal(seen.requests, 2);
  fresh.resolve(thread(2));
  await settle();
  assert.deepEqual(sent, ['first']);
});
