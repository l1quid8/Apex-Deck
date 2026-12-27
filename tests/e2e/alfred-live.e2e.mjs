import assert from 'node:assert/strict';
import path from 'node:path';
import test from 'node:test';
import { openPhoneHost } from '../../src/phoneBackend.ts';
import { socketLink } from './link.mjs';
import { PersonalAssistantsCollection } from '../../src/usePersonalAssistants.ts';
import { eventually, workspaceFixture } from './workspace-fixture.mjs';

test('the phone reads saved turns from another client and catches up across a daemon restart', async t => {
  const f = await workspaceFixture(t, 'ad-live', {replyForPrompt: () => 'Recorded once.'});
  const host = await f.host('server');
  const profile = {...f.profile, access:'read'};
  await host.client.call('session_save',{session:{version:1,profiles:[profile],workspaces:[]}});
  const a = await host.client.call('personal_create', {name:'Alfred',folder:f.root,profile,workspaceVersion:4});
  const ref = {hostId:host.hostId,assistantId:a.id};
  const machine = {id:'server',name:'Server',kind:'server',url:'ws://fixture',token:''};
  let away = false;
  const connect = async () => {
    if (away) throw new Error('Phone offline');
    return socketLink(path.join(host.data,'daemon.sock'));
  };
  const phone = openPhoneHost(machine,connect,{quitStopsWork:false});
  t.after(()=>phone.close());
  await phone.start();
  const collection = new PersonalAssistantsCollection({
    hosts:[{id:'server',name:'Server',remote:true}], device:'phone',
    offlineHost:()=>phone.connection.get().status.kind!=='connected',hostBackend:()=>phone.backend,
  });
  const states = [];
  t.after(phone.connection.subscribe(()=>states.push(phone.connection.get().status.kind)));
  const lane = ()=>collection.lane(ref);
  const stop = collection.watch();
  t.after(stop);
  await eventually('first roster',()=>lane()?.assistant);
  const send = requestId=>host.client.call('personal_send',{assistantId:a.id,requestId,text:'Reply once.'});
  const responses = ()=>lane().assistant.messages.filter(m=>m.role==='assistant' && m.text==='Recorded once.');
  const live = [];
  const off = await phone.backend.onAssistantChanged(event=>live.push(event));
  t.after(off);
  const sent = await send('mac-first');
  await eventually('saved event reached the phone',()=>live.some(event=>event.assistantId===a.id && event.revision>=sent.assistant.revision));
  await eventually('reply without a manual refresh',()=>responses().length===1);
  away=true;
  await host.stop();
  await eventually('phone retained offline lane',()=>lane()?.offline);
  assert.equal(responses().length,1);
  await host.start();
  assert.equal(host.hostId,ref.hostId);
  await send('mac-second');
  await eventually('second reply saved on server',async()=>{
    const current=await host.client.call('personal_get',{assistantId:a.id});
    return current.events.filter(e=>e.state==='done').length===2;
  });
  assert.equal(responses().length,1);
  away=false;
  phone.connection.retryNow();
  await eventually('authoritative snapshot after the gap',()=>!lane().offline && responses().length===2);
  assert.ok(states.includes('resync'));
  assert.deepEqual(collection.snapshot().selected,ref);
  assert.deepEqual(lane().assistant.events.map(e=>e.attempts),[1,1]);
});
