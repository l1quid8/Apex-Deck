import test from 'node:test';
import assert from 'node:assert/strict';
import { PersonalAssistantsCollection } from '../src/usePersonalAssistants.ts';
import { hostConnectionStore } from '../src/hostConnections.ts';
import { daemonTransport } from '../src/daemon/transport.ts';
import { LOST } from '../src/daemon/client.ts';

const tick = () => new Promise(resolve => setImmediate(resolve));
const ref = hostId => ({hostId, assistantId:'a'});
function device() {
  const data = new Map();
  return {
    get length() { return data.size; },
    key: i => [...data.keys()][i],
    getItem: key => data.get(key) ?? null,
    setItem: (key, value) => data.set(key, value),
    removeItem: key => data.delete(key),
    queued: () => [...data].filter(([key]) => key.startsWith('apex.alfred.outbox.')).map(([,raw]) => JSON.parse(raw)),
  };
}

async function setup(deviceType = 'phone') {
  const storage = device(), calls = [];
  const server = id => {
    const connection = hostConnectionStore(id,id);
    connection.setStatus({kind:'connected', hostId:id});
    const record = {id:'a',hostId:id,name:'Alfred',revision:1,counters:{event:5,message:0},messages:[],events:[],tasks:[]};
    return {
      host:{connection,id}, record, checked:true, holds:[], fail:null,
      supports(cap) { return cap !== 'alfred_delivery_v1' || this.checked; },
      async call(command, args) {
        if (command === 'personal_list') return [structuredClone(this.record)];
        if (command === 'personal_send') {
          calls.push([id,command,args]);
          return {assistant:record};
        }
        assert.equal(command,'personal_send_checked');
        assert.ok(storage.queued().some(v => v.envelope.requestId === args.requestId), 'written before RPC');
        calls.push([id,command,structuredClone(args)]);
        if (this.holds.length) await this.holds.shift();
        if (this.fail === 'paired') throw Object.assign(new Error('Reconnect.'),{reason:'alfred_link_changed'});
        if (this.fail === 'before') throw new Error(LOST);
        if (record.counters.event - args.afterEvent >= 500 || this.fail === 'review') throw new Error('Review the conversation.');
        const event = {id:'pe-'+ ++record.counters.event,requestId:args.requestId,state:'received',
          source:{kind:'human',text:args.text,viewContext:args.viewContext}};
        record.events.push(event);
        record.messages.push({id:'pm-'+ ++record.counters.message,role:'human',kind:'chat',eventId:event.id,text:args.text});
        record.revision++;
        if (this.fail === 'after') throw new Error(LOST);
        return {eventId:event.id,assistant:structuredClone(record)};
      },
    };
  };
  const a = server('one'), b = server('two'), routes = {one:a,two:b};
  const options = {
    device:deviceType, deviceStorage:storage,
    hosts:Object.keys(routes).map(id => ({id, name:'Work', remote:true})),
    hostBackend:id => routes[id],
    offlineHost:id => routes[id].host.connection.get().status.kind !== 'connected',
    viewContext:hostId => ({hostId,focusedThreadId:'first',openThreadIds:['first']}),
  };
  const reopen = () => new PersonalAssistantsCollection(options);
  const collection = reopen();
  await collection.refresh();
  return {storage, calls, a, b, options, routes, reopen, collection, lane:()=>collection.lane(ref('one'))};
}

test('the float keeps its original request identity and cannot replace an unconfirmed message',async()=>{
  const f = await setup();
  f.a.fail = 'before';
  const send = text => f.lane().queueMessage(text,undefined,undefined,'mac:float-1');
  await send('One');
  await tick();
  const [item] = f.storage.queued();
  assert.equal(item.envelope.requestId,'mac:float-1');
  assert.equal(item.state,'unconfirmed');
  f.a.record.revision++;
  f.a.record.counters.event++;
  f.a.host.connection.setStatus({kind:'reconnecting'});
  await send('One');
  assert.deepEqual(f.storage.queued(),[item]);
  await assert.rejects(send('Another'),/different message/);
  f.options.viewContext = hostId => ({hostId,focusedThreadId:'new',openThreadIds:['new']});
  await send('One');
  assert.deepEqual(f.storage.queued(),[item]);
  assert.equal(f.calls.length,1);
});

test('a cold phone can review and remove a message for its unpinned offline laptop without opening a conversation', async () => {
  const f = await setup();
  f.options.hosts = [{ id: 'local', name: 'Work', remote: true, transport: 'paired', tier: 'full' }];
  f.routes.local = f.a;
  const warm = f.reopen();
  await warm.refresh();
  sleep(f.a);
  await warm.refresh();
  await warm.lane(original).queueMessage('Remove while asleep');
  assert.deepEqual(warm.snapshot().unavailableQueues, []);
  const cold = f.reopen();
  await cold.refresh();
  const { roster, selected, shared, unavailableQueues } = cold.snapshot();
  assert.deepEqual(roster, []);
  assert.equal(selected, null);
  assert.equal(shared, null);
  assert.equal(cold.pendingLane(), null);
  assert.deepEqual(JSON.parse(JSON.stringify(unavailableQueues)), [{ ref: original, count: 1 }]);
  const delivery = unavailableQueues[0].review();
  const [{ id, text, state }] = delivery.pending;
  assert.deepEqual([text, state], ['Remove while asleep', 'queued']);
  delivery.discard(id);
  assert.deepEqual(cold.snapshot().unavailableQueues, []);
  assert.equal(cold.snapshot().selected, null);
  assert.deepEqual(f.storage.queued(), []);
  reconnect(f.a);
  await cold.refresh();
  await tick();
  assert.deepEqual(f.calls, []);
});

