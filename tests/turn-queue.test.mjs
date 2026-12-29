import test from 'node:test';
import assert from 'node:assert/strict';
import { TurnQueue, ParticipantQueues, queuedSticky } from '../src/turnQueue.ts';
const tick = () => new Promise(r => setTimeout(r, 0));
test('queued messages wait, can be edited or removed, and run in order', async () => {
  let release; const sent = []; const snapshots = [];
  const q = new TurnQueue(async text => { sent.push(text); if (text === 'first') await new Promise(r => release = r); }, async () => {}, items => snapshots.push(items));
  q.send('first'); const second = q.send('second'); const third = q.send('third');
  q.edit(second, 'edited'); q.remove(third); assert.deepEqual(sent, ['first']);
  release(); await tick(); assert.deepEqual(sent, ['first', 'edited']); assert.deepEqual(snapshots.at(-1), []);
});
test('steer stops the active turn and takes priority without overlapping turns', async () => {
  let release; let active = 0; const sent = [];
  const q = new TurnQueue(async text => { assert.equal(active++, 0); sent.push(text); if(text === 'first') await new Promise(r => release = r); active--; }, async () => release(), () => {});
  q.send('first'); q.send('queued'); await q.steer('@other take over'); await tick();
  assert.deepEqual(sent, ['first', '@other take over', 'queued']);
});
test('a failed message pauses queued work and retains it', async () => {
  let reject; const errors=[];
  const q = new TurnQueue(() => new Promise((_, r) => reject=r), async()=>{}, ()=>{}, e=>errors.push(e));
  q.send('first'); q.send('later'); reject(new Error('offline')); await tick();
  assert.equal(q.items.length,1); assert.equal(q.items[0].text,'later'); assert.equal(errors.length,1);
});
test('a failed stop retains the steering message for retry', async () => {
  let release; const errors = [];
  const q = new TurnQueue(() => new Promise(r => release = r), async () => { throw new Error('stop failed'); }, () => {}, e => errors.push(e));
  q.send('first'); q.send('later'); await q.steer('@other take over');
  assert.deepEqual(q.items.map(item => item.text), ['@other take over', 'later']);
  assert.equal(q.paused, true); assert.equal(errors.length, 1);
  release(); await tick();
});

test('literal command text cannot become compaction without explicit kind', async () => {
  const sent = [];
  const q = new TurnQueue(async (text, kind) => sent.push({text,kind}), async()=>{}, ()=>{});
  q.paused = true;
  const id = q.send('/compact');
  q.send('/compact', 'compact');
  q.edit(id, '/clear');
  q.resume(); await tick();
  assert.deepEqual(sent, [{text:'/clear',kind:'message'}, {text:'/compact',kind:'compact'}]);
});

test('participant queues let idle Jigga start while Null works', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [];
  const q = new ParticipantQueues(async text => [text.includes('jigga') ? 'jigga' : 'null'], async (text, to) => sent.push({text,to}), async () => {}, () => {});
  await q.send('@null first'); await q.send('@null later'); await q.send('@jigga plan');
  assert.deepEqual(sent.map(x=>x.text), ['@null first', '@jigga plan']);
  q.idle('null'); await tick();
  assert.deepEqual(sent.map(x=>x.text), ['@null first', '@jigga plan', '@null later']);
});

test("a tag by a renamed bot's new name counts as a tag", async () => {
  const { queuedSticky } = await import('../src/turnQueue.ts');
  const people = [{ id: 'null', display_name: 'Null' }, { id: 'jigga', display_name: 'Atlas' }];
  const queued = [{ id: 1, text: '@null look', kind: 'message', to: ['null'] }];
  assert.equal(queuedSticky('@atlas and this', people, 'mention', queued), null);
  assert.deepEqual(queuedSticky('and this', people, 'mention', queued), ['null']);
});

test('an untagged message behind a queued tag follows that tag, as the desktop routes it', async () => {
  const { ParticipantQueues, queuedSticky } = await import('../src/turnQueue.ts');
  const people = [{ id: 'null', display_name: 'Null' }, { id: 'jigga', display_name: 'Jigga' }];
  const ids = people.map((p) => p.id);
  // The thread still remembers "@everyone": it hasn't heard the queued "@null" yet.
  const thread = async text => text.includes('@null') ? ['null'] : text.includes('@jigga') ? ['jigga'] : ids;
  const sent = [];
  let q;
  q = new ParticipantQueues(async text => queuedSticky(text, people, 'mention', q.items) ?? thread(text), async (text, to) => sent.push({text,to}), async () => {}, () => {});
  await q.send('@everyone review this');
  await q.send('@null also the tests'); await q.send('and the docs');
  assert.deepEqual(q.items.map(x => x.to), [['null'], ['null']]);
  await q.send('@jigga plan'); assert.deepEqual(q.items.at(-1).to, ['jigga'], 'a typed tag still wins');
});

