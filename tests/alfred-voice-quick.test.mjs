import test from 'node:test';
import assert from 'node:assert/strict';
import { createPersonalVoiceBridge } from '../src/voice/personalBridge.ts';

const scope = { hostId: 'host', roomId: 'assistant:a', participantId: 'a' };
const turn = { scope, requestId: 'voice-1', callId: 'call', utteranceId: 'u', generation: 1, text: 'Hello' };
const record = (state, messages = []) => ({ id: 'a', hostId: 'host', messages, events: [{ id: 'pe-1', state }] });
const reply = { id: 'r', eventId: 'pe-1', role: 'assistant', kind: 'chat', text: 'Hi' };
const flush = () => new Promise(resolve => setImmediate(resolve));

async function fixture(t, stop = async () => {}) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const f = { reads: 0, record: record('running'), events: [] };
  f.bridge = createPersonalVoiceBridge({ scope, send: async () => ({ eventId: 'pe-1' }), stop, read: async () => { f.reads++; return f.record; } });
  f.bridge.subscribe(e => f.events.push(e));
  t.after(() => f.bridge.dispose());
  f.run = async (ms) => { for (let i = 0; i < ms; i += 50) { t.mock.timers.tick(50); await flush(); } };
  f.count = type => f.events.filter(e => e.type === type).length;
  await f.bridge.submit(turn);
  await flush();
  return f;
}

test('a committed reply is delivered well under 500ms and only once', async t => {
  const f = await fixture(t);
  f.record = record('done', [reply]);
  await f.run(100);
  assert.equal(f.count('text'), 1);
  f.bridge.update(f.record);
  const reads = f.reads;
  await f.run(2000);
  assert.equal(f.count('text'), 1);
  assert.equal(f.count('done'), 1);
  assert.equal(f.reads, reads);
});

test('polling backs off, and slows further while held for approval', async t => {
  const f = await fixture(t);
  await f.run(4000);
  assert.ok(f.reads <= 14, `${f.reads} reads`);
  f.record = record('held');
  await f.run(1000);
  const reads = f.reads;
  await f.run(4000);
  assert.ok(f.reads - reads <= 4);
  assert.equal(f.count('approval'), 1);
});

test('a pushed record speaks without waiting for a poll', async t => {
  const f = await fixture(t);
  f.bridge.update(record('done', [reply]));
  assert.equal(f.count('text'), 1);
});

test('a canceled request is never spoken and stops polling, even if the stop fails', async t => {
  const f = await fixture(t, async () => { throw Error('offline'); });
  await assert.rejects(f.bridge.cancel(turn.requestId), /offline/);
  f.record = record('done', [reply]);
  const reads = f.reads;
  await f.run(2000);
  f.bridge.update(f.record);
  assert.equal(f.count('text'), 0);
  assert.ok(f.reads - reads <= 1);
});