test('offline review keeps matching assistant IDs on same-name machines separate and leaves the other queue untouched', async () => {
  const f = await setup();
  for (const host of f.options.hosts) host.transport = 'paired';
  sleep(f.a); sleep(f.b);
  await f.lane().queueMessage('First');
  await f.collection.lane(ref('two')).queueMessage('Second');
  const paired = f.options.hosts;
  f.options.hosts = paired.slice(1);
  assert.deepEqual(f.reopen().snapshot().unavailableQueues.map(q => q.ref), [ref('two')]);
  f.options.hosts = paired;
  const cold = f.reopen();
  await cold.refresh();
  const queues = cold.snapshot().unavailableQueues;
  assert.deepEqual(queues.map(q => q.ref), [ref('one'), ref('two')]);
  const first = queues[0].review();
  assert.deepEqual(first.pending.map(p => p.text), ['First']);
  first.discard(first.pending[0].id);
  assert.deepEqual(cold.snapshot().unavailableQueues.map(q => q.ref), [ref('two')]);
  assert.deepEqual(f.storage.queued().map(q => q.envelope.text), ['Second']);
  reconnect(f.a);
  await cold.refresh();
  await tick();
  assert.deepEqual(f.calls, []);
  assert.deepEqual(cold.snapshot().unavailableQueues.map(q => q.ref), [ref('two')]);
  reconnect(f.b);
  await cold.refresh();
  await tick();
  assert.deepEqual(cold.snapshot().unavailableQueues, []);
  assert.deepEqual(f.calls.map(([host, , args]) => [host, args.text]), [['two', 'Second']]);
});

test('a pinned laptop can receive a text queued on a cold phone only after verified reconnect',async()=>{
  const f = await setup();
  f.lane().shared.set(true);
  f.a.host.connection.setStatus({kind:'reconnecting'});
  const offline=f.reopen();
  await offline.refresh();
  const cold=offline.snapshot();
  assert.equal(offline.lane(ref('one')),null);
  assert.deepEqual(cold.selected,ref('one'));
  cold.queueOffline('When you wake up');
  const [saved]=f.storage.queued();
  assert.deepEqual(saved.envelope,{assistantId:'a',expectedHostId:'one',afterEvent:5,requestId:saved.envelope.requestId,text:'When you wake up'});
  assert.match(saved.envelope.requestId,/^phone:/);
  assert.deepEqual(f.calls,[]);
  const second=f.reopen();
  await second.refresh();
  assert.equal(second.snapshot().sharedDelivery.pending[0].state,'queued');
  assert.deepEqual(second.snapshot().unavailableQueues, []);
  second.select(ref('two'));
  assert.equal(second.lane(ref('two')).delivery.pending.length,0);
  f.a.host.connection.setStatus({kind:'connected',hostId:'one'});
  await second.refresh();
  await tick();
  assert.equal(second.snapshot().queueOffline,undefined);
  assert.deepEqual(f.calls,[['one','personal_send_checked',saved.envelope]]);
  assert.equal(f.storage.queued().length,0);
  await second.refresh();
  assert.equal(f.calls.length,1);
});

test('a reopened desktop submits cold text once in order after a long gap without changing attempted messages',async()=>{
  const f = await setup();
  f.options.device = 'mac';
  f.options.hosts[0].transport = 'paired';
  f.lane().shared.set(true);
  f.a.host.connection.setStatus({kind:'reconnecting'});
  const cold = f.reopen();
  await cold.refresh();
  const {queueOffline} = cold.snapshot();
  queueOffline('First');
  queueOffline('Second');
  const ids = f.storage.queued().map(row => row.envelope.requestId);
  assert.equal(new Set(ids).size,2);
  ids.forEach(id=>assert.match(id,/^mac:/));
  f.a.record.revision++;
  f.a.record.counters.event=602;
  f.a.host.connection.setStatus({kind:'connected',hostId:'one'});
  const resumed = f.reopen();
  await resumed.refresh();
  await tick();
  await resumed.refresh();
  assert.deepEqual(f.calls.map(([,,args])=>[args.requestId,args.text,args.afterEvent]),[[ids[0],'First',602],[ids[1],'Second',603]]);
  assert.deepEqual(f.storage.queued(),[]);
});

test('offline composition never submits to a renamed route, a removed pin or an older host',async()=>{
  const f=await setup();
  f.lane().shared.set(true);
  f.a.host.connection.setStatus({kind:'reconnecting'});
  const cold=f.reopen();
  await cold.refresh();
  const queue=cold.snapshot().queueOffline;
  assert.equal(typeof queue,'function');
  assert.throws(()=>queue('   '),/Enter a message/);
  cold.select(ref('two'));
  assert.throws(()=>queue('Changed selection'));
  cold.select(ref('one'));
  const host=f.options.hosts[0];
  host.tier='read_only';
  assert.equal(cold.snapshot().queueOffline,undefined);
  assert.throws(()=>queue('No access'));
  host.tier='chat';
  f.a.host.connection.setStatus({kind:'connected',hostId:'other-owner'});
  assert.throws(()=>queue('Changed host'));
  f.a.host.connection.setStatus({kind:'reconnecting'});
  f.collection.unshare(ref('one'));
  assert.throws(()=>queue('Removed in another window'));
  cold.unshare(ref('one'));
  assert.throws(()=>queue('No pin'));
  f.a.host.connection.setStatus({kind:'connected',hostId:'one'});
  f.a.checked=false;
  await f.collection.refresh();
  f.lane().shared.set(true);
  f.a.host.connection.setStatus({kind:'reconnecting'});
  const legacy=f.reopen();
  await legacy.refresh();
  assert.equal(legacy.snapshot().queueOffline,undefined);
  assert.deepEqual(f.storage.queued(),[]);
  assert.deepEqual(f.calls,[]);
});