test('steering and stopping Null preserve Jigga and its queue', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [], stops = [];
  let q;
  q = new ParticipantQueues(async text => [text.includes('jigga') ? 'jigga' : 'null'], async text => {sent.push(text)}, async id => {stops.push(id); q.idle(id)}, () => {});
  await q.send('@null first'); await q.send('@jigga first'); await q.send('@jigga later');
  await q.steer('null', '@null steer'); await tick();
  assert.deepEqual(stops, ['null']); assert.equal(q.state.jigga, 'working');
  assert.equal(q.items[0].text, '@jigga later'); assert.ok(sent.includes('@null steer'));
  await q.halt('null'); assert.equal(q.items[0].text, '@jigga later');
});

test('failure pauses only the failed participant', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [];
  const q = new ParticipantQueues(async text => [text.includes('jigga') ? 'jigga' : 'null'], async text => {sent.push(text); if(text==='@null fail') throw Error('offline')}, async()=>{}, ()=>{});
  await q.send('@null fail'); await q.send('@null later'); await q.send('@jigga plan');
  assert.deepEqual(sent, ['@null fail', '@jigga plan']); assert.equal(q.items.length, 2); assert.equal(q.items[0].failed, true);
});

test('compaction waits for all models and blocks new participant turns until settled', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = []; let release;
  const q = new ParticipantQueues(async text => [text.includes('jigga') ? 'jigga' : 'null'], async (text, _to, kind) => { sent.push(text); if(kind==='compact') await new Promise(r=>release=r); }, async()=>{}, ()=>{});
  await q.send('@null first'); await q.send('/compact','compact');
  q.idle('null'); await tick();
  await q.send('@jigga later'); assert.deepEqual(sent, ['@null first', '/compact']);
  release(); await tick(); assert.deepEqual(sent, ['@null first', '/compact', '@jigga later']);
});

for (const kind of ['compact', 'curate']) {
  test(`a message removed during ${kind} is never dispatched`, async () => {
    const { ParticipantQueues } = await import('../src/turnQueue.ts');
    const sent = []; let release;
    const pending = new Promise(resolve => { release = resolve; });
    const q = new ParticipantQueues(async text => [text.startsWith('@jigga') ? 'jigga' : 'null'], async (text, _to, action) => {
      sent.push(text);
      if (action === kind) await pending;
    }, async () => {}, () => {});
    q.started('blocker');
    await q.send(`/${kind}`, kind);
    const id = await q.send('@jigga remove me');
    q.idle('blocker'); await tick();
    assert.deepEqual(sent, [`/${kind}`]);
    q.remove(id);
    release(); await tick();
    assert.deepEqual(sent, [`/${kind}`]);
    assert.deepEqual(q.items, []);
  });

  test(`a message edited during ${kind} dispatches its latest text and recipients once`, async () => {
    const { ParticipantQueues } = await import('../src/turnQueue.ts');
    const sent = []; let release;
    const pending = new Promise(resolve => { release = resolve; });
    const q = new ParticipantQueues(async text => [text.startsWith('@jigga') ? 'jigga' : text.startsWith('@forge') ? 'forge' : 'null'], async (text, to, action) => {
      sent.push({text, to, kind: action});
      if (action === kind) await pending;
    }, async () => {}, () => {});
    q.started('blocker');
    await q.send(`/${kind}`, kind);
    const id = await q.send('@jigga original');
    q.idle('blocker'); await tick();
    assert.equal(sent.length, 1);
    await q.edit(id, '@forge edited');
    release(); await tick();
    assert.deepEqual(sent, [
      {text: `/${kind}`, to: ['null'], kind},
      {text: '@forge edited', to: ['forge'], kind: 'message'},
    ]);
    assert.deepEqual(q.items, []);
  });

  test(`a failed ${kind} blocks messages already queued until explicit retry`, async () => {
    const { ParticipantQueues } = await import('../src/turnQueue.ts');
    const sent = [], errors = []; let reject, fail = true;
    const pending = new Promise((_, rejectJob) => { reject = rejectJob; });
    const q = new ParticipantQueues(async text => [text.startsWith('@jigga') ? 'jigga' : 'null'], async (text, _to, action) => {
      sent.push(text);
      if (action === kind && fail) {
        try { await pending; }
        finally { q.idle('null'); }
      }
    }, async () => {}, () => {}, error => errors.push(error));
    q.started('blocker');
    const id = await q.send(`/${kind}`, kind);
    const later = await q.send('@jigga later');
    q.idle('blocker'); await tick();
    assert.deepEqual(sent, [`/${kind}`]);
    reject(Error('context job refused')); await tick();
    assert.deepEqual(sent, [`/${kind}`]);
    assert.deepEqual(q.items.map(item => item.id), [id, later]);
    assert.equal(q.items[0].failed, true);
    assert.equal(errors.length, 1);
    q.resume(); await tick();
    assert.deepEqual(sent, [`/${kind}`], 'Resume cannot retry an uncertain command');
    fail = false; q.retry(id); await tick();
    assert.deepEqual(sent, [`/${kind}`, `/${kind}`, '@jigga later']);
    assert.deepEqual(q.items, []);
  });
}

