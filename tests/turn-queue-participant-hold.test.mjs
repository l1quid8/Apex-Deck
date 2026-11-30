import test from 'node:test';
import assert from 'node:assert/strict';
import { ParticipantQueues } from '../src/turnQueue.ts';

const tick = () => new Promise(resolve => setImmediate(resolve));

function fixture(stop = async () => {}) {
  const sent = [];
  const q = new ParticipantQueues(async () => ['sam'], async (text, to) => {
    sent.push([text, ...to]);
  }, stop, () => {});
  return { q, sent };
}

test('Work Stop holds future typed drafts and a one-off, while voice and other recipients run', async () => {
  const { q, sent } = fixture();
  q.started('sam');
  await q.haltParticipant('sam');
  q.idle('sam');
  assert.ok(q.isParticipantHalted('sam'));

  const first = await q.admit({
    kind: 'message', routing: 'first', to: null, label: 'first', keep: true,
    prepare: async () => ({ text: 'first' }),
  }).done;
  await q.sendOnce('second', ['sam']);
  assert.equal(q.holdOf(q.items[0]), 'stopped');
  await q.sendTo('unrelated', ['maya']);
  q.resume(); // Reconnecting a room does not resume a participant.
  await q.sendTo('spoken', ['sam'], { requestId: 'v' });
  assert.deepEqual(sent, [['unrelated', 'maya'], ['spoken', 'sam']]);
  assert.equal(q.status(first), 'waiting');
  q.resume('sam');
  q.resume('sam');
  assert.equal(q.isParticipantHalted('sam'), false);
  assert.equal(q.status(first), 'waiting'); // The voice turn still owns Sam.
  q.idle('sam');
  await tick();
  q.idle('sam');
  await tick();
  assert.deepEqual(sent.slice(2), [['first', 'sam'], ['second', 'sam']]);
});

test('early Resume survives late host idle and stop completion, and failures still hold', async () => {
  let completeStop;
  const { q, sent } = fixture(() => new Promise(resolve => { completeStop = resolve; }));
  q.started('sam');
  const stopping = q.haltParticipant('sam');
  await q.sendTo('ready', ['sam']);
  q.resume('sam');
  assert.deepEqual(sent, []);
  completeStop();
  await stopping;
  q.idle('sam');
  await tick();
  assert.deepEqual(sent, [['ready', 'sam']]);
  assert.equal(q.isParticipantHalted('sam'), false);

  await q.sendTo('wait for retry', ['sam']);
  q.error('sam');
  q.idle('sam');
  await tick();
  assert.equal(q.holdOf(q.items[0]), 'failed');
  assert.equal(sent.length, 1);
});

test('a mixed typed FIFO stays intact across voice cancellation and host handoffs', async () => {
  const { q, sent } = fixture();
  await q.haltParticipant('sam');
  await q.sendTo('both', ['sam', 'maya']);
  await q.sendTo('later', ['maya']);
  q.turn(['sam'], 0);
  await tick();
  assert.deepEqual(sent, [['', 'sam']]);
  let canceled = false;
  await q.sendTo('canceled', ['sam'], { requestId: 'v', canceled: () => canceled });
  canceled = true;
  q.idle('sam');
  await tick();
  assert.deepEqual(sent, [['', 'sam']]);
  assert.ok(q.isParticipantHalted('sam'));
  q.resume('sam');
  await tick();
  assert.deepEqual(sent.at(-1), ['both', 'sam', 'maya']);
  q.idle('maya');
  await tick();
  assert.deepEqual(sent.at(-1), ['later', 'maya']);
});

test('a composer draft readdressed by final host routing respects the new recipient hold', async () => {
  const sent = [];
  const seen = [];
  const q = new ParticipantQueues(async () => ['maya'], async (text, to) => {
    sent.push([text, ...to]);
  }, async () => {}, items => seen.push(items.map(item => [...item.to])),
  undefined, undefined, true, async () => ['sam']);
  await q.haltParticipant('sam');
  await q.send('draft');
  assert.deepEqual(sent, []);
  assert.deepEqual(seen.at(-1), [['sam']]);
  assert.equal(q.holdOf(q.items[0]), 'stopped');
  q.resume('sam');
  await tick();
  assert.deepEqual(sent, [['draft', 'sam']]);
});

test('a stale Steer confirmation on a shared message leaves the other recipient working', async () => {
  const stopped = [];
  const { q, sent } = fixture(async id => { stopped.push(id); });
  q.started('sam');
  q.started('maya');
  const item = await q.sendTo('compare results', ['sam', 'maya']);
  await q.haltParticipant('sam');
  q.idle('sam');

  await q.steerQueued(item);

  assert.deepEqual(stopped, ['sam']);
  assert.deepEqual(sent, []);
  assert.equal(q.status(item), 'waiting');
  assert.equal(q.state.maya, 'working');
});