test('the outbox reconciles a lost acknowledgment across a cold restart without resubmitting',async()=>{
  const f = await setup();
  f.a.fail = 'after';
  await f.lane().queueMessage('Once.');
  await tick();
  assert.equal(f.lane().delivery.pending[0].state,'unconfirmed');
  assert.equal(f.storage.queued().length,1);
  const next = f.reopen();
  await next.refresh();
  assert.equal(next.lane(ref('one')).delivery.pending.length,0);
  assert.equal(f.storage.queued().length,0);
  assert.equal(f.calls.length,1);
  assert.equal(next.lane(ref('one')).assistant.messages.length,1);
});

test('a lost send replays the immutable envelope on the exact owner after restart',async()=>{
  const f = await setup();
  f.lane().shared.set(true);
  f.a.fail = 'before';
  await f.lane().queueMessage('Read [attached](attachment:doc-one)');
  await tick();
  const [original] = f.calls;
  f.a.host.connection.setStatus({kind:'reconnecting'});
  const next = f.reopen();
  await next.refresh();
  assert.equal(next.snapshot().sharedDelivery.pending.length,1);
  next.select(ref('two'));
  f.options.viewContext = hostId => ({hostId,focusedThreadId:'other',openThreadIds:['other']});
  f.a.record.counters.event = 6;
  f.a.record.revision++;
  f.a.fail = null;
  f.a.host.connection.setStatus({kind:'connected',hostId:'one'});
  await next.refresh();
  await tick();
  assert.deepEqual(f.calls,[original,original]);
  assert.equal(original[2].afterEvent,5);
  assert.equal(original[2].viewContext.focusedThreadId,'first');
  assert.equal(f.b.record.events.length,0);
  assert.equal(f.storage.queued().length,0);
});

test('more than a full retry window of offline sends drain in order with distinct IDs and no concurrent duplicate dispatch',async()=>{
  const f = await setup();
  f.a.host.connection.setStatus({kind:'reconnecting'});
  const text = Array.from({length:525}, (_,i)=>i%2 ? 'identical' : 'task '+i);
  for (const value of text) await f.lane().queueMessage(value);
  assert.equal(f.storage.queued().length,525);
  assert.equal(f.calls.length,0);
  f.a.record.counters.event += 600;
  f.a.record.revision++;
  const gate = Promise.withResolvers();
  f.a.holds.push(gate.promise);
  f.a.host.connection.setStatus({kind:'connected',hostId:'one'});
  await Promise.all(Array.from({length:20},()=>f.collection.refresh()));
  assert.equal(f.calls.length,1);
  gate.resolve();
  await tick();
  assert.deepEqual(f.calls.map(([, ,args])=>args.text),text);
  assert.equal(f.calls[0][2].afterEvent,605);
  assert.equal(f.calls.at(-1)[2].afterEvent,1129);
  assert.equal(new Set(f.calls.map(([, ,args])=>args.requestId)).size,text.length);
  assert.equal(f.storage.queued().length,0);
});

test('an expired request stays for review and never changes identity or silently turns into a new send',async()=>{
  const f = await setup();
  f.a.fail = 'review';
  await f.lane().queueMessage('Check first');
  await tick();
  await f.lane().queueMessage('Only after');
  await f.collection.refresh();
  const next = f.reopen();
  await next.refresh();
  const pending = () => next.lane(ref('one')).delivery;
  assert.deepEqual(pending().pending.map(p=>p.state),['review','queued']);
  assert.equal(f.calls.length,1);
  pending().retry(pending().pending[0].id);
  await tick();
  assert.deepEqual(f.calls[0],f.calls[1]);
  f.a.fail = null;
  pending().discard(pending().pending[0].id);
  await tick();
  assert.equal(f.calls[2][2].text,'Only after');
  assert.equal(f.storage.queued().length,0);
});

test('a downgraded host cannot accept queued sends by the legacy method',async()=>{
  const f = await setup();
  f.a.host.connection.setStatus({kind:'reconnecting'});
  await f.lane().queueMessage('original');
  f.a.checked = false;
  f.a.host.connection.setStatus({kind:'connected',hostId:'one'});
  await f.collection.refresh();
  assert.equal(f.calls.length,0);
  assert.equal(f.lane().delivery.pending[0].state,'review');
  assert.equal(f.lane().queueMessage,undefined);
  await f.lane().send('manual legacy turn');
  assert.equal(f.calls[0][1],'personal_send');
  const transport = daemonTransport({call:()=>assert.fail('unsupported command sent'),hasCapability:()=>false});
  assert.throws(()=>transport.call('personal_send_checked',{}),/update/i);
});

test('unpairing offline removes queued messages and rejects late submissions from the old lane',async()=>{
  const f = await setup();
  const lane = f.lane();
  f.a.host.connection.setStatus({kind:'reconnecting'});
  await lane.queueMessage('saved locally');
  const late = lane.queueMessage('still preparing');
  f.collection.forgetRoute('one');
  await assert.rejects(late,/assistant changed/);
  assert.equal(f.storage.queued().length,0);
  assert.equal(f.calls.length,0);
});