for (const kind of ['curate', 'curate_undo']) {
  test(`${kind} waits for every bot, blocks later turns, and releases its reservation on reply`, async () => {
    const { ParticipantQueues } = await import('../src/turnQueue.ts');
    const sent = []; let release;
    const pending = new Promise(resolve => { release = resolve; });
    const q = new ParticipantQueues(async text => [text.startsWith('@third') ? 'third' : 'null'], async (text, _to, action) => {
      sent.push(text);
      if (action === kind) await pending;
    }, async () => {}, () => {});
    q.started('jigga');
    const accepted = q.send('/curate', kind);
    await tick();
    assert.deepEqual(sent, [], 'a different active bot must still block the whole-room job');
    await accepted;
    await q.send('@third later');
    assert.deepEqual(sent, [], 'a different active bot must still block the whole-room job');
    q.idle('jigga'); await tick();
    assert.deepEqual(sent, ['/curate']);
    release(); await tick();
    assert.deepEqual(sent, ['/curate', '@third later']);
    assert.equal(q.state.null, 'idle', 'the command reply releases the reservation without a participant event');
  });

  test(`a failed ${kind} blocks later bots until explicitly retried`, async () => {
    const { ParticipantQueues } = await import('../src/turnQueue.ts');
    let fail = true; const sent = [];
    const q = new ParticipantQueues(async text => [text.startsWith('@third') ? 'third' : 'null'], async (text, _to, action) => {
      if (action === kind && fail) throw Error('curation refused');
      sent.push(text);
    }, async () => {}, () => {}, () => {});
    const id = await q.send('/curate', kind);
    await q.send('@third later');
    assert.deepEqual(sent, []);
    assert.equal(q.items[0].failed, true);
    fail = false; q.retry(id); await tick();
    assert.deepEqual(sent, ['/curate', '@third later']);
  });
}

test('wholeRoom identifies only context-changing queue jobs', async () => {
  const { wholeRoom } = await import('../src/turnQueue.ts');
  assert.equal(typeof wholeRoom, 'function');
  for (const kind of ['compact', 'curate', 'curate_undo']) assert.equal(wholeRoom(kind), true);
  for (const kind of ['message', 'turn']) assert.equal(wholeRoom(kind), false);
});

test('trying again runs the failed bot first, then what was queued for it', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [];
  const q = new ParticipantQueues(async () => ['null'], async (text, _to, kind, hops) => { sent.push({ text, kind, hops }); }, async () => {}, () => {});
  await q.send('@null first');
  await q.send('@null later');
  q.error('null'); q.idle('null'); await tick();
  assert.deepEqual(sent.map(s => s.text), ['@null first'], 'the failure paused Null');
  q.turn(['null'], null); await tick();
  assert.deepEqual(sent.slice(1), [{ text: '', kind: 'turn', hops: null }]);
  q.idle('null'); await tick();
  assert.deepEqual(sent.map(s => s.text), ['@null first', '', '@null later']);
});

test('a turn for several bots waits until every one is free, then posts once', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [];
  const q = new ParticipantQueues(async text => [text.includes('jigga') ? 'jigga' : 'null'], async (_text, to, kind, hops) => { sent.push({ to, kind, hops }); }, async () => {}, () => {});
  await q.send('@jigga plan');
  q.turn(['null', 'jigga'], 0); await tick();
  assert.deepEqual(sent.map(s => s.kind), ['message']);
  q.idle('jigga'); await tick();
  assert.deepEqual(sent.at(-1), { to: ['null', 'jigga'], kind: 'turn', hops: 0 });
});

test('steering a queued message stops every bot it is for and sends it once, ahead of the rest', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [], stops = [];
  let q;
  q = new ParticipantQueues(async text => text.includes('@all') ? ['jigga', 'null'] : [text.includes('jigga') ? 'jigga' : 'null'], async text => {sent.push(text)}, async id => {stops.push(id); q.idle(id)}, () => {});
  await q.send('@jigga first'); await q.send('@null first'); await q.send('@jigga later'); const id = await q.send('@all both');
  await q.steerQueued(id); await tick();
  assert.deepEqual(stops.sort(), ['jigga', 'null']);
  assert.equal(sent.filter(text => text === '@all both').length, 1);
  assert.equal(sent.at(-1), '@all both'); assert.equal(q.items[0].text, '@jigga later');
});

