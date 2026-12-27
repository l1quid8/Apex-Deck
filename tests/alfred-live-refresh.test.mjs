import test from 'node:test';
import assert from 'node:assert/strict';
import { hostConnectionStore } from '../src/hostConnections.ts';
import { PersonalAssistantsCollection } from '../src/usePersonalAssistants.ts';
import { commandBackend } from '../src/commandBackend.ts';

const tick=()=>new Promise(resolve=>setImmediate(resolve));
function machine(id, hostId) {
  const connection=hostConnectionStore(id,id);
  connection.setStatus({kind:'connected',hostId});
  const listeners=new Map();
  const state={reads:0, revision:1, tasks:0};
  const route=commandBackend({
    supports:cap=>cap==='personal_assistant',
    listen:async(name,fn)=>{
      listeners.set(name,fn);
      return ()=>listeners.delete(name);
    },
    call:async cmd=>{
      if(cmd!=='personal_list') return null;
      state.reads++;
      const record={hostId,id:'asst',name:'Alfred',revision:state.revision,taskLifecycleSnapshotRevision:state.tasks,timezone:'UTC',utcOffsetMinutes:-new Date().getTimezoneOffset(),messages:[],tasks:[],events:[]};
      if (state.hold) await state.hold;
      return [record];
    },
  },{});
  route.host={id,name:id,connection};
  return {id,ref:{hostId,assistantId:'asst'},route,connection,state,listeners,
    changed(revision) {state.revision=revision;listeners.get('personal-changed')?.({assistantId:'asst',revision})}};
}
function fixture(t, device = 'mac') {
  t.mock.timers.enable({apis:['setTimeout','setInterval']});
  const a=machine('a','host1'), b=machine('b','host2');
  const routes={a:a.route,b:b.route};
  const collection=new PersonalAssistantsCollection({
    device, hosts:[a,b].map(m=>({id:m.id,name:m.id,remote:true})),
    hostBackend:id=>routes[id],offlineHost:id=>routes[id].host.connection.get().status.kind!=='connected',
  });
  const stop=collection.watch();
  t.after(stop);
  return {a,b,routes,collection,stop,async advance(ms=150){t.mock.timers.tick(ms);await tick()}};
}
test('saved changes refresh only their owner, coalesce bursts and still read separate task lifecycle changes',async t=>{
  const {a,b,collection,advance}=fixture(t);
  await tick();
  assert.equal(a.state.reads,1);
  for(let i=2;i<=51;i++) a.changed(i);
  await advance();
  assert.equal(a.state.reads,2);
  assert.equal(b.state.reads,1);
  assert.equal(collection.lane(a.ref).assistant.revision,51);
  a.changed(51);
  await advance();
  assert.equal(a.state.reads,2);
  a.state.tasks=7;
  a.listeners.get('assistant-tasks-changed')({});
  await advance();
  assert.equal(collection.lane(a.ref).assistant.taskLifecycleSnapshotRevision,7);
  assert.equal(a.state.reads,3);
});
test('a busy host gets one trailing refresh, while another host keeps making progress',async t=>{
  const {a,b,collection,advance}=fixture(t);
  await tick();
  let release;
  a.state.hold=new Promise(resolve=>release=resolve);
  a.changed(2);
  await advance();
  for(let i=3;i<20;i++){a.changed(i); await advance(100)}
  b.changed(5);
  await advance();
  assert.equal(collection.lane(b.ref).assistant.revision,5);
  assert.equal(a.state.reads,2);
  release();
  await tick();await advance();
  assert.equal(collection.lane(a.ref).assistant.revision,19);
  assert.equal(a.state.reads,3);
});
test('resync and same-id reconnect invalidate old reads even when they resolve last',async t=>{
  const {a,collection,advance}=fixture(t);
  await tick();
  let release;
  a.state.hold=new Promise(resolve=>release=resolve);
  a.changed(15);
  await advance();
  a.connection.setStatus({kind:'resync'});
  assert.equal(collection.lane(a.ref).offline,true);
  a.state.hold=null;
  a.state.revision=9;
  a.connection.setStatus({kind:'connected',hostId:a.ref.hostId});
  await advance();
  assert.equal(collection.lane(a.ref).assistant.revision,9);
  release();await tick();
  assert.equal(collection.lane(a.ref).assistant.revision,9);
  assert.equal(collection.lane(a.ref).offline,false);
});
test('replacing a backend under a route detaches old and late listeners, preserving legacy polling',async t=>{
  const {a,b,routes,collection,stop,advance}=fixture(t);
  await tick();
  const next=machine('a','new-host');
  let finish, cleaned=0;
  next.route.onAssistantChanged=()=>new Promise(resolve=>finish=()=>resolve(()=>cleaned++));
  routes.a=next.route;
  collection.syncRoutes();
  await advance();
  assert.equal(a.listeners.size,0);
  assert.equal(collection.lane(a.ref),null);
  assert.equal(collection.lane(next.ref).assistant.revision,1);
  next.state.revision=7;
  await advance(2600);
  assert.equal(collection.lane(next.ref).assistant.revision,7);
  b.changed(4);
  stop();finish();await tick();
  assert.equal(cleaned,1);
  assert.equal(b.listeners.size,0);
  await advance(60000);
  assert.equal(b.state.reads,1);
});

test('a suspended phone reconciles a missed change on foreground and detaches on shutdown', async t => {
  const doc = new EventTarget();
  doc.hidden = false;
  globalThis.document = doc;
  t.after(() => { delete globalThis.document; });
  const {a, collection, advance, stop} = fixture(t, 'phone');
  await tick();
  doc.hidden = true;
  doc.dispatchEvent(new Event('visibilitychange'));
  a.changed(12);
  await advance(31_000);
  assert.equal(a.state.reads, 1);
  doc.hidden = false;
  doc.dispatchEvent(new Event('visibilitychange'));
  await tick();
  assert.equal(collection.lane(a.ref).assistant.revision, 12);
  stop();
  doc.dispatchEvent(new Event('visibilitychange'));
  await tick();
  assert.equal(a.state.reads, 2);
});

test('a newer task snapshot can arrive alongside an older conversation', async t => {
  const {a, collection, advance} = fixture(t);
  await tick();
  a.changed(12);
  await advance();
  a.state.revision = 10;
  a.state.tasks = 17;
  a.listeners.get('assistant-tasks-changed')({});
  await advance();
  const record = collection.lane(a.ref).assistant;
  assert.equal(record.revision, 12);
  assert.equal(record.taskLifecycleSnapshotRevision, 17);
});

test('an unseen notification requests an immediate snapshot from its exact owner', async t => {
  const {a, b, collection} = fixture(t);
  await tick();
  collection.openNotification({notification: {data: {hostId: a.ref.hostId, assistantId: 'new'}}});
  await tick();
  assert.equal(a.state.reads, 2);
  assert.equal(b.state.reads, 1);
  assert.equal(collection.pendingLane(), null);
});

test('a backend without a connection store still wakes on change events', async t => {
  const {watchConversation} = await import('../src/alfred/watchConversation.ts');
  t.mock.timers.enable({apis:['setTimeout']});
  const {route, changed} = machine('local','host-1');
  delete route.host;
  let reads = 0;
  const observer = watchConversation(route, {
    seen: () => false, read: async () => { reads++; },
    visible: () => true, disconnected: () => assert.fail('unexpected disconnect'),
  });
  t.after(() => observer.stop());
  await tick();
  changed(2);
  t.mock.timers.tick(60);
  assert.equal(reads, 2);
});