test('storage failure never sends or clears a message and a swapped host cannot take a queued send',async()=>{
  const f = await setup();
  const save = f.storage.setItem;
  f.storage.setItem = () => {throw new Error('quota');};
  await assert.rejects(f.lane().queueMessage('preserve'),/storage/);
  assert.equal(f.calls.length,0);
  f.storage.setItem = save;
  f.a.host.connection.setStatus({kind:'reconnecting'});
  const old = f.lane();
  await old.queueMessage('stay here');
  f.routes.one = f.b;
  await f.collection.refresh();
  await assert.rejects(old.queueMessage('wrong host'),/changed/);
  assert.equal(f.calls.length,0);
  assert.equal(f.storage.queued().length,1);
});

test('a cold restart after dispatch preserves the original window even before an error returns',async()=>{
  const f = await setup();
  const lost = Promise.withResolvers();
  f.a.holds.push(lost.promise);
  await f.lane().queueMessage('Same request after crash');
  const original = f.calls[0];
  assert.equal(f.storage.queued()[0].state,'unconfirmed');
  f.a.record.counters.event += 600;
  f.a.record.revision++;
  const next = f.reopen();
  await next.refresh();
  await tick();
  const pending = () => next.lane(ref('one')).delivery;
  assert.equal(pending().pending[0].state,'review');
  pending().retry(pending().pending[0].id);
  await tick();
  assert.deepEqual(f.calls,[original,original,original]);
  assert.equal(f.a.record.events.length,0);
  pending().discard(pending().pending[0].id);
  lost.reject(new Error(LOST));
  await tick();
  assert.equal(f.storage.queued().length,0,'a late failure cannot resurrect a removed item');
});

test('paired link replacement waits for confirmation and an SSH lane keeps its draft',async()=>{
  const f = await setup();
  f.a.fail = 'paired';
  await f.lane().queueMessage('Wait for the right connection');
  await tick();
  assert.equal(f.lane().delivery.pending[0].state,'unconfirmed');
  f.options.device = 'mac';
  f.options.hosts[0].ssh = 'server';
  f.a.fail = null;
  await f.collection.refresh();
  assert.equal(f.lane().queueMessage,undefined);
  await assert.rejects(f.lane().send('Manual turn'), /pair/i);
  assert.equal(f.calls.length,1);
  delete f.options.hosts[0].ssh;
  f.options.hosts[0].transport = 'paired';
  await f.collection.refresh();
  await tick();
  assert.equal(f.calls.length,2);
  assert.deepEqual(f.calls[0],f.calls[1]);
});

test('a pending message waits for chat access and never falls back on a paired Mac',async()=>{
  const f = await setup();
  const host = f.options.hosts[0];
  f.options.device = 'mac';
  host.transport = 'paired';
  f.a.host.connection.setStatus({kind:'reconnecting'});
  await f.lane().queueMessage('Wait for chat access');
  host.tier = 'read_only';
  f.a.host.connection.setStatus({kind:'connected',hostId:'one'});
  await f.collection.refresh();
  assert.equal(f.lane().delivery.pending[0].state,'queued');
  f.a.checked = false;
  await f.collection.refresh();
  assert.equal(f.lane().delivery.pending[0].state,'queued');
  host.tier = 'chat';
  await f.collection.refresh();
  assert.equal(f.lane().delivery.pending[0].state,'review');
  assert.deepEqual(f.calls,[]);
});

test('choosing a default checks the current sending route and always allows removing a pin',async()=>{
  const f = await setup();
  const host = f.options.hosts[0];
  const original = f.lane().shared;
  host.tier = 'read_only';
  assert.match(f.lane().shared.blockedReason,/chat access/i);
  assert.throws(()=>original.set(true),/chat access/i);
  assert.equal(f.reopen().snapshot().shared,null);
  host.tier = 'chat';
  f.options.device = 'mac';
  host.ssh = 'server';
  assert.match(f.lane().shared.blockedReason,/SSH/);
  assert.throws(()=>original.set(true),/SSH/);
  delete host.ssh;
  host.transport = 'paired';
  f.a.checked = false;
  assert.throws(()=>original.set(true),/update/i,'a new welcome supersedes the old list');
  await f.collection.refresh();
  assert.match(f.lane().shared.blockedReason,/update/i);
  assert.throws(()=>original.set(true),/update/i);
  await assert.rejects(f.lane().send('Not accepted'),/update/i);
  assert.equal(f.calls.length,0);
  f.options.device = 'phone';
  assert.equal(f.lane().shared.blockedReason,undefined);
  f.lane().shared.set(true);
  host.tier = 'read_only';
  assert.equal(f.lane().shared.enabled,true);
  f.lane().shared.set(false);
  assert.equal(f.reopen().snapshot().shared,null);
  assert.equal(f.calls.length,0);
});

test('wrong context for the same text and request id cannot confirm a lost reply',async()=>{
  const f = await setup();
  f.a.fail = 'after';
  await f.lane().queueMessage('Same text');
  await tick();
  f.a.record.events[0].source.viewContext.focusedThreadId = 'different';
  const next = f.reopen();
  await next.refresh();
  assert.equal(next.lane(ref('one')).delivery.pending[0].state,'review');
  assert.equal(f.calls.length,1);
});