test('a new message after Stop goes straight out; queued ones still wait', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [];
  const q = new ParticipantQueues(async text => [text.includes('jigga') ? 'jigga' : 'null'], async text => { sent.push(text); }, async () => {}, () => {});
  q.started('null'); await q.send('@null queued'); await q.halt(); q.idle('null'); await tick();
  assert.deepEqual(sent, []); assert.equal(q.items.length, 1);
  q.remove(q.items[0].id); q.started('jigga'); await q.halt(); q.idle('jigga');
  await q.send('@jigga fresh'); await tick();
  assert.deepEqual(sent, ['@jigga fresh']);
});

test('a next step goes to exactly the bot that suggested it, without working out targets', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = []; let asked = 0;
  const q = new ParticipantQueues(async () => { asked++; return ['null']; }, async (text, to, kind) => { sent.push({ text, to, kind }); }, async () => {}, () => {});
  await q.sendTo('commit it', ['jigga']);
  assert.deepEqual(sent, [{ text: 'commit it', to: ['jigga'], kind: 'message' }]);
  assert.equal(asked, 0);
});

test('failed dispatch retains serialized attachments and context without retrying an uncertain post', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  let calls = 0;
  const q = new ParticipantQueues(async () => ['null'], async () => { calls++; throw Error('receipt lost'); }, async () => {}, () => {});
  const text = '> quoted context\n\nimportant prompt\nAttached image: /saved/picture.png';
  await q.send(text);
  assert.equal(q.items[0]?.text, text);
  assert.equal(q.items[0]?.failed, true);
  q.resume(); q.idle('null'); await tick();
  assert.equal(calls, 1);
});

test('recipient idle releases accepted Auto preparation canceled before turn_started', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [];
  const q = new ParticipantQueues(async () => ['null'], async text => sent.push(text), async () => {}, () => {});
  await q.send('first'); await q.halt();
  q.idle('null'); q.roomIdle();
  await q.send('next');
  assert.deepEqual(sent, ['first', 'next']);
});

test('old room idle preserves the next multi-recipient reservation', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const q = new ParticipantQueues(async () => ['null', 'jigga'], async () => {}, async () => {}, () => {});
  q.started('null'); q.started('jigga'); await q.send('next');
  q.idle('null'); q.idle('jigga'); q.roomIdle(); await tick();
  assert.equal(q.state.null, 'working'); assert.equal(q.state.jigga, 'working');
});

test('later failed queued messages retain their context and require an explicit retry', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = []; let fail = true;
  const q = new ParticipantQueues(async () => ['null'], async text => { sent.push(text); if (text === 'later with attachments' && fail) throw Error('lost receipt'); }, async () => {}, () => {});
  await q.send('first');
  const id = await q.send('later with attachments');
  q.idle('null'); await tick();
  assert.equal(q.items[0].id, id); assert.equal(q.items[0].failed, true);
  q.resume(); await tick(); assert.equal(sent.length, 2);
  fail = false; q.retry(id); await tick();
  assert.deepEqual(sent, ['first', 'later with attachments', 'later with attachments']);
  assert.deepEqual(q.items, []);
});

test('a failed transient turn cannot hide a blocking item ahead of the next message', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [];
  const q = new ParticipantQueues(async () => ['null'], async (text, _to, kind) => {
    if (kind === 'turn') throw Error('turn refused');
    sent.push(text);
  }, async () => {}, () => {});
  q.turn(['null'], 1);
  await tick();
  await q.send('next human message');
  q.resume();
  await tick();
  assert.deepEqual(sent, ['next human message']);
  assert.deepEqual(q.items, []);
});

test('failed compaction remains visible and requires an explicit retry', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  let fail = true;
  const q = new ParticipantQueues(async () => ['null'], async () => {
    if (fail) throw Error('compaction refused');
  }, async () => {}, () => {});
  const id = await q.send('/compact', 'compact');
  assert.equal(q.items[0].kind, 'compact');
  assert.equal(q.items[0].failed, true);
  fail = false;
  q.retry(id);
  await tick();
  assert.deepEqual(q.items, []);
});

