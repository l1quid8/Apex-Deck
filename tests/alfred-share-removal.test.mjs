import test from 'node:test';
import assert from 'node:assert/strict';
import { AlfredOutbox } from '../src/alfred/delivery.ts';
import { DaemonClient, LOST } from '../src/daemon/client.ts';

const owner = { hostId: 'remote', assistantId: 'a' };
const requestId = 'share-request';

function phoneShare() {
  const saved = new Map();
  const storage = {
    get length() { return saved.size; },
    key: i => [...saved.keys()][i],
    getItem: key => saved.get(key) ?? null,
    setItem: (key, value) => saved.set(key, value),
    removeItem: key => saved.delete(key),
  };
  const actions = [];
  const reopen = () => new AlfredOutbox(storage, (ids, outcome) => actions.push([ids, outcome]));
  const outbox = reopen();
  outbox.add('route', {
    expectedHostId: owner.hostId, assistantId: owner.assistantId,
    requestId, text: 'Uploaded photo', afterEvent: 0,
  }, ['photo']);
  const record = { hostId: owner.hostId, id: owner.assistantId, events: [] };
  async function loseReply() {
    const target = {
      supported: true,
      async submit({ requestId, text }) {
        record.events.push({ id: 'event', requestId, state: 'done', source: { kind: 'human', text } });
        throw new Error(LOST);
      },
    };
    await outbox.deliver(owner, () => target, () => {});
    assert.equal(record.events.length, 1);
    assert.equal(outbox.list(owner)[0].state, 'unconfirmed');
    assert.deepEqual(actions, []);
  }
  return { outbox, reopen, actions, record, loseReply, saved };
}

test('discard after a lost reply never returns a possibly delivered photo to the phone inbox', async () => {
  const { reopen, actions, loseReply } = phoneShare();
  await loseReply();
  const next = reopen();
  assert.equal(next.list(owner)[0].state, 'unconfirmed');
  next.change(owner, requestId, 'discard');
  assert.deepEqual(actions, [[['photo'], 'discarded']]);
  assert.equal(reopen().hasQueuedShare('photo'), false);
});

test('discarding a phone share before any dispatch returns it to the inbox', () => {
  const { reopen, actions } = phoneShare();
  const next = reopen();
  assert.equal(next.list(owner)[0].state, 'queued');
  next.change(owner, requestId, 'discard');
  assert.deepEqual(actions, [[['photo'], 'return']]);
  assert.equal(reopen().hasQueuedShare('photo'), false);
});

test('a late receipt after another window discarded an unconfirmed share cannot finish it twice', async () => {
  const { outbox, reopen, actions, record, loseReply } = phoneShare();
  await loseReply();
  reopen().change(owner, requestId, 'discard');
  outbox.reconcile(record);
  assert.deepEqual(actions, [[['photo'], 'discarded']]);
  assert.deepEqual(outbox.list(owner), []);
});

test('a late receipt finishes an unconfirmed share once across two windows', async () => {
  const { outbox, reopen, actions, record, loseReply } = phoneShare();
  await loseReply();
  const next = reopen();
  next.reconcile(record);
  outbox.reconcile(record);
  assert.deepEqual(actions, [[['photo'], 'accepted']]);
  assert.equal(reopen().hasQueuedShare('photo'), false);
});

for (const { scenario, supported, priorAttempt, outcome } of [
  { scenario: 'a response without a receipt', supported: true, priorAttempt: false, outcome: 'discarded' },
  { scenario: 'an unsupported host before dispatch', supported: false, priorAttempt: false, outcome: 'return' },
  { scenario: 'a host downgrade after a lost reply', supported: false, priorAttempt: true, outcome: 'discarded' },
]) {
  test('a phone share removed from review after reload remembers ' + scenario, async () => {
    const { reopen, actions, loseReply } = phoneShare();
    if (priorAttempt) await loseReply();
    let submissions = 0;
    const target = {
      supported,
      async submit() {
        submissions++;
        return {};
      },
    };
    await reopen().deliver(owner, () => target, () => {});
    assert.equal(submissions, supported ? 1 : 0);
    const next = reopen();
    assert.equal(next.list(owner)[0].state, 'review');
    assert.equal(next.hasQueuedShare('photo'), true);
    assert.equal(next.list(owner)[0].shareOnRemove, outcome);
    assert.deepEqual(actions, []);
    next.change(owner, requestId, 'discard');
    assert.deepEqual(actions, [[['photo'], outcome]]);
    assert.equal(reopen().hasQueuedShare('photo'), false);
  });
}

test('refreshing the same message from another window keeps its active send and finishes the photo once', async () => {
  const { outbox, reopen, actions } = phoneShare();
  const held = Promise.withResolvers();
  let sends = 0;
  const target = () => ({supported:true, submit:async () => {
    sends++;
    if (sends === 1) await held.promise;
    return {eventId:'accepted'};
  }});
  const first = outbox.deliver(owner, target, () => {});
  const other = reopen();
  await other.deliver(owner, () => ({supported:true, submit:async () => { throw new Error(LOST); }}), () => {});
  assert.equal(outbox.sync(), true);
  await outbox.deliver(owner, target, () => {});
  assert.equal(sends, 1);
  assert.deepEqual(actions, []);
  held.resolve();
  await first;
  assert.equal(sends, 1);
  assert.deepEqual(actions, [[['photo'],'accepted']]);
  assert.deepEqual(reopen().list(owner), []);
});