test('phone shares stay held across a cold restart and are finished or returned by exact batch id',async()=>{
  const f = await setup();
  const changes = [];
  f.options.onQueuedShares = (ids,status) => changes.push([ids,status]);
  f.a.host.connection.setStatus({kind:'reconnecting'});
  await f.lane().queueMessage('Share same',undefined,['photo1']);
  await f.lane().queueMessage('Share same',undefined,['photo2']);
  const next = f.reopen();
  assert.ok(next.hasQueuedShare('photo1'));
  assert.ok(next.hasQueuedShare('photo2'));
  assert.deepEqual(changes,[]);
  f.a.fail = 'after';
  f.a.host.connection.setStatus({kind:'connected',hostId:'one'});
  await next.refresh();
  await tick();
  const controls = next.lane(ref('one')).delivery;
  controls.discard(controls.pending[1].id);
  await tick();
  assert.deepEqual(changes,[[['photo2'],'return'],[['photo1'],'accepted']]);
  assert.equal(f.calls.length,1);
  assert.equal(next.hasQueuedShare('photo1'),false);
  assert.equal(next.hasQueuedShare('photo2'),false);
});

test('no send starts if the attempt cannot be saved, and a recovered store can discard that exact copy',async()=>{
  const f = await setup();
  f.a.host.connection.setStatus({kind:'reconnecting'});
  await f.lane().queueMessage('Still here');
  const save = f.storage.setItem;
  f.storage.setItem = () => {throw new Error('quota')};
  f.a.host.connection.setStatus({kind:'connected',hostId:'one'});
  await f.collection.refresh();
  assert.equal(f.calls.length,0);
  assert.equal(f.lane().delivery.pending[0].state,'review');
  assert.equal(f.storage.queued()[0].state,'queued');
  f.storage.setItem = save;
  f.lane().delivery.discard(f.lane().delivery.pending[0].id);
  await tick();
  assert.equal(f.storage.queued().length,0);
  assert.equal(f.calls.length,0);
});

test('disconnecting the collection mid-drain leaves the next item for the new client',async()=>{
  const f = await setup();
  const stop = f.collection.watch();
  await tick();
  const gate = Promise.withResolvers();
  f.a.holds.push(gate.promise);
  await f.lane().queueMessage('First');
  await f.lane().queueMessage('Second');
  stop();
  gate.resolve();
  await tick();
  assert.equal(f.calls.length,1);
  assert.equal(f.storage.queued()[0].envelope.text,'Second');
  await f.reopen().refresh();
  await tick();
  assert.deepEqual(f.calls.map(c=>c[2].text),['First','Second']);
});

test('an accepted phone share is never returned as unsent after a storage cleanup error',async()=>{
  const f = await setup(), actions = [];
  f.options.onQueuedShares = (ids,status) => actions.push([ids,status]);
  const remove = f.storage.removeItem, save = f.storage.setItem;
  const gate = Promise.withResolvers();
  f.a.holds.push(gate.promise);
  await f.lane().queueMessage('Already sent',undefined,['batch']);
  f.storage.setItem = f.storage.removeItem = () => {throw Error('storage')};
  gate.resolve();
  await tick();
  const [copy] = f.lane().delivery.pending;
  assert.match(copy.problem,/Accepted/);
  assert.equal(copy.shareOnRemove, 'accepted');
  f.storage.setItem = save;
  f.storage.removeItem = remove;
  f.lane().delivery.discard(copy.id);
  await tick();
  assert.deepEqual(actions,[[['batch'],'accepted']]);
  assert.equal(f.calls.length,1);
});

test('unpair keeps clearing other messages when storage cannot remove one and preserves other owners',async()=>{
  const f = await setup();
  f.a.host.connection.setStatus({kind:'reconnecting'});
  f.b.host.connection.setStatus({kind:'reconnecting'});
  await f.lane().queueMessage('First');
  await f.lane().queueMessage('Second');
  await f.collection.lane(ref('two')).queueMessage('Other');
  const remove = f.storage.removeItem, save = f.storage.setItem;
  const first = f.lane().delivery.pending[0].id;
  f.storage.removeItem = k=>{if(k.includes(first)) throw Error('denied'); remove(k)};
  f.storage.setItem = (k,v)=>{if(k.includes(first)) throw Error('denied'); save(k,v)};
  assert.equal(f.collection.forgetRoute('one'),false);
  assert.equal(f.collection.lane(ref('one')),null);
  assert.deepEqual(f.storage.queued().map(i=>i.envelope.text),['First','Other']);
  f.storage.removeItem = remove;
  f.storage.setItem = save;
  assert.equal(f.collection.forgetRoute('one'),true);
  assert.deepEqual(f.storage.queued().map(i=>i.envelope.text),['Other']);
});

test('an unpair in a second window finds recent messages, keeps an independent route and cancels late dispatch',async()=>{
  const f = await setup();
  const second = f.reopen();
  await second.refresh();
  f.options.hosts.push({id:'second',name:'Duplicate route',remote:true});
  f.routes.second = f.a;
  const newest = f.reopen();
  const otherRoute={...f.options,hosts:[f.options.hosts[2]]};
  newest.update(otherRoute);
  await newest.refresh();
  assert.equal(newest.lane(ref('one')).routeHostId,'second');
  const lost = Promise.withResolvers();
  f.a.holds.push(lost.promise);
  await f.lane().queueMessage('Original route');
  const original = f.storage.queued()[0];
  f.a.host.connection.setStatus({kind:'reconnecting'});
  await newest.lane(ref('one')).queueMessage('Separate saved route');
  second.forgetRoute('one',['one']);
  assert.deepEqual(f.storage.queued().map(i=>i.envelope.text),['Separate saved route']);
  assert.equal(f.calls[0][2].requestId,original.envelope.requestId);
  lost.reject(new Error(LOST));
  await tick();
  f.a.host.connection.setStatus({kind:'connected',hostId:'one'});
  await f.collection.refresh();
  await tick();
  assert.equal(f.calls.filter(call=>call[2].requestId===original.envelope.requestId).length,1);
});