test('a previous batch room Idle cannot release the next in-flight recipient reservation', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const posts = []; let acknowledge;
  const pending = new Promise(resolve => { acknowledge = resolve; });
  const q = new ParticipantQueues(async () => ['a'], async text => { posts.push(text); if (text === 'second') await pending; }, async () => {}, () => {});
  q.started('a'); await q.send('second'); await q.send('third');
  q.idle('a'); q.roomIdle(); acknowledge(); await tick();
  assert.deepEqual(posts, ['second']);
  q.started('a'); q.idle('a'); await tick();
  assert.deepEqual(posts, ['second', 'third']);
});

test('explicit retry after reconnection releases its connection hold, and offline retry changes nothing', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  let online = true, fail = true; const posts = [];
  const q = new ParticipantQueues(async () => ['a'], async text => { posts.push(text); if (fail) throw Error('offline'); }, async () => {}, () => {}, () => {}, () => online);
  const id = await q.send('retry me');
  online = false; q.availabilityChanged(); q.retry(id);
  assert.equal(q.items[0].failed, true);
  online = true; fail = false; q.retry(id); await tick();
  assert.deepEqual(posts, ['retry me', 'retry me']); assert.equal(q.connectionPaused, false);
});

test('a queued message goes by the answer rule in force when it is sent, not when it was typed', async () => {
  let rule = ['a']; const sent = [];
  const q = new ParticipantQueues(
    async () => ['a'], // what the phone knew when the message was typed
    async (text, to) => { sent.push({ text, to }); },
    async () => {}, () => {}, () => {}, () => true, true,
    async () => rule, // the thread's own answer, asked again when it is actually sent
  );
  await q.send('first');
  assert.deepEqual(sent, [{ text: 'first', to: ['a'] }]);
  void q.send('follow up'); // waits: a is busy
  await tick();
  assert.deepEqual(q.items.map((item) => item.to), [['a']]);
  rule = ['b']; // whoever answers changed while it waited
  q.idle('a'); await tick(); await tick();
  assert.deepEqual(sent, [{ text: 'first', to: ['a'] }, { text: 'follow up', to: ['b'] }]);
});

test('a message taken back while its routing is asked sends nothing', async () => {
  const sent = []; let answer;
  const q = new ParticipantQueues(async () => ['a'], async (text, to) => sent.push({ text, to }), async () => {}, () => {}, () => {}, () => true, true, () => new Promise((r) => (answer = r)));
  void q.send('take me back');
  await tick();
  q.remove(q.items[0].id);
  answer(['b']); await tick(); await tick();
  assert.deepEqual(sent, []);
  assert.deepEqual(q.items, []);
});

test('a machine that goes away while its routing is asked does not send', async () => {
  const sent = []; let answer; let online = true;
  const q = new ParticipantQueues(async () => ['a'], async (text, to) => sent.push({ text, to }), async () => {}, () => {}, () => {}, () => online, true, () => new Promise((r) => (answer = r)));
  q.send('waits for the machine');
  await tick();
  online = false; q.availabilityChanged();
  answer(['a']); await tick(); await tick();
  assert.deepEqual(sent, []);
  assert.equal(q.connectionPaused, true);
  assert.deepEqual(q.items.map((item) => item.text), ['waits for the machine']);
});

test('a queued message whose routing cannot be asked waits for Retry and goes to nobody meanwhile', async () => {
  const sent = [], errors = []; let lookup = async () => { throw Error('lookup failed'); };
  const q = new ParticipantQueues(async () => ['a'], async (text, to) => { sent.push({ text, to }); }, async () => {}, () => {}, (error) => errors.push(error.message), () => true, true, (text) => lookup(text));
  await q.send('follow up');
  assert.deepEqual(sent, []);
  assert.deepEqual(errors, ['lookup failed']);
  assert.deepEqual(q.items.map((item) => [item.text, item.failed]), [['follow up', true]]);
  lookup = async () => ['b'];
  q.retry(q.items[0].id); await tick(); await tick();
  assert.deepEqual(sent, [{ text: 'follow up', to: ['b'] }]);
  assert.deepEqual(q.items, []);
});

test('a queued message whose rule now names no bot is posted to nobody', async () => {
  const sent = [];
  const q = new ParticipantQueues(async () => ['a'], async (text, to) => { sent.push({ text, to }); }, async () => {}, () => {}, () => {}, () => true, true, async () => []);
  await q.send('note to the room');
  assert.deepEqual(sent, [{ text: 'note to the room', to: [] }]);
});

