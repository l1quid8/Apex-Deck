import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { hostConnectionStore } from '../src/hostConnections.ts';
import { busyAfter } from '../src/phoneWorking.ts';
import { machineThreadKey } from '../src/phone/chatRoutes.ts';
import { createApprovalTracker } from '../src/phone/watchApprovals.ts';

const tick = () => new Promise(resolve => setImmediate(resolve));
const card = (request, id = 'bot') => ({ id, request });
const snapshot = (seq, ...approvals) => ({ recovery_seq: seq, approvals });
const list = rooms => ({ rooms });
const asked = (seq, request, id = 'bot') => ({ type: 'approval_requested', id, request, action: {}, recovery_seq: seq });
const answered = (seq, request, id = 'bot') => ({ type: 'approval_resolved', id, request, approved: true, recovery_seq: seq });

function computer(id, supported = true) {
  const connection = hostConnectionStore(id, id);
  const reads = [];
  const host = { machine: { id }, connection, supports: () => supported, backend: {
    roomApprovalsList() {
      const read = Promise.withResolvers();
      reads.push(read);
      return read.promise;
    },
  } };
  return { host, reads, connection,
    connect: () => connection.setStatus({ kind: 'connected', hostId: id }),
    drop: () => connection.setStatus({ kind: 'reconnecting' }),
  };
}

function phone(id = 'mac', supported = true) {
  const labels = {};
  const tracker = createApprovalTracker((key, requests) => { labels[key] = requests; });
  const machine = computer(id, supported);
  const watcher = tracker.watch(machine.host);
  const waiting = (room = 'r', host = id) => labels[machineThreadKey(host, room)] ?? [];
  const reply = async (rooms, index = machine.reads.length - 1) => {
    machine.reads[index].resolve(list(rooms));
    await tick();
  };
  return { ...machine, watcher, tracker, waiting, reply };
}

test('an approval pending before the app launched shows as waiting', async () => {
  const p = phone();
  p.connect();
  await p.reply({ r: snapshot(4, card('a')), quiet: snapshot(2) });
  assert.deepEqual(p.waiting(), ['a']);
  assert.deepEqual(p.waiting('quiet'), []);
});

test('after a gap that could not resume, an answered label clears and a new one appears', async () => {
  const p = phone();
  p.connect();
  await p.reply({ old: snapshot(40, card('a')), closed: snapshot(50, card('c')) });
  p.drop();
  assert.deepEqual(p.waiting('old'), ['a'], 'labels stay while offline');
  p.connection.setStatus({ kind: 'resync' });
  p.connect();
  // The helper restarted, so its numbers start over and one thread is no longer open.
  await p.reply({ old: snapshot(1), fresh: snapshot(2, card('b')) });
  assert.deepEqual(p.waiting('old'), []);
  assert.deepEqual(p.waiting('closed'), []);
  assert.deepEqual(p.waiting('fresh'), ['b']);
});

test('events that arrive during the read are applied on top of it', async () => {
  const p = phone();
  p.connect();
  p.watcher.hear('r', answered(6, 'a'));
  p.watcher.hear('r', asked(7, 'b'));
  p.watcher.hear('later', asked(9, 'c'));
  await p.reply({ r: snapshot(5, card('a')) });
  assert.deepEqual(p.waiting(), ['b']);
  assert.deepEqual(p.waiting('later'), ['c'], 'a thread opened after the list was made');
});

test('late events already covered by a read neither restore nor clear a label', async () => {
  const p = phone();
  p.connect();
  await p.reply({ r: snapshot(10, card('new')), done: snapshot(10) });
  p.watcher.hear('done', asked(8, 'old'));
  p.watcher.hear('r', { type: 'idle', recovery_seq: 9 });
  assert.deepEqual(p.waiting('done'), []);
  assert.deepEqual(p.waiting(), ['new']);
  p.watcher.hear('done', asked(11, 'next'));
  assert.deepEqual(p.waiting('done'), ['next']);
});

test('a thread opened during the read keeps the newer answer, whichever replies first', async () => {
  for (const threadFirst of [true, false]) {
    for (const [listSeq, threadSeq, expected] of [[5, 7, 'thread'], [7, 5, 'list']]) {
      const p = phone();
      p.connect();
      const read = p.watcher.beginRoomRead('r');
      const thread = () => read.apply(snapshot(threadSeq, card('thread')));
      const all = () => p.reply({ r: snapshot(listSeq, card('list')) });
      if (threadFirst) { thread(); await all(); } else { await all(); thread(); }
      assert.deepEqual(p.waiting(), [expected], `thread first: ${threadFirst}, list ${listSeq}, thread ${threadSeq}`);
    }
  }
});

test('a thread opened after the list was made is not cleared by it', async () => {
  const p = phone();
  p.connect();
  p.watcher.beginRoomRead('r').apply(snapshot(8, card('a')));
  await p.reply({});
  assert.deepEqual(p.waiting(), ['a']);
});

test('an abandoned or replaced thread read is ignored', () => {
  const p = phone();
  const first = p.watcher.beginRoomRead('r');
  first.cancel();
  first.apply(snapshot(1, card('a')));
  assert.deepEqual(p.waiting(), []);
  const second = p.watcher.beginRoomRead('r');
  const third = p.watcher.beginRoomRead('other');
  first.cancel();
  second.apply(snapshot(2, card('b')));
  third.apply(snapshot(2, card('c')));
  assert.deepEqual(p.waiting(), []);
  assert.deepEqual(p.waiting('other'), ['c']);
});