test('removing an in-flight route does not return an accepted share to the phone inbox',async()=>{
  const f = await setup(), actions = [];
  f.options.onQueuedShares = (ids,status) => actions.push([ids,status]);
  const gate = Promise.withResolvers();
  f.a.holds.push(gate.promise);
  await f.lane().queueMessage('Working',undefined,['queued-photo']);
  f.collection.forgetRoute('one');
  gate.resolve();
  await tick();
  assert.equal(f.a.record.events.length,1);
  assert.deepEqual(actions,[[['queued-photo'],'discarded']]);
  assert.equal(f.storage.queued().length,0);
});

for (const late of ['receipt','error']) {
  test(`a snapshot unblocks the next message and a late ${late} cannot take over its delivery`, async () => {
    const f = await setup();
    const first = Promise.withResolvers(), second = Promise.withResolvers();
    const call = f.a.call.bind(f.a);
    f.a.call = async (cmd, args) => {
      const result = await call(cmd, args);
      if (cmd === 'personal_send_checked' && args.text === 'First') await first.promise;
      return result;
    };
    await f.lane().queueMessage('First');
    await tick();
    f.a.holds.push(second.promise);
    await f.lane().queueMessage('Second');
    assert.equal(f.calls.length, 1);
    await f.collection.refresh();
    assert.deepEqual(f.lane().delivery.pending.map(p => [p.text,p.state]), [['Second','sending']]);
    assert.equal(f.calls[1][2].afterEvent, 6);
    if (late === 'error') first.reject(new Error(LOST));
    else first.resolve();
    await tick();
    await f.lane().queueMessage('Third');
    await f.collection.refresh();
    assert.deepEqual(f.calls.map(c => c[2].text), ['First','Second']);
    assert.deepEqual(f.lane().delivery.pending.map(p => p.state), ['sending','queued']);
    second.resolve();
    await tick();
    assert.deepEqual(f.calls.map(c => c[2].text), ['First','Second','Third']);
    assert.deepEqual(f.a.record.messages.map(m => m.text), ['First','Second','Third']);
    assert.equal(f.storage.queued().length, 0);
  });
}

test('a mismatched request snapshot allows review even if the old RPC has no reply', async () => {
  const f = await setup();
  const gate = Promise.withResolvers();
  f.a.holds.push(gate.promise);
  await f.lane().queueMessage('Local');
  const requestId = f.calls[0][2].requestId;
  f.a.record.events.push({id:'pe-6', requestId, source:{kind:'human',text:'Other'}});
  f.a.record.revision++;
  await f.collection.refresh();
  const controls = f.lane().delivery;
  assert.equal(controls.pending[0].state, 'review');
  controls.discard(requestId);
  assert.equal(f.storage.queued().length, 0);
  await f.lane().queueMessage('Next');
  await tick();
  assert.equal(f.calls.length, 2);
  gate.reject(new Error(LOST));
  await tick();
  assert.equal(f.calls.length, 2);
});

const original = ref('one'), moved = {hostId:'two', assistantId:'alfred-transfer1'};
function transfer(f, rollback = false, attempt = 'transfer1') {
  const mark = (record, phase, peer, archived) => {
    record.revision++;
    record.ownerTransfer = {phase, attempt, peer};
    if (archived) record.archivedAt = 100;
    else delete record.archivedAt;
  };
  f.b.record.id = moved.assistantId;
  mark(f.a.record, rollback ? 'restored' : 'frozen', moved, !rollback);
  mark(f.b.record, rollback ? 'released' : 'active', original, rollback);
}
const reconnect = server => server.host.connection.setStatus({kind:'connected', hostId:server.record.hostId});
const sleep = server => server.host.connection.setStatus({kind:'reconnecting'});
const reviews = lane => lane.transferReviews?.flatMap(group => group.pending.map(m => m.text)) ?? [];

for (const device of ['phone', 'mac']) test(device + ' holds old queued sends through verified transfer and rollback without blocking new work', async () => {
  const f = await setup();
  f.options.device = device;
  f.options.hosts[0].name = 'Laptop';
  f.options.hosts[1].name = 'Server';
  for (const host of f.options.hosts) host.transport = 'paired';
  f.lane().shared.set(true);
  sleep(f.a);
  const old = f.reopen();
  await old.refresh();
  const enqueue = old.snapshot().queueOffline;
  enqueue('Review quote');
  const [before] = f.storage.queued();
  transfer(f);
  reconnect(f.a);
  const next = f.reopen();
  await next.refresh();
  assert.deepEqual(next.snapshot().shared.ref, moved);
  assert.deepEqual(next.lane(moved).delivery.pending, []);
  assert.deepEqual(reviews(next.lane(moved)), ['Review quote']);
  const [review] = next.lane(moved).transferReviews;
  assert.equal(review.hostName, 'Laptop');
  assert.equal(review.retry, undefined);
  assert.deepEqual(f.storage.queued()[0].envelope, before.envelope);
  assert.equal(f.storage.queued()[0].state, 'review');
  old.snapshot().sharedDelivery.retry(before.envelope.requestId);
  assert.equal(f.storage.queued()[0].state, 'review');
  sleep(f.a);
  const serverOnly = f.reopen();
  await serverOnly.refresh();
  assert.deepEqual(reviews(serverOnly.lane(moved)), ['Review quote']);
  sleep(f.b);
  const sleeping = f.reopen();
  await sleeping.refresh();
  assert.deepEqual(sleeping.snapshot().unavailableQueues, []);
  sleeping.snapshot().queueOffline('Hold on the return move');
  transfer(f, true);
  reconnect(f.a); reconnect(f.b);
  const restored = f.reopen();
  await restored.refresh(); await tick();
  assert.deepEqual(restored.snapshot().shared.ref, original);
  assert.deepEqual(reviews(restored.lane(original)), ['Review quote','Hold on the return move']);
  assert.deepEqual(f.calls, []);
  await restored.lane(original).queueMessage('Start fresh');
  await tick();
  assert.deepEqual(f.calls.map(([host,,args])=>[host,args.text]), [['one','Start fresh']]);
  assert.equal(f.storage.queued().length,2);
  for (const group of restored.lane(original).transferReviews) group.discard(group.pending[0].id);
  await tick();
  assert.deepEqual(f.storage.queued(), []);
  assert.equal(f.calls.length,1);
});

