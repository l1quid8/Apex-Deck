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

test('remote Pause transfers the busy recipient’s prepared FIFO and pins each draft while Maya runs', async () => {
  let defaultRecipient = 'sam';
  const transfers = [];
  const ordinary = [];
  const route = async text => text.startsWith('@maya') ? ['maya'] : [defaultRecipient];
  const q = new ParticipantQueues(route, async text => ordinary.push(text), async () => {}, () => {},
    undefined, undefined, true, route, null, {
      enabled: () => true,
      post: async (item, messageId) => {
        transfers.push([item.text, ...item.to, messageId]);
        return { state: item.to[0] === 'sam' ? 'held' : 'running' };
      },
    });
  q.started('sam');
  await q.send('first');
  await q.send('second');
  defaultRecipient = 'maya';
  q.syncHostHolds(['sam']);
  await tick();
  await q.send('@maya installer logs');
  assert.deepEqual(transfers.map(row => row.slice(0, 2)), [
    ['first', 'sam'], ['second', 'sam'], ['@maya installer logs', 'maya'],
  ]);
  assert.equal(new Set(transfers.map(row => row[2])).size, 3);
  assert.equal(q.items.length, 0);
  assert.deepEqual(ordinary, []);
  await assert.rejects(q.sendTo('both', ['sam', 'maya']), /separately/);
  q.idle('sam');
  await q.sendTo('speech', ['sam'], { requestId: 'v' });
  assert.deepEqual(ordinary, ['speech']);
});

test('a lost Host receipt retries the original ID and target after the default changes', async () => {
  let recipient = 'sam';
  const attempts = [];
  const route = async () => [recipient];
  const q = new ParticipantQueues(route, async () => assert.fail('ordinary post'), async () => {}, () => {},
    () => {}, undefined, false, route, null, {
      enabled: () => true,
      shouldRetain: () => true,
      post: async (item, id) => {
        attempts.push([id, ...item.to, item.text]);
        if (attempts.length === 1) throw Error('lost receipt');
        return { state: 'held' };
      },
    });
  const row = await q.send('same');
  recipient = 'maya';
  assert.equal(q.status(row), 'failed');
  q.retry(row);
  await tick();
  assert.equal(q.status(row), 'posted');
  assert.deepEqual(attempts[0], attempts[1]);
  assert.deepEqual(attempts[0].slice(1), ['sam', 'same']);
  assert.equal(q.active, false);
});

test('a held receipt cannot release a newer active turn that began while admission was pending', async () => {
  let answer;
  const queue = new ParticipantQueues(async () => ['sam'], async () => {}, async () => {}, () => {},
    undefined, undefined, true, null, null, {
      enabled: () => true,
      post: async () => new Promise(resolve => { answer = resolve; }),
    });
  const sent = queue.send('hold this');
  await tick();
  queue.started('sam');
  answer({ state: 'held' });
  await sent;
  assert.equal(queue.state.sam, 'working');
});

test('a message the host gave to a new copy frees the original lane for the next message', async () => {
  const posted = [];
  const copy = 'negron-copy2-abc123';
  const queue = new ParticipantQueues(async () => ['negron'], async () => {}, async () => {}, () => {},
    undefined, undefined, true, null, null, {
      enabled: () => true,
      post: async item => {
        posted.push(item.text);
        return item.text.startsWith('@negron-2') ? { state: 'running', recipients: [copy] } : { state: 'running' };
      },
    });
  await queue.send('@negron-2 sleep 45');
  assert.notEqual(queue.state.negron, 'working', 'Negron never runs this turn');
  await queue.send('@negron next');
  assert.deepEqual(posted, ['@negron-2 sleep 45', '@negron next'], 'the next message is not stuck behind the copy');
  assert.equal(queue.state.negron, 'working');
});

test('a new copy request does not wait for its busy, paused or held original', async () => {
  const posted = [];
  const copy = 'negron-copy2-abc123';
  let refuse = false;
  const queue = new ParticipantQueues(async () => ['negron'], async () => {}, async () => {}, () => {},
    undefined, undefined, true, null, null, {
      enabled: () => true,
      newCopyOnly: item => item.text.startsWith('@negron-2') || item.text.startsWith('@negron-4'),
      post: async item => {
        posted.push(item.text);
        if (refuse) throw new Error('Use @negron-3');
        return item.text.startsWith('@negron-2') ? { state: 'running', recipients: [copy] } : { state: 'running' };
      },
    });
  queue.started('negron');
  await queue.send('@negron after this');
  await queue.send('@negron-2 sleep 45');
  assert.deepEqual(posted, ['@negron-2 sleep 45'], 'the copy starts now; the original keeps its turn and queue');
  assert.equal(queue.state.negron, 'working', 'the original is still working');

  refuse = true;
  await queue.send('@negron-4 hi');
  assert.equal(queue.state.negron, 'working', 'a refused copy request does not mark the original idle');
  assert.equal(queue.paused.has('negron'), false, "nor pause the original's queue");
  refuse = false;
  queue.idle('negron');
  await tick();
  assert.deepEqual(posted.slice(-1), ['@negron after this'], "the original's own message still runs when it is free");
});
