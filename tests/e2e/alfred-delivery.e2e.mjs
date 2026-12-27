import assert from 'node:assert/strict';
import test from 'node:test';
import { PersonalAssistantsCollection } from '../../src/usePersonalAssistants.ts';
import { hostConnectionStore } from '../../src/hostConnections.ts';
import { LOST } from '../../src/daemon/client.ts';
import { eventually, workspaceFixture } from './workspace-fixture.mjs';

async function machine(t) {
  const f = await workspaceFixture(t, 'ad-send', {replyForPrompt: () => 'Delivery confirmed.'});
  const host = await f.host('server');
  const profile = {...f.profile, access: 'read'};
  await host.client.call('session_save', {session:{version:1,profiles:[profile],workspaces:[]}});
  const a = await host.client.call('personal_create', {name:'Alfred',folder:f.root,profile,workspaceVersion:4});
  const read = () => host.client.call('personal_get', {assistantId:a.id});
  return {host, a, read};
}

test('the host verifies owner, retained intent and retry window, including after restart', async t => {
  const {host, a, read} = await machine(t);
  assert.equal(host.client.hasCapability('alfred_delivery_v1'), true);
  const envelope = {
    expectedHostId:host.hostId, assistantId:a.id, afterEvent:a.counters.event,
    requestId:'mac:one', text:'Reply to this test once.',
    viewContext:{hostId:host.hostId,openThreadIds:['one'],focusedThreadId:'one'},
  };
  const send = changes => host.client.call('personal_send_checked', {...envelope,...changes});
  await assert.rejects(send({expectedHostId:'another'}), /another machine/);
  await assert.rejects(send({afterEvent:4}), /review/i);
  assert.equal((await read()).counters.event, 0);
  const receipts = await Promise.all(Array.from({length:12}, () => send({})));
  assert.equal(receipts.filter(r => !r.duplicate).length, 1);
  assert.equal(new Set(receipts.map(r => r.eventId)).size, 1);
  await assert.rejects(send({text:'Different message'}), /already used/);
  await assert.rejects(send({viewContext:{hostId:host.hostId,openThreadIds:['two']}}), /already used/);
  await assert.rejects(send({expectedHostId:'another'}), /another machine/);
  assert.equal((await send({requestId:'phone:one'})).duplicate, false);
  await eventually('two intentional responses', async () =>
    (await read()).messages.filter(m => m.text === 'Delivery confirmed.').length === 2);
  await host.stop();
  await host.start();
  const repeated = await send({});
  assert.equal(repeated.duplicate, true);
  assert.equal(repeated.eventId, receipts[0].eventId);
  const current = await read();
  assert.deepEqual(current.events.map(e => e.attempts), [1,1]);
  assert.equal(current.messages.filter(m => m.role === 'human' && m.text === envelope.text).length, 2);
  assert.equal(current.messages.filter(m => m.text === 'Delivery confirmed.').length, 2);
});

function pairedDevice(host, a, call) {
  const hostId = host.hostId, ref = {hostId, assistantId:a.id};
  const data = new Map();
  const deviceStorage = {
    get length() {return data.size;},
    key:i=>[...data.keys()][i],
    getItem:k=>data.get(k) ?? null,
    setItem:(k,v)=>data.set(k,v),
    removeItem:k=>data.delete(k),
  };
  return async () => {
    const connection = hostConnectionStore('paired','VPS');
    connection.setStatus({kind:'connected',hostId});
    const backend = {
      host:{connection,id:'paired'},
      supports: cap => host.client.hasCapability(cap),
      call,
    };
    const client = new PersonalAssistantsCollection({
      device:'mac', deviceStorage, hosts:[{id:'paired',name:'VPS',remote:true,transport:'paired'}],
      offlineHost:()=>false, hostBackend:()=>backend,
      viewContext:()=>({hostId,openThreadIds:['t1'],focusedThreadId:'t1'}),
    });
    await client.refresh();
    return {lane:() => client.lane(ref), refresh:client.refresh};
  };
}

test('a committed send with a dropped response survives both client and daemon restarts', async t => {
  const {host, a, read} = await machine(t);
  const sent = [];
  const boot = pairedDevice(host, a, async (cmd,args) => {
    const result = await host.client.call(cmd,args);
    if (cmd === 'personal_send_checked') {
      sent.push(result.eventId);
      throw new Error(LOST);
    }
    return result;
  });
  const {lane:old} = await boot();
  await old().queueMessage('Check recovery, once.');
  await eventually('host committed but client has no receipt', () =>
    old().delivery.pending[0]?.state === 'unconfirmed');
  assert.ok(sent[0]);
  await eventually('first reply saved', async () => (await read()).events[0].state === 'done');
  await host.stop();
  await host.start();
  const {lane:fresh} = await boot();
  assert.deepEqual(fresh().delivery.pending,[]);
  assert.equal(sent.length,1);
  const result = await read();
  assert.deepEqual(result.events.map(e=>[e.id,e.attempts]),[[sent[0],1]]);
  assert.deepEqual(result.messages.filter(m => m.eventId === sent[0]).map(m=>m.text),
    ['Check recovery, once.','Delivery confirmed.']);
});

test('a saved first message lets the next send proceed while its receipt is still held', async t => {
  const {host, a, read} = await machine(t);
  const held = Promise.withResolvers(), sends = [];
  const boot = pairedDevice(host, a, async (cmd,args) => {
    const response = host.client.call(cmd,args);
    if (cmd === 'personal_send_checked') {
      sends.push(response);
      if (sends.length === 1) {
        await response;
        await held.promise;
      }
    }
    return response;
  });
  const {lane,refresh} = await boot();
  await lane().queueMessage('First');
  const first = await sends[0];
  assert.ok(first.eventId);
  await lane().queueMessage('Second');
  assert.equal(sends.length,1);
  await refresh();
  assert.equal(sends.length,2);
  held.resolve();
  await eventually('both replies saved and the queue clear', async () =>
    !lane().delivery.pending.length && (await read()).messages.filter(m => m.text === 'Delivery confirmed.').length === 2);
  const saved = await read();
  assert.equal(sends.length,2);
  assert.deepEqual(saved.events.map(e => [e.id,e.attempts]), [[first.eventId,1],[(await sends[1]).eventId,1]]);
  assert.deepEqual(saved.events.map(e => saved.messages.filter(m => m.eventId === e.id).map(m => m.text)),
    [['First','Delivery confirmed.'],['Second','Delivery confirmed.']]);
});