test('a device asleep for an entire move holds earlier sends but can queue new texts in the restored generation', async () => {
  const f = await setup();
  f.lane().shared.set(true);
  sleep(f.a);
  const old = f.reopen();
  await old.refresh();
  const enqueue = old.snapshot().queueOffline;
  enqueue('Before move');
  transfer(f, true);
  reconnect(f.a);
  const restored = f.reopen();
  await restored.refresh(); await tick();
  assert.deepEqual(f.calls, []);
  assert.deepEqual(reviews(restored.lane(original)), ['Before move']);
  sleep(f.a);
  const cold = f.reopen();
  await cold.refresh();
  assert.throws(() => enqueue('Stale sender'), /changed/i);
  cold.snapshot().queueOffline('After move');
  reconnect(f.a);
  const ready = f.reopen();
  await ready.refresh(); await tick();
  assert.deepEqual(f.calls.map(([host,,args])=>[host,args.text]), [['one','After move']]);
  assert.deepEqual(reviews(ready.lane(original)), ['Before move']);
});

test('a reciprocal merge reconciles accepted replies and keeps mismatched machines from seeing old text', async () => {
  const f = await setup();
  f.a.fail = 'after';
  await f.lane().queueMessage('Already accepted');
  await tick();
  sleep(f.a);
  await f.lane().queueMessage('Local only');
  transfer(f);
  f.b.record.ownerTransfer.attempt = 'wrong';
  reconnect(f.a);
  const next = f.reopen();
  await next.refresh();
  assert.deepEqual(f.storage.queued().map(item=>item.envelope.text),['Local only']);
  assert.deepEqual(reviews(next.lane(moved)), []);
  f.b.record.ownerTransfer.attempt = 'transfer1';
  f.b.record.revision++;
  await next.refresh();
  assert.deepEqual(reviews(next.lane(moved)), ['Local only']);
  assert.equal(f.calls.length,1);
});

test('a frozen pin stays read-only and shows its held text when only the laptop is reachable', async () => {
  const f = await setup();
  f.lane().shared.set(true);
  sleep(f.a);
  await f.lane().queueMessage('Saved locally');
  transfer(f);
  reconnect(f.a); sleep(f.b);
  f.options.storage = {getItem:()=>null, setItem(){}};
  const pending = f.reopen();
  await pending.refresh();
  assert.equal(pending.snapshot().queueOffline, undefined);
  assert.equal(pending.snapshot().selected, null);
  assert.match(pending.pendingLane().problem, /read-only/);
  assert.deepEqual(reviews(pending.pendingLane()), ['Saved locally']);
  pending.select(pending.snapshot().roster[0].ref);
  assert.deepEqual(pending.pendingLane().ref,original);
  await assert.rejects(pending.pendingLane().send('wait'), /read-only/);
  reconnect(f.b);
  await pending.refresh();
  assert.deepEqual(pending.snapshot().selected, moved);
  assert.deepEqual(reviews(pending.lane(moved)), ['Saved locally']);
  assert.deepEqual(f.calls, []);
});

test('old uncertain and never-started shares retain their distinct removal behavior and cannot be retried', async () => {
  const f = await setup(), actions = [];
  f.options.onQueuedShares = (ids,status) => actions.push([ids,status]);
  f.a.fail = 'before';
  await f.lane().queueMessage('Unknown delivery',undefined,['first']);
  await tick();
  sleep(f.a);
  await f.lane().queueMessage('Unsent',undefined,['second']);
  const envelopes = f.storage.queued().map(i=>i.envelope);
  transfer(f);
  reconnect(f.a);
  const next = f.reopen();
  await next.refresh();
  assert.deepEqual(f.storage.queued().map(i=>i.envelope),envelopes);
  const [review] = next.lane(moved).transferReviews;
  assert.deepEqual(review.pending.map(i=>i.shareOnRemove), ['discarded','return']);
  assert.match(review.pending[0].problem, /unconfirmed/i);
  assert.deepEqual(actions,[]);
  for (const item of review.pending) review.discard(item.id);
  assert.deepEqual(actions,[[['first'],'discarded'],[['second'],'return']]);
  assert.equal(f.calls.length,1);
});

