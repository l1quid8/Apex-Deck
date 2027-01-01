import test from 'node:test';
import assert from 'node:assert/strict';
import { hostConnectionStore } from '../src/hostConnections.ts';
import { watchBackgroundCommands } from '../src/phone/watchBackgroundCommands.ts';
import { hostRoomKey, replaceHostBackgroundCommands } from '../src/composerStatus.ts';

function machine(id, state) {
  const connection = hostConnectionStore(id, id);
  const reads = [];
  let emit;
  const backend = {
    onRoomBackgroundCommandsChanged: async cb => { emit = cb; return () => { emit = undefined; }; },
    roomBackgroundCommandsList: () => {
      const read = Promise.withResolvers();
      reads.push(read);
      return read.promise;
    },
  };
  const { stop, beginRoomRead } = watchBackgroundCommands({ connection, backend }, (rooms, time) => {
    state.all = replaceHostBackgroundCommands(state.all, id, rooms);
    if (time !== undefined) state[id] = time;
  }, (room, commands, time) => {
    const key = hostRoomKey(id, room);
    if (commands.length) state.all[key] = commands;
    else delete state.all[key];
    if (time !== undefined) state[id] = time;
  });
  return {
    stop, reads, beginRoomRead,
    connect: () => connection.setStatus({ kind: 'connected' }),
    drop: () => connection.setStatus({ kind: 'connecting' }),
    event: (room, commands) => emit(room, commands, 20),
    async reply(index, commands) {
      reads[index].resolve({ commands, hostNow: 10 });
      await reads[index].promise;
    },
  };
}

test('overlapping phone reconnects refresh both machines independently, in either reply order', async () => {
  for (const reverse of [true, false]) {
    const state = { all: {} };
    const a = machine('a', state);
    const b = machine('b', state);
    a.connect();
    b.connect();
    await a.reply(0, { shared: ['old-a'] });
    await b.reply(0, { shared: ['old-b'] });
    a.drop();
    b.drop();
    a.connect();
    b.connect();
    a.connect();
    assert.equal(a.reads.length, 2);
    if (reverse) await b.reply(1, { shared: ['new-b'] });
    await a.reply(1, {});
    if (!reverse) await b.reply(1, { shared: ['new-b'] });
    assert.deepEqual(state.all, { [hostRoomKey('b', 'shared')]: ['new-b'] });
    a.stop();
    b.stop();
  }
});

test('late lists cannot undo live starts and finishes, cross a reconnect or update after disposal', async () => {
  const state = { all: {} };
  const a = machine('a', state);
  a.connect();
  a.drop();
  a.connect();
  a.event('finished', []);
  a.event('started', ['live']);
  await a.reply(0, { previous: ['obsolete'] });
  await a.reply(1, { finished: ['stale'], unchanged: ['active'] });
  assert.deepEqual(state.all, {
    [hostRoomKey('a', 'started')]: ['live'],
    [hostRoomKey('a', 'unchanged')]: ['active'],
  });
  assert.equal(state.a, 20);
  a.drop();
  a.connect();
  a.stop();
  const before = state.all;
  await a.reply(2, {});
  assert.equal(state.all, before);
  a.connect();
  assert.equal(a.reads.length, 3);
});

test('room reads respect newer events, keep other rooms and machines independent and protect the clock', async () => {
  const state = { all: {} };
  const a = machine('a', state);
  const b = machine('b', state);
  a.connect();
  b.connect();
  const aReply = a.beginRoomRead('shared');
  const bReply = b.beginRoomRead('shared');
  a.event('shared', []);
  b.event('other', ['live']);
  aReply({ backgroundCommands: ['finished'], hostNow: 1 });
  bReply({ backgroundCommands: ['new'], hostNow: 2 });
  await a.reply(0, { shared: ['obsolete'] });
  await b.reply(0, { shared: ['old'], untouched: ['kept'] });
  assert.deepEqual(state.all, {
    [hostRoomKey('b', 'shared')]: ['new'],
    [hostRoomKey('b', 'other')]: ['live'],
    [hostRoomKey('b', 'untouched')]: ['kept'],
  });
  assert.equal(state.a, 20);
  assert.equal(state.b, 20);
  a.stop();
  b.stop();
});

test('new room reads, disconnect and disposal invalidate the previous phone read', async () => {
  const state = { all: {} };
  const a = machine('a', state);
  a.connect();
  const previous = a.beginRoomRead('previous');
  const current = a.beginRoomRead('room');
  const stale = { backgroundCommands: ['old'], hostNow: 1 };
  previous(stale);
  current({ backgroundCommands: [], hostNow: 15 });
  await a.reply(0, { room: ['finished'] });
  assert.deepEqual(state.all, {});
  assert.equal(state.a, 15);
  const offline = a.beginRoomRead('room');
  a.drop();
  a.connect();
  await a.reply(1, { room: ['fresh'] });
  offline(stale);
  const disposed = a.beginRoomRead('room');
  a.stop();
  disposed(stale);
  assert.deepEqual(state.all, { [hostRoomKey('a', 'room')]: ['fresh'] });
  assert.equal(state.a, 10);
});
