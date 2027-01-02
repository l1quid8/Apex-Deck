import test from 'node:test';
import assert from 'node:assert/strict';
import { copyLastOutput, endingState, endTerminal, endTerminalOnce, listingTerminals, mayHaveEnded, onEndingChange, renameTerminal, resizePhoneTerminal } from '../src/phone/terminalActions.ts';
import { LOST } from '../src/daemon/client.ts';

test('rename and End call their backend commands', async () => {
  const calls = [];
  const backend = { ptyRename: async (...args) => calls.push(['rename', ...args]), ptyKill: async (...args) => calls.push(['kill', ...args]) };
  await renameTerminal(backend, 'term-1', 'tests');
  await endTerminal(backend, 'term-1');
  assert.deepEqual(calls, [['rename', 'term-1', 'tests'], ['kill', 'term-1']]);
});

test('Copy last output uses only the supplied clipboard stub', async () => {
  const calls = [];
  const clipboard = async (text) => { calls.push(text); return true; };
  assert.equal(await copyLastOutput('recent output', clipboard), true);
  assert.deepEqual(calls, ['recent output']);
});

test('terminal resize never changes a Mac-owned pane', async () => {
  const calls = [];
  const backend = { ptyResize: async (...args) => calls.push(args) };
  assert.equal(await resizePhoneTerminal(backend, 'pane-1', 80, 24), false);
  assert.deepEqual(calls, []);
  assert.equal(await resizePhoneTerminal(backend, 'phone-1', 80, 24), true);
  assert.deepEqual(calls, [['phone-1', 80, 24]]);
});

const deferred = () => { let resolve, reject; const promise = new Promise((a, b) => { resolve = a; reject = b; }); return { promise, resolve, reject }; };

test('one end request at a time for each computer and terminal', async () => {
  const calls = [], replies = [];
  const backend = { ptyKill: (id) => { calls.push(id); const reply = deferred(); replies.push(reply); return reply.promise; } };
  let changes = 0;
  const off = onEndingChange(() => changes++);
  const first = endTerminalOnce(backend, 'pc', 'one');
  assert.equal(endTerminalOnce(backend, 'pc', 'one'), null);
  const other = endTerminalOnce(backend, 'mac', 'one');
  assert.deepEqual(calls, ['one', 'one']);
  assert.equal(endingState('pc', 'one'), 'sending');
  replies[0].resolve(); replies[1].reject(new Error('refused'));
  await first;
  await assert.rejects(other, /refused/);
  assert.equal(endingState('pc', 'one'), undefined);
  assert.equal(endingState('mac', 'one'), undefined, 'an ordinary failure can be tried again');
  assert.equal(changes, 4);
  off();
});

test('a dropped connection blocks another try until a list asked for afterwards arrives', async () => {
  const reply = deferred();
  const backend = { ptyKill: () => reply.promise };
  const request = endTerminalOnce(backend, 'pc', 'two');
  const earlier = listingTerminals('pc');
  reply.reject(new Error(LOST));
  await assert.rejects(request, (error) => mayHaveEnded(error));
  assert.equal(endingState('pc', 'two'), 'unsure');
  assert.equal(endTerminalOnce(backend, 'pc', 'two'), null);
  earlier();
  listingTerminals('mac')();
  assert.equal(endingState('pc', 'two'), 'unsure');
  listingTerminals('pc')();
  assert.equal(endingState('pc', 'two'), undefined);
});