test('failed device storage during a move cannot release a stale envelope on rollback', async () => {
  const f = await setup();
  sleep(f.a);
  await f.lane().queueMessage('Review after storage recovery');
  const before = f.storage.queued();
  transfer(f);
  reconnect(f.a);
  const save = f.storage.setItem;
  f.storage.setItem = () => { throw Error('full'); };
  await f.collection.refresh();
  transfer(f, true);
  await f.reopen().refresh();
  await tick();
  assert.deepEqual(f.calls, []);
  assert.deepEqual(f.storage.queued(),before);
  f.storage.setItem = save;
  const recovered = f.reopen();
  await recovered.refresh();
  assert.deepEqual(reviews(recovered.lane(original)), ['Review after storage recovery']);
  assert.deepEqual(f.calls, []);
});

test('desktop review survives a laptop going offline in the same session and leaves unrelated pins unchanged', async () => {
  const { setAssistantComposerField } = await import('../src/assistantComposerDrafts.ts');
  const f = await setup('mac');
  const sourceKey = f.lane().draftKey;
  const unrelated = {hostId:'two',assistantId:'a'};
  f.collection.lane(unrelated).shared.set(true);
  setAssistantComposerField(sourceKey,'text','Local notes\n\nAttached file: /private/user.pdf');
  transfer(f);
  await f.collection.refresh();
  const prior = f.collection.lane(moved).previousDraft;
  assert.equal(prior?.text,'Local notes');
  assert.deepEqual(f.collection.snapshot().shared.ref, unrelated);
  sleep(f.a);
  await f.collection.refresh();
  assert.equal(f.collection.lane(moved).previousDraftKey,undefined);
  assert.deepEqual(f.collection.lane(moved).previousDraft, prior);
  assert.deepEqual(f.collection.snapshot().shared.ref, unrelated);
  assert.equal(f.storage.length,1);
  assert.equal(f.calls.length,0);
  reconnect(f.a);
  f.a.record.ownerTransfer.attempt = 'conflicting';
  f.a.record.revision++;
  await f.collection.refresh();
  assert.equal(f.collection.lane(moved).previousDraft, undefined);
  sleep(f.a);
  await f.collection.refresh();
  assert.equal(f.collection.lane(moved).previousDraft, undefined);
  reconnect(f.a);
  f.a.record.ownerTransfer.attempt = 'transfer1';
  f.a.record.revision++;
  await f.collection.refresh();
  assert.deepEqual(f.collection.lane(moved).previousDraft, prior);
  sleep(f.a);
  f.b.record.ownerTransfer.attempt = 'other';
  f.b.record.revision++;
  await f.collection.refresh();
  assert.equal(f.collection.lane(moved).previousDraft, undefined);
  f.b.record.ownerTransfer.attempt = 'transfer1';
  f.b.record.revision++;
  f.collection.forgetRoute('one',['one']);
  await f.collection.refresh();
  assert.equal(f.collection.lane(moved).previousDraft, undefined);
  setAssistantComposerField(sourceKey,'text','');
});

for (const missing of ['source link','source row','destination row','destination peer']) {
  test('a verified draft is hidden after an authoritative roster loses its ' + missing, async () => {
    const {setAssistantComposerField} = await import('../src/assistantComposerDrafts.ts');
    const f = await setup('mac'), sourceKey = f.lane().draftKey;
    setAssistantComposerField(sourceKey,'text','Earlier draft');
    transfer(f);
    await f.collection.refresh();
    assert.equal(f.collection.lane(moved).previousDraft.text,'Earlier draft');
    if (missing === 'source link') {
      delete f.a.record.ownerTransfer;
    } else if (missing === 'destination peer') {
      f.b.record.ownerTransfer.peer = {...original, assistantId:'different'};
      f.b.record.name = 'Stale display name';
    } else {
      const server = missing === 'source row' ? f.a : f.b;
      server.call = async () => [];
    }
    await f.collection.refresh();
    sleep(f.a);
    if (missing === 'destination row') f.b.call = async () => [structuredClone(f.b.record)];
    await f.collection.refresh();
    assert.equal(f.collection.lane(moved).previousDraft, undefined);
    assert.equal(f.collection.lane(moved).name,'Alfred');
    setAssistantComposerField(sourceKey,'text','');
  });
}

test('unpair hides the previous phone draft immediately and retries failed receipt cleanup', async () => {
  const { setAssistantComposerField } = await import('../src/assistantComposerDrafts.ts');
  const f = await setup('phone');
  const key = f.lane().draftKey;
  setAssistantComposerField(key,'text','Old notes');
  try {
    transfer(f);
    await f.collection.refresh();
    assert.equal(f.collection.lane(moved).previousDraft?.text,'Old notes');
    const receipt = Array.from({length:f.storage.length},(_,i)=>f.storage.key(i))
      .find(k=>k.startsWith('apex-deck.phone.alfred-draft-move.v1:'));
    assert.ok(receipt);
    const remove = f.storage.removeItem, save = f.storage.setItem;
    f.storage.removeItem = k=>{if(k===receipt) throw Error('denied'); remove(k)};
    f.storage.setItem = (k,v)=>{if(k===receipt) throw Error('denied'); save(k,v)};
    sleep(f.a);
    assert.equal(f.collection.forgetRoute('one',['one']),false);
    assert.equal(f.collection.lane(moved).previousDraft,undefined);
    assert.ok(f.storage.getItem(receipt));
    f.storage.removeItem = remove;
    f.storage.setItem = save;
    assert.equal(f.collection.forgetRoute('one',['one']),true);
    assert.equal(f.storage.getItem(receipt),null);
    const reopened = f.reopen();
    await reopened.refresh();
    assert.equal(reopened.lane(moved).previousDraft,undefined);
    assert.equal(f.calls.length,0);
  } finally {
    setAssistantComposerField(key,'text','');
  }
});