test('with no routing answer, a queue that keeps no failures hands the message back and later bots still go', async () => {
  const sent = [], unsent = []; let targets = async () => ['a'];
  const q = new ParticipantQueues((text) => targets(text), async (text, to) => { sent.push({ text, to }); }, async () => {}, () => {}, (_error, item) => unsent.push(item?.text), () => true, false, async (text) => { if (text === 'lost') throw Error('lookup failed'); return ['b']; });
  q.started('a');
  void q.send('lost'); await tick();
  targets = async () => ['b'];
  void q.send('next'); await tick();
  q.idle('a'); await tick(); await tick();
  assert.deepEqual(unsent, ['lost']);
  assert.deepEqual(q.items, []);
  assert.deepEqual(sent, [{ text: 'next', to: ['b'] }]);
});

for (const kind of ['compact', 'curate', 'curate_undo']) {
  test(`Resume leaves ${kind} behind an unconfirmed send until that send is removed`, async () => {
    const sent = [];
    const q = new ParticipantQueues(async () => ['null'], async (_text, _to, action) => {
      sent.push(action);
      if (action === 'message') throw new Error('No tool server called missing');
    }, async () => {}, () => {});
    const failed = await q.send('@null !missing');
    await q.send(`/${kind}`, kind);
    q.resume(); await tick();
    assert.deepEqual(sent, ['message']);
    assert.equal(q.items[0].failed, true);
    assert.equal(q.items[1].kind, kind);
    assert.equal(q.paused.size, 0);
    assert.equal(q.active, false);
    q.remove(failed);
    q.resume(); await tick();
    assert.deepEqual(sent, ['message', kind]);
    assert.deepEqual(q.items, []);
  });

  test(`Resume dispatches a queued ${kind} after a provider failure and terminal events`, async () => {
    const sent = [];
    const q = new ParticipantQueues(async () => ['gronk'], async (text, to, action) => {
      sent.push(action);
      if (action === 'message') return; // Acknowledged post; provider fails later via events.
      q.started('gronk');
      q.idle('gronk');
    }, async () => {}, () => {}, () => {}, () => true, true, async () => ['gronk']);
    await q.send('@gronk test');
    await q.send(`/${kind}`, kind);
    q.error('gronk');
    q.idle('gronk');
    q.roomIdle();
    await tick();
    assert.deepEqual(sent, ['message']);
    q.resume();
    await tick();
    assert.deepEqual(sent, ['message', kind]);
    assert.deepEqual(q.items, []);
    assert.equal(q.active, false);
  });
}

test('a bot that fails and later runs again releases what waits for it when it finishes', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [];
  const q = new ParticipantQueues(async () => ['null'], async text => { sent.push(text); }, async () => {}, () => {});
  q.started('null');
  await q.send('waits for the run');
  q.error('null'); q.idle('null'); await tick();
  assert.equal(q.holdOf(q.items[0]), 'failed');
  q.started('null'); // another bot mentioned Null, and this run succeeds
  assert.equal(q.holdOf(q.items[0]), null);
  q.idle('null'); await tick();
  assert.deepEqual(sent, ['waits for the run']);
});

test('a Stop still holds the queue when the bot is run again', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [];
  const q = new ParticipantQueues(async () => ['null'], async text => { sent.push(text); }, async () => {}, () => {});
  q.started('null');
  await q.send('held');
  await q.halt('null'); q.idle('null'); q.started('null'); q.idle('null'); await tick();
  assert.deepEqual(sent, []);
  assert.equal(q.holdOf(q.items[0]), 'stopped');
});

test('a new message to a failed bot with nothing waiting goes straight out', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const sent = [];
  const q = new ParticipantQueues(async () => ['null'], async text => { sent.push(text); }, async () => {}, () => {});
  q.started('null'); q.error('null'); q.idle('null');
  await q.send('go on');
  assert.deepEqual(sent, ['go on']);
  assert.equal(q.paused.size, 0);
});

test('every way a turn ends releases the queue exactly once', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  // Each terminal path reaches the queue as participant_idle, possibly repeated, with room idle after it.
  for (const end of [q => { q.idle('null'); q.roomIdle(); }, q => { q.roomIdle(); q.idle('null'); }, q => { q.idle('null'); q.idle('null'); q.roomIdle(); q.roomIdle(); }]) {
    const sent = [];
    const q = new ParticipantQueues(async () => ['null'], async text => { sent.push(text); }, async () => {}, () => {});
    q.started('null');
    await q.send('next');
    end(q); await tick();
    assert.deepEqual(sent, ['next']);
    assert.deepEqual(q.items, []);
  }
});