test('answering one approval or stopping one agent keeps the label for the other', async () => {
  const p = phone();
  p.connect();
  await p.reply({ r: snapshot(3, card('a', 'one'), card('b', 'two'), card('c', 'three')) });
  p.watcher.answered('r', 'a');
  assert.deepEqual(p.waiting(), ['b', 'c']);
  p.watcher.hear('r', { type: 'participant_idle', id: 'two', recovery_seq: 4 });
  assert.deepEqual(p.waiting(), ['c']);
  p.watcher.hear('r', { type: 'stopped', recovery_seq: 5 });
  assert.deepEqual(p.waiting(), []);
});

test('an answer given on this phone survives an older reply still on its way', async () => {
  const p = phone();
  p.connect();
  const read = p.watcher.beginRoomRead('r');
  p.watcher.answered('r', 'a');
  await p.reply({ r: snapshot(3, card('a'), card('b')) });
  read.apply(snapshot(3, card('a'), card('b')));
  assert.deepEqual(p.waiting(), ['b']);
});

test('a failed read keeps the labels and tries again after 2, 4, 8, then every 30 seconds', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const p = phone();
  p.connect();
  await p.reply({ r: snapshot(1, card('a')) });
  p.drop();
  p.connect();
  let reads = 2;
  for (const seconds of [2, 4, 8, 30, 30]) {
    p.reads.at(-1).reject(new Error('busy'));
    await tick();
    assert.deepEqual(p.waiting(), ['a']);
    t.mock.timers.tick(seconds * 1000 - 1);
    assert.equal(p.reads.length, reads);
    t.mock.timers.tick(1);
    assert.equal(p.reads.length, ++reads, `retried after ${seconds} s`);
  }
  await p.reply({ r: snapshot(2) });
  assert.deepEqual(p.waiting(), []);
});

test('a disconnect drops the read in flight and any retry', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const p = phone();
  p.connect();
  p.drop();
  await p.reply({ r: snapshot(9, card('stale')) });
  assert.deepEqual(p.waiting(), []);
  p.connect();
  p.reads[1].reject(new Error('busy'));
  await tick();
  p.drop();
  t.mock.timers.tick(60_000);
  assert.equal(p.reads.length, 2);
});

test('two computers with the same thread id stay separate', async () => {
  const p = phone();
  const vps = computer('vps');
  const other = p.tracker.watch(vps.host);
  p.connect();
  vps.connect();
  await p.reply({ r: snapshot(1, card('mac-ask')) });
  vps.reads[0].resolve(list({ r: snapshot(1, card('vps-ask')) }));
  await tick();
  p.drop();
  p.connect();
  await p.reply({});
  assert.deepEqual(p.waiting(), []);
  assert.deepEqual(p.waiting('r', 'vps'), ['vps-ask']);
  other.stop();
});

test('watching a computer again replaces the labels it left', async () => {
  const p = phone();
  p.connect();
  await p.reply({ r: snapshot(1, card('a')) });
  p.watcher.stop();
  p.tracker.watch(p.host);
  await p.reply({});
  assert.deepEqual(p.waiting(), []);
});

test('an older computer is not asked and keeps working from events and opened threads', () => {
  const p = phone('mac', false);
  p.connect();
  assert.equal(p.reads.length, 0);
  p.watcher.hear('r', asked(5, 'a'));
  p.watcher.hear('r', { type: 'idle', recovery_seq: 6 });
  assert.deepEqual(p.waiting(), ['a']);
  p.watcher.beginRoomRead('r').apply(snapshot(7, card('b')));
  assert.deepEqual(p.waiting(), ['b']);
  // It counts a reopened thread from zero again.
  p.watcher.hear('r', asked(1, 'c'));
  assert.deepEqual(p.waiting(), ['b', 'c']);
});

// PhoneApp's own machine-events effect, sliced from the source.
const { transform } = createRequire(import.meta.url)('sucrase');
const source = readFileSync(new URL('../src/phone/PhoneApp.tsx', import.meta.url), 'utf8');

test('PhoneApp shows a pending approval on connect without the thread being opened', async () => {
  const start = source.indexOf('  // Every machine reports every thread');
  const end = source.indexOf('  // Every paired machine', start);
  assert.ok(start >= 0 && end > start);
  const effect = transform(source.slice(start, end), { transforms: ['typescript'] }).code;
  const p = computer('mac');
  let waiting = {}, receive;
  p.host.backend.onRoomEvent = async cb => { receive = cb; return () => {}; };
  const env = {
    hosts: [p.host], busyAfter, queueKey: machineThreadKey, reconnectRooms: () => [], queues: { current: new Map() },
    watchThreadReconnect: () => ({ hear() {}, dispose() {} }), watchBackgroundCommands: () => ({ stop() {} }),
    approvalTracker: createApprovalTracker((key, requests) => { waiting[key] = requests; }),
    approvalWatchers: { current: new Map() }, bgWatchers: { current: new Map() },
    setBusy: () => {}, setSeen: () => {}, openPaneRef: { current: null }, useEffect: run => run(),
  };
  new Function('env', `with(env){${effect}}`)(env);
  p.connect();
  p.reads[0].resolve(list({ r: snapshot(1, card('a')) }));
  await tick();
  assert.deepEqual(waiting[machineThreadKey('mac', 'r')], ['a']);
  receive('r', answered(2, 'a'));
  assert.deepEqual(waiting[machineThreadKey('mac', 'r')], []);
});