test('an older review record without dispatch history cannot be automatically reoffered as unsent', () => {
  const { reopen, saved, actions } = phoneShare();
  const [[key, raw]] = saved;
  saved.set(key, JSON.stringify({...JSON.parse(raw),state:'review'}));
  const next = reopen();
  next.change(owner, requestId, 'discard');
  assert.deepEqual(actions, [[['photo'],'discarded']]);
});

test('a matching snapshot inside a failed submit still releases a queued follow-up', async () => {
  const { outbox, record, actions } = phoneShare();
  outbox.add('route', {expectedHostId:owner.hostId, assistantId:owner.assistantId,
    requestId:'follow-up', text:'Next', afterEvent:0});
  const sent = [];
  await outbox.deliver(owner, () => ({
    supported:true, async submit({requestId,text}) {
      sent.push(text);
      if (sent.length === 1) {
        record.events.push({requestId, source:{kind:'human',text}});
        outbox.reconcile(record);
        throw new Error(LOST);
      }
      return {eventId:'next'};
    },
  }), () => {});
  assert.deepEqual(sent, ['Uploaded photo','Next']);
  assert.deepEqual(actions, [[['photo'],'accepted']]);
  assert.deepEqual(outbox.list(owner), []);
});

async function beforeLink(frameLimit) {
  let receive;
  const sent = [];
  const client = new DaemonClient(async () => ({
    send(value) { sent.push(JSON.parse(value)); },
    close() {}, onLine(cb) { receive = cb; }, onClose() {},
  }));
  if (frameLimit) {
    const ready = client.start();
    await new Promise(setImmediate);
    receive(JSON.stringify({id:sent[0].id,ok:{protocol:1,host_id:owner.hostId,boot_id:'b1',last_seq:0,resumed:false,max_frame_bytes:frameLimit}}));
    await ready;
  }
  return {client, sent, lane: () => ({supported:true, afterEvent:7, submit:e=>client.call('personal_send_checked',e)})};
}

for (const [name, size] of [['a disconnected link',undefined],['the frame limit',12]]) {
  for (const afterLoss of [false,true]) {
    test('rejection before dispatch by ' + name + (afterLoss ? ' preserves an earlier uncertain attempt' : ' returns a never-sent photo'), async () => {
      const { reopen, actions, loseReply } = phoneShare();
      if (afterLoss) await loseReply();
      const {client, sent, lane} = await beforeLink(size);
      await reopen().deliver(owner, lane, () => {});
      assert.equal(sent.filter(frame=>frame.cmd==='personal_send_checked').length,0);
      const next = reopen();
      const [row] = next.list(owner);
      assert.equal(row.shareOnRemove, afterLoss ? 'discarded' : 'return');
      next.change(owner, requestId, 'discard');
      assert.deepEqual(actions, [[['photo'], afterLoss ? 'discarded' : 'return']]);
      client.close();
    });
  }
}

test('retry after a local rejection reserves the same window and records the next handoff before sending', async () => {
  const { reopen, saved } = phoneShare();
  const {client, lane} = await beforeLink(12);
  await reopen().deliver(owner, lane, () => {});
  client.close();
  const next = reopen();
  next.change(owner, requestId, 'retry');
  assert.deepEqual(next.list(owner).map(item => [item.state, item.shareOnRemove]), [['queued', 'return']]);
  await next.deliver(owner, () => ({
    supported:true, afterEvent:800, async submit(envelope) {
      assert.equal(envelope.afterEvent,7);
      assert.equal(reopen().list(owner)[0].shareOnRemove,'discarded');
      return {eventId:'sent'};
    },
  }), () => {});
  assert.equal(saved.size,0);
});

test('a local rejection cannot return a photo that a second window already handed off', async () => {
  const { outbox, reopen, actions, saved } = phoneShare();
  const offline = await beforeLink();
  const reject = Promise.withResolvers(), receipt = Promise.withResolvers();
  const first = outbox.deliver(owner, () => ({
    supported:true, afterEvent:7, async submit(e) {
      await reject.promise;
      return offline.lane().submit(e);
    },
  }), () => {});
  const other = reopen();
  let window;
  const second = other.deliver(owner, () => ({
    supported:true, afterEvent:900, submit(e) { window = e.afterEvent; return receipt.promise; },
  }), () => {});
  assert.equal(window,7);
  assert.equal(JSON.parse([...saved.values()][0]).attempted, true);
  reject.resolve();
  await first;
  assert.equal(reopen().list(owner)[0].shareOnRemove,'discarded');
  receipt.resolve({eventId:'saved'});
  await second;
  assert.deepEqual(actions, [[['photo'],'accepted']]);
  assert.deepEqual(reopen().list(owner), []);
  offline.client.close();
});