test('coming back on line lets a merely waiting message go, but never a failed send', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  let online = true, fail = false; const sent = [];
  const q = new ParticipantQueues(async () => ['a'], async text => { sent.push(text); if (fail) throw Error('lost'); }, async () => {}, () => {}, () => {}, () => online);
  q.started('a');
  await q.send('waiting');
  online = false; q.availabilityChanged();
  assert.equal(q.holdOf(q.items[0]), 'connection');
  q.idle('a'); await tick();
  assert.deepEqual(sent, []);
  online = true; q.availabilityChanged(); await tick();
  assert.deepEqual(sent, ['waiting']);
  assert.equal(q.connectionPaused, false);

  fail = true; q.idle('a'); await q.send('unconfirmed'); await tick();
  online = false; q.availabilityChanged(); online = true; q.availabilityChanged(); await tick();
  assert.equal(sent.filter(text => text === 'unconfirmed').length, 1);
  assert.equal(q.items[0].failed, true);
});

test('a new copy mention does not follow the queued message to someone else', () => {
  const people = [{ id: 'negron', display_name: 'negron' }, { id: 'opussy', display_name: 'opussy' }];
  const queued = [{ kind: 'message', to: ['opussy'] }];
  assert.equal(queuedSticky('@negron-2 sleep 45', people, 'mention', queued), null, 'the host decides');
  assert.deepEqual(queuedSticky('sleep 45', people, 'mention', queued), ['opussy']);
});

test('a message to one worker of a job waits for the other, and an ordinary thread does not', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  for (const job of [undefined, null]) {
    const sent = [];
    const q = new ParticipantQueues(async () => ['a'], async text => { sent.push(text); }, async () => {}, () => {});
    q.job = () => job;
    q.started('a'); q.started('b'); q.idle('a');
    await q.sendTo('for a', ['a']); await tick();
    assert.deepEqual(sent, job === null ? [] : ['for a']);
    q.idle('b'); await tick();
    assert.deepEqual(sent, ['for a']);
  }
});

test('a message reopens a job only if the job was over when it was sent', async () => {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  let over = null, refuse = false; const sent = [];
  const q = new ParticipantQueues(async () => ['a'], async (text, ...rest) => {
    sent.push([text, rest[7]]);
    if (refuse) throw Error('This job is stopped.');
  }, async () => {}, () => {});
  q.job = () => over;
  // Written while the worker replies, and still queued when the job is cancelled.
  q.started('a');
  await q.send('typed before');
  over = 1; refuse = true;
  q.idle('a'); await tick();
  assert.deepEqual(sent, [['typed before', undefined]]);
  // Sending it again is the person's own decision, made with the job stopped.
  refuse = false;
  q.retry(q.items[0].id); await tick();
  assert.deepEqual(sent[1], ['typed before', 1]);
  q.idle('a'); await q.send('typed after'); await tick();
  assert.deepEqual(sent[2], ['typed after', 1]);
  q.idle('a'); over = null; await q.sendOnce('to one', ['a']); await tick();
  assert.deepEqual(sent[3], ['to one', undefined]);
});

// A job's thread on either client: `over` is how many attempts the job had once it is over, null while it can run.
async function jobQueue() {
  const { ParticipantQueues } = await import('../src/turnQueue.ts');
  const f = { over: null, sent: [], stops: [], interrupts: 0 };
  f.q = new ParticipantQueues(async () => ['a'], async (text, ...rest) => { f.sent.push([text, rest[7]]); }, async id => { f.stops.push(id); }, () => {});
  f.q.job = () => f.over;
  f.q.interrupt = async () => { f.interrupts++; };
  return f;
}

test('a message written right after Stop reopens the job, even before the thread shows it as stopped', async () => {
  const f = await jobQueue();
  let attempts = 2;
  f.q.attempts = () => attempts;
  f.q.started('a');
  await f.q.send('queued before');
  await f.q.halt();
  await f.q.send('never mind, do this');
  f.q.idle('a'); await tick();
  assert.deepEqual(f.sent, [['never mind, do this', 2]], 'what was queued before Stop still waits');
  // It runs again: that Stop is spent, and says nothing about the new attempt.
  attempts = 3;
  assert.equal(f.q.written(), null);
  f.over = 3;
  assert.equal(f.q.written(), 3);
  // An ordinary thread has no job to reopen.
  f.q.job = () => undefined;
  assert.equal(f.q.written(), undefined);
});

test('a message still uploading when its job is stopped does not reopen it', async () => {
  // The phone reads what `written()` says as Send is pressed, uploads, and only then queues the message.
  const f = await jobQueue();
  const pressed = f.q.job();
  f.over = 1;
  await f.q.send('with a photo', 'message', undefined, pressed); await tick();
  assert.deepEqual(f.sent, [['with a photo', undefined]], 'the machine then refuses it');
  // Pressed once the job was over, and stopped again meanwhile: it still speaks of the first stop.
  f.q.idle('a'); const second = f.q.job(); f.over = 2;
  await f.q.send('another', 'message', undefined, second); await tick();
  assert.deepEqual(f.sent[1], ['another', 1]);
  const { readFileSync } = await import('node:fs');
  const phone = readFileSync(new URL('../src/phone/PhoneApp.tsx', import.meta.url), 'utf8');
  const send = phone.slice(phone.indexOf('  async function send() {'));
  assert.ok(send.indexOf('const reopenAfter = ') > 0 && send.indexOf('const reopenAfter = ') < send.indexOf('await '), 'read before anything is waited for');
  assert.match(send, /\.send\(body, "message", [^\n]+, reopenAfter\);/);
});

test('Steer in a job ends the turn of every worker without stopping the job', async () => {
  const f = await jobQueue();
  f.q.started('a'); f.q.started('b');
  await f.q.sendTo('look here first', ['a']);
  await f.q.steerQueued(f.q.items[0].id);
  assert.deepEqual([f.interrupts, f.stops], [1, []], 'one interrupt for the whole job, and no Stop');
  f.q.idle('a'); await tick();
  assert.deepEqual(f.sent, [], 'the other worker is still ending');
  f.q.idle('b'); await tick();
  assert.deepEqual(f.sent, [['look here first', undefined]]);
  // Its addressee can be idle while the other works.
  f.q.idle('a'); f.q.started('b');
  await f.q.steer('a', 'and this');
  assert.deepEqual([f.interrupts, f.stops], [2, []]);
  f.q.idle('b'); await tick();
  assert.equal(f.sent.length, 2);
  // An ordinary thread stops only the agents the message is for.
  f.q.job = () => undefined; f.q.idle('a'); f.q.started('a'); f.q.started('b');
  await f.q.steer('a', 'ordinary');
  assert.deepEqual([f.interrupts, f.stops], [2, ['a']]);
});

test('after Stop in a job, a new message reopens it and what was queued waits for Resume', async () => {
  for (const stop of ['haltParticipant', 'halt']) {
    const f = await jobQueue();
    f.q.started('a');
    await f.q.send('queued before'); await f.q.send('queued too');
    await f.q[stop]('a');
    assert.deepEqual(f.stops, ['a'], stop);
    f.over = 1; f.q.idle('a'); await tick();
    assert.deepEqual(f.sent, [], `${stop}: nothing queued goes by itself`);
    assert.equal(f.q.holdOf(f.q.items[0]), 'stopped');
    assert.equal(f.q.canSteerQueued(f.q.items[0]), false);

    await f.q.send('new idea'); await tick();
    assert.deepEqual(f.sent, [['new idea', 1]], `${stop}: no Resume needed`);
    f.over = null; f.q.idle('a'); await tick();
    assert.equal(f.sent.length, 1, `${stop}: the older ones still wait`);
    await f.q.send('and another'); await tick();
    assert.deepEqual(f.sent[1], ['and another', undefined]);
    f.q.idle('a'); f.q.resume('a'); await tick(); f.q.idle('a'); await tick();
    assert.deepEqual(f.sent.slice(2), [['queued before', undefined], ['queued too', undefined]], stop);
  }
});

test('Resume after Stop in a job sends what was queued as a new decision', async () => {
  const f = await jobQueue();
  f.q.started('a'); await f.q.send('queued before');
  await f.q.halt('a'); f.over = 1; f.q.idle('a'); await tick();
  f.q.resume(); await tick();
  assert.deepEqual(f.sent, [['queued before', 1]]);
});

test('a message still being prepared when its job is stopped is held too', async () => {
  const f = await jobQueue();
  let ready; f.q.started('a');
  const { done } = f.q.admit({ kind: 'message', routing: 'x', to: ['a'], label: 'x', keep: true, prepare: () => new Promise(resolve => { ready = () => resolve({ text: 'x' }); }) });
  const plain = f.q.send('y');
  await tick(); await f.q.halt('a'); ready(); await done; await plain;
  f.over = 1; f.q.idle('a'); await tick();
  assert.deepEqual(f.sent, []);
  assert.deepEqual(f.q.items.map(item => item.held), [true, true]);
});

test('stopping a single active worker holds only their follow-ups while a teammate keeps working', async () => {
  const f = await jobQueue();
  f.q.started('a'); f.q.started('b');
  f.q.attempts = () => 3;
  await f.q.sendTo('follow A', ['a']);
  await f.q.sendTo('follow B', ['b']);
  await f.q.haltParticipant('a', true);
  assert.deepEqual(f.stops, ['a']);
  assert.equal(f.q.written(), null);
  f.q.idle('a'); await tick();
  assert.deepEqual(f.sent, []);
  f.q.idle('b'); await tick();
  assert.deepEqual(f.sent, [['follow B', undefined]]);
  assert.equal(f.q.holdOf(f.q.items[0]), 'stopped');
});
