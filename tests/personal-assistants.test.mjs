import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { transform } from 'sucrase';
import { assistantIdentityKey } from '../src/assistantIdentity.ts';
import { PersonalAssistantsCollection } from '../src/usePersonalAssistants.ts';
import { needsAttestation } from '../desktop/provenance.mjs';
import { usesPairedAlfred } from '../desktop/hostIdentity.mjs';
import { createPersonalVoiceBridge } from '../src/voice/personalBridge.ts';
import { assistantsRunning } from '../src/closing.ts';
const defer = () => { let resolve; const promise = new Promise(r => { resolve = r; }); return { promise, resolve }; };
const ref = (hostId, assistantId = 'asst-1') => ({ hostId, assistantId });
const record = (hostId, id = 'asst-1', revision = 1) => ({ id, hostId, revision, name: `${hostId}/${id}`, timezone: 'UTC', profile: null, allowedFolders: [], messages: [], tasks: [], style: '', modes: {read:'ask',write:'ask',send:'ask',spend:'ask'},budget:{},privacy:{localOnly:false,allowedEndpoints:[]},contextBudgetChars:1000 });
function fixture() {
 const calls = [], lists = {local:[record('mac')],a:[record('alpha'),record('alpha','asst-2')],b:[record('beta')]}, offline = new Set(), handlers = {};
 const hosts = [{id:'local',name:'Mac',remote:false},{id:'a',name:'A',remote:true},{id:'b',name:'B',remote:true}];
 const routes = Object.fromEntries(hosts.map(h => [h.id,{host:{connection:{get:()=>({status:{kind:'connected',hostId:{local:'mac',a:'alpha',b:'beta'}[h.id]}})}},call:async(cmd,args)=>{calls.push([h.id,cmd,args]); if(handlers[h.id+':'+cmd]) return handlers[h.id+':'+cmd](args); if(cmd==='personal_list') return lists[h.id]; if(cmd==='personal_machine_claim') return []; return {assistant:record({local:'mac',a:'alpha',b:'beta'}[h.id],args.assistantId,2)};},saveAttachment:async(id,name)=>{calls.push([h.id,'attachment',{id,name}]);return '/saved/'+name;},pickFolder:async()=>'/folder',copyAttachment:async(id)=>{calls.push([h.id,'copy',{id}]);return '/copied';}}]));
 const storage = {value:null,getItem(){return this.value;},setItem(k,v){this.value=v;}};
 const options = {hosts,hostBackend:id=>routes[id],offlineHost:id=>offline.has(id),device:'phone',storage};
 return {collection:new PersonalAssistantsCollection(options),options,calls,lists,offline,handlers,storage,routes};
}
test('collection discovers every local and remote record with durable identities, and persists exact selection',async()=>{
 const f=fixture(); await f.collection.refresh();
 assert.deepEqual(f.collection.snapshot().assistants.map(x=>x.ref),[ref('mac'),ref('alpha'),ref('alpha','asst-2'),ref('beta')]);
 f.collection.select(ref('beta')); const restored=new PersonalAssistantsCollection(f.options);await restored.refresh();assert.deepEqual(restored.snapshot().selected,ref('beta'));
 assert.equal(f.calls.some(([,cmd])=>cmd==='personal_create'),false);
});
function sharedFixture() {
 const f=fixture();
 const data=new Map();
 f.options.deviceStorage={getItem:key=>data.get(key)??null,setItem:(key,value)=>data.set(key,value),removeItem:key=>data.delete(key)};
 for(const route of Object.values(f.routes)) route.supports=cap=>cap==='alfred_home_v1';
 for(const list of Object.values(f.lists)) for(const row of list)row.name='Alfred';
 return {...f,data,reopen:()=>new PersonalAssistantsCollection(f.options)};
}

test('the default choice explains offline texts only for an eligible computer and sending device', async () => {
  const source = readFileSync(new URL('../src/alfred/SharedAlfred.tsx', import.meta.url), 'utf8');
  const body = transform(source.replace(/^import .*;$/gm, '').replace(/^export /gm, ''), {
    transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'automatic', production: true,
  }).code;
  const Setting = new Function('require', 'useState', 'assistantIdentityKey', body + '\nreturn SharedSetting;')(
    createRequire(import.meta.url), React.useState, assistantIdentityKey);
  const f = sharedFixture(), host = f.options.hosts[0], owner = ref('mac');
  const render = () => renderToStaticMarkup(React.createElement(Setting, { lane: f.collection.lane(owner) }));
  f.options.device = 'mac';
  f.lists.local[0].counters = { event: 0, message: 0 };
  await f.collection.refresh();
  assert.match(render(), /Update Deck on this machine to queue messages offline/);
  assert.doesNotMatch(render(), /Set as default on this device/);
  f.routes.local.supports = cap => ['alfred_home_v1', 'alfred_delivery_v1'].includes(cap);
  await f.collection.refresh();
  assert.match(render(), /without a VPS.*asleep or off.*Set as default on this device/);
  assert.doesNotMatch(render(), /Quitting stops Alfred/);
  f.routes.local.quitStopsWork = true;
  assert.match(render(), /Keep Deck open on this computer\. Quitting stops Alfred/);
  f.routes.a.quitStopsWork = true;
  assert.doesNotMatch(renderToStaticMarkup(React.createElement(Setting, { lane: f.collection.lane(ref('alpha')) })), /Quitting stops Alfred/);
  f.options.device = 'phone';
  assert.doesNotMatch(render(), /Quitting stops Alfred/);
  Object.assign(host, { remote: true, transport: 'paired', tier: 'chat' });
  assert.match(render(), /queue texts offline/);
  assert.match(render(), /Calls and stopping replies require/);
  host.tier = 'full';
  assert.match(render(), /Update Deck on the paired machine to make calls and stop replies/);
  f.collection.lane(owner).shared.set(true);
  assert.match(render(), /your default here.*computer reconnects/);
  host.tier = 'read_only';
  assert.match(render(), /read-only access/);
  assert.doesNotMatch(render(), /without a VPS|queue texts offline/);
  delete host.transport;
  Object.assign(host, { tier: 'full', ssh: 'server' });
  assert.match(render(), /SSH/);
  assert.doesNotMatch(render(), /without a VPS/);
  const server = renderToStaticMarkup(React.createElement(Setting, { lane: f.collection.lane(ref('alpha')) }));
  assert.match(server, /Choose the same assistant/);
  assert.doesNotMatch(server, /without a VPS/);
});

test('a shared default survives a cold offline launch, same-name collision, explicit switch and notification',async()=>{
 const f=sharedFixture(), owner=ref('beta');
 await f.collection.refresh();
 f.collection.lane(owner).shared.set(true);
 assert.deepEqual(f.collection.snapshot().selected,owner);
 f.collection.select(ref('mac'));
 f.collection.openNotification({notification:{data:ref('alpha')}});
 assert.deepEqual(f.collection.snapshot().selected,ref('alpha'));
 f.offline.add('b');
 const reopened=f.reopen();
 await reopened.refresh();
 const state=reopened.snapshot();
 assert.deepEqual(state.selected,owner);
 assert.equal(state.shared.hostName,'B');
 assert.equal(state.shared.name,'Alfred');
 assert.equal(state.roster.filter(row=>row.shared).length,1);
 assert.equal(state.roster.find(row=>row.shared).offline,true);
 assert.equal(reopened.lane(owner),null);
 assert.throws(()=>reopened.lane(ref('alpha')).shared.set(false),/default/i);
 f.offline.delete('b');
 f.routes.b.host.connection.get=()=>({status:{kind:'connected',hostId:'another'}});
 f.lists.b=[{...record('another'),name:'Alfred'}];
 await reopened.refresh();
 assert.deepEqual(reopened.snapshot().selected,owner);
 assert.equal(reopened.lane(owner),null);
 assert.equal(f.calls.some(([,cmd])=>cmd==='personal_send'),false);
 f.routes.b.host.connection.get=()=>({status:{kind:'connected',hostId:'beta'}});
 f.lists.b=[{...record('beta'),name:'Alfred'}];
 await reopened.refresh();
 assert.equal(reopened.lane(owner).shared.enabled,true);
 assert.equal(reopened.snapshot().roster.filter(row=>row.shared).length,1);
 await reopened.lane(owner).send('hello');
 assert.deepEqual(f.calls.filter(([,cmd])=>cmd==='personal_send').map(([route])=>route),['b']);
 reopened.lane(owner).shared.set(false);
 assert.equal(f.reopen().snapshot().shared,null);
});

test('a shared default requires a current verified lane and durable storage, and clears on archive or unpair',async()=>{
 const f=sharedFixture(), owner=ref('alpha');
 await f.collection.refresh();
 const lane=f.collection.lane(owner);
 f.offline.add('a');
 assert.throws(()=>lane.shared.set(true),/offline/i);
 f.offline.clear();
 const storage=f.options.deviceStorage;
 f.options.deviceStorage={...storage,setItem:()=>{throw Error('disabled')}};
 assert.throws(()=>lane.shared.set(true),/save/i);
 assert.equal(f.collection.snapshot().shared,null);
 f.options.deviceStorage=storage;
 lane.shared.set(true);
 assert.doesNotMatch([...f.data.values()].join(''),/profile|allowedFolders|messages|tasks/);
 f.lists.a=[{...record('alpha','asst-1',3),archivedAt:123}];
 await f.collection.refresh();
 assert.equal(f.reopen().snapshot().shared,null);
 f.collection.lane(ref('beta')).shared.set(true);
 f.offline.add('b');
 const cold=f.reopen();
 await cold.refresh();
 cold.forgetRoute('b');
 assert.equal(f.reopen().snapshot().shared,null);
 assert.notDeepEqual(cold.snapshot().selected,ref('beta'));
});

test('no stale lane can pin an assistant after route replacement, including a reused name or id',async()=>{
 const f=sharedFixture();
 await f.collection.refresh();
 const lane=f.collection.lane(ref('alpha'));
 f.routes.a={...f.routes.a};
 await f.collection.refresh();
 assert.throws(()=>lane.shared.set(true),/removed|available|identity/i);
 f.collection.lane(ref('alpha')).shared.set(true);
 const before=f.collection.snapshot().shared;
 f.routes.a.host.connection.get=()=>({status:{kind:'connected',hostId:'other'}});
 f.lists.a=[{...record('other'),name:'Alfred'}];
 await f.collection.refresh();
 assert.deepEqual(f.collection.snapshot().shared,before);
 assert.deepEqual(f.collection.snapshot().selected,ref('alpha'));
 assert.equal(f.collection.lane(ref('alpha')),null);
});

test('unpair drops a late roster response and clears the saved pin even if removing the storage key fails',async()=>{
 const f=sharedFixture(), owner=ref('beta'), gate=defer();
 await f.collection.refresh();
 f.collection.lane(owner).shared.set(true);
 f.handlers['b:personal_list']=()=>gate.promise;
 const pending=f.collection.refresh();
 f.options.deviceStorage.removeItem=()=>{throw Error('failed')};
 f.collection.forgetRoute('b');
 f.options.hosts=f.options.hosts.filter(h=>h.id!=='b');
 gate.resolve(f.lists.b);
 await pending;
 assert.equal(f.collection.snapshot().hosts.some(h=>h.routeHostId==='b'),false);
 assert.equal(f.collection.lane(owner),null);
 assert.equal(f.reopen().snapshot().shared,null);
});

test('removing a second route to the same verified host keeps the shared default',async()=>{
 const f=sharedFixture(), owner=ref('alpha');
 f.routes.b.host.connection.get=()=>({status:{kind:'connected',hostId:'alpha'}});
 f.lists.b=f.lists.a;
 await f.collection.refresh();
 const lane=f.collection.lane(owner);
 lane.shared.set(true);
 const other=lane.routeHostId==='a'?'b':'a';
 f.collection.forgetRoute(other,['alpha']);
 assert.deepEqual(f.reopen().snapshot().shared.ref,owner);
 assert.equal(f.collection.lane(owner).offline,false);
});

test('summaries carry paused, tasks and projects for the shared status, not a status string',async()=>{
 const f=fixture();f.lists.local=[{...record('mac'),paused:true,tasks:[{id:'t',status:'needsYou'}],projects:[{project:{hostId:'mac',workspaceId:'w',cwd:'/r'},tools:'ask'}]}];await f.collection.refresh();
 const mac=f.collection.snapshot().assistants[0];assert.equal(mac.paused,true);assert.deepEqual(mac.personalTasks.map(t=>t.id),['t']);assert.equal(mac.projects[0].project.cwd,'/r');assert.equal('status' in mac,false);
});
test('summaries say which assistants run on this Mac and pass on the replies they are working on',async()=>{
 const f=fixture();f.lists.local=[{...record('mac'),events:[{id:'e',requestId:'r',state:'processing'}]}];await f.collection.refresh();
 const [mac,alpha]=f.collection.snapshot().assistants;
 assert.equal(mac.onThisMac,true);assert.deepEqual(mac.events.map(e=>e.state),['processing']);
 assert.equal(alpha.onThisMac,false);assert.deepEqual(alpha.events,[]);
});
test('the snapshot names this Mac, so a command an assistant elsewhere runs here can be told apart',async()=>{
 const f=fixture();assert.equal(f.collection.snapshot().localHostId,undefined);
 f.lists.a=[{...record('alpha'),tasks:[{id:'t',goal:'List',status:'running',operation:{tool:'host.command',host:'mac',cwd:'/f',argv:['ls']}}]}];await f.collection.refresh();
 const snap=f.collection.snapshot();assert.equal(snap.localHostId,'mac');
 const alpha=snap.assistants.find(a=>a.ref.hostId==='alpha');assert.equal(alpha.onThisMac,false);assert.equal(alpha.personalTasks[0].operation.host,snap.localHostId);
});
test('a command an assistant elsewhere runs here still counts as running after its machine goes offline',async()=>{
 const f=fixture();f.lists.a=[{...record('alpha'),tasks:[{id:'t',goal:'List',status:'running',operation:{tool:'host.command',host:'mac',cwd:'/f',argv:['ls']}}]}];await f.collection.refresh();
 f.offline.add('a');await f.collection.refresh();
 const snap=f.collection.snapshot();assert.equal(snap.assistants.find(a=>a.ref.hostId==='alpha').offline,true);
 assert.deepEqual(assistantsRunning(snap.assistants,snap.localHostId),[{name:'alpha/asst-1',thread:'',workspace:'List',state:'working'}]);
});
test('offline records retain freshness and selection; successful absence removes them and selects an existing identity',async()=>{
 const f=fixture();await f.collection.refresh();f.collection.select(ref('beta'));const seen=f.collection.snapshot().assistants[3].lastSeen;
 f.offline.add('b');f.lists.b=[];await f.collection.refresh();assert.deepEqual(f.collection.snapshot().selected,ref('beta'));assert.equal(f.collection.snapshot().assistants[3].offline,true);assert.equal(f.collection.snapshot().assistants[3].lastSeen,seen);
 await assert.rejects(f.collection.lane(ref('beta')).send('no'),/offline/i);
 f.offline.delete('b');await f.collection.refresh();assert.equal(f.collection.lane(ref('beta')),null);assert.deepEqual(f.collection.snapshot().selected,ref('mac'));
});
test('unsupported and empty hosts are explained; mismatched record ownership is rejected',async()=>{
 const f=fixture();f.handlers['a:personal_list']=()=>{throw new Error('unknown variant personal_list');};f.lists.b=[];f.lists.local=[record('imposter')];await f.collection.refresh();assert.equal(f.collection.snapshot().assistants.length,0);assert.match(f.collection.snapshot().hosts.find(h=>h.routeHostId==='a').problem,/update/i);assert.equal(f.collection.snapshot().hosts.find(h=>h.routeHostId==='b').state,'empty');assert.match(f.collection.snapshot().hosts[0].problem,/owner|identity/i);
});
test('late send, reaction, configure, approval and memory remain on their captured owner and reject stale revisions',async()=>{
 const f=fixture();await f.collection.refresh();const lane=f.collection.lane(ref('alpha'));const pending=defer();f.handlers['a:personal_send']=()=>pending.promise;const work=lane.send('hi');f.collection.select(ref('beta'));pending.resolve({assistant:record('alpha','asst-1',9)});await work;
 for(const action of [()=>lane.react('m','👍',true),()=>lane.configure({name:'new'}),()=>lane.decide('d','hash',true),()=>lane.remember('private'),()=>lane.cancel('t')]) await action();
 assert.deepEqual(f.collection.snapshot().selected,ref('beta'));assert.equal(f.collection.lane(ref('alpha')).assistant.revision,9);await f.collection.refresh();assert.equal(f.collection.lane(ref('alpha')).assistant.revision,9);
 assert.ok(f.calls.filter(([,cmd])=>['personal_send','personal_react','personal_configure','personal_decide','personal_memory_add','personal_cancel'].includes(cmd)).every(([host,,args])=>host==='a'&&args.assistantId==='asst-1'));
});
test('out of order lists cannot delete or regress a newer snapshot',async()=>{
 const f=fixture();await f.collection.refresh();const slow=defer();let n=0;f.handlers['a:personal_list']=()=>++n===1?slow.promise:[record('alpha','asst-1',8)];const old=f.collection.refresh();await f.collection.refresh();slow.resolve([]);await old;assert.equal(f.collection.lane(ref('alpha')).assistant.revision,8);
});
test('saved steps read by event ID on the captured assistant owner', async () => {
 const f = fixture();
 const reply = { by: 'asst-1', seq: 0, steps: [], todo: [], dropped: 0 };
 f.handlers['a:personal_steps'] = () => reply;
 await f.collection.refresh();
 const lane = f.collection.lane(ref('alpha'));
 f.collection.select(ref('beta'));
 assert.deepEqual(await lane.readSteps('reply-event'), reply);
 assert.deepEqual(f.calls.at(-1), ['a', 'personal_steps', { assistantId: 'asst-1', eventId: 'reply-event' }]);

 const response = defer();
 f.handlers['a:personal_steps'] = () => response.promise;
 const reading = lane.readSteps('reply-event');
 f.lists.a = [];
 await f.collection.refresh();
 response.resolve(reply);
 await assert.rejects(reading, /removed|available/i);
});
test('attachments carry original owner through selection changes and deleted owners reject late attachments',async()=>{
 const f=fixture();await f.collection.refresh();const lane=f.collection.lane(ref('alpha'));const d=defer();f.routes.a.saveAttachment=async(id)=>{f.calls.push(['a','attachment',{id}]);return d.promise;};const save=lane.saveAttachment('x',new Uint8Array([1]));f.collection.select(ref('beta'));d.resolve('/alpha/x');assert.equal(await save,'/alpha/x');assert.equal(lane.draftKey,'["alpha","asst-1"]');assert.equal(lane.attachmentKey,'["alpha","asst-1"]');await lane.pickFolder();assert.ok(f.calls.some(([host,cmd,args])=>host==='a'&&cmd==='copy'&&args.id==='asst-1'));
 f.lists.a=[];await f.collection.refresh();await assert.rejects(lane.send('gone'),/available|removed/i);
});
test('the desktop session owns new grants and a reviewed copy goes only to its captured waiting task', async () => {
  const f = fixture();
  const owner = f.options.hosts[1];
  Object.assign(owner, { transport: 'paired', tier: 'full', daemonHostId: 'alpha' });
  f.collection.update({ ...f.options, bridge: true });
  const record = f.lists.a[0];
  record.machines = [{ hostId: 'mac', name: 'Mac', folder: 'grant:origin', service: { availability: 'locked' } }];
  record.tasks = [{ id: 'invoice', status: 'waiting', wait: { kind: 'machine', hostId: 'mac' },
    operation: { tool: 'machine.read', host: 'mac' }, decision: { status: 'approved', paramsHash: 'reviewed' } }];
  await f.collection.refresh();
  await f.collection.bridge();
  const lane = () => f.collection.lane(ref('alpha'));
  assert.equal(f.calls.some(([,cmd]) => cmd === 'personal_machine_claim'), false);
  assert.equal(lane().copyMachineFile, undefined);
  assert.match(lane().machineFolder.problem, /Update/);
  f.routes.a.supports = capability => capability === 'alfred_machine_v2';
  owner.tier = 'read_only';
  assert.equal(lane().copyMachineFile, undefined);
  assert.match(lane().machineFolder.problem, /full access/);
  owner.tier = 'full';
  assert.equal(lane().linkThisMac, undefined);
  assert.deepEqual(lane().machineFolder.ref, { hostId: 'mac', assistantId: 'asst-1', ownerId: 'alpha', routeId: 'a' });
  const supply = lane().copyMachineFile;
  f.collection.select(ref('beta'));
  await assert.rejects(supply('invoice', 0, 'stale'));
  await assert.rejects(supply('different', 1, 'wrong'));
  f.handlers['a:personal_machine_copy'] = () => ({ kind: 'accepted' });
  await supply('invoice', 1, 'reviewed text');
  f.routes.a.supports = () => false;
  await assert.rejects(supply('invoice', 1, 'lost support'));
  assert.deepEqual(f.calls.filter(([,cmd]) => cmd === 'personal_machine_copy'), [['a', 'personal_machine_copy', {
    expectedHostId: 'alpha', assistantId: 'asst-1', taskId: 'invoice', expectedRevision: 1, machineId: 'mac', paramsHash: 'reviewed', text: 'reviewed text',
  }]]);
});

test('bridge visits all linked identities while closed and serializes claim passes by owner',async()=>{
 const f=fixture();for(const list of Object.values(f.lists))for(const a of list)a.machines=[{hostId:'mac',name:'Mac',folder:'/folder'}];await f.collection.refresh();f.collection.select(ref('beta'));const pending=defer();f.handlers['a:personal_machine_claim']=()=>pending.promise;const first=f.collection.bridge();await f.collection.bridge();pending.resolve([]);await first;const claims=f.calls.filter(([,cmd])=>cmd==='personal_machine_claim');assert.deepEqual(claims.map(([host,,args])=>[host,args.assistantId]).sort(),[['a','asst-1'],['a','asst-2'],['b','asst-1'],['local','asst-1']]);
});
test('push registers token for all identities, opens exact host owner, and ambiguous old pushes do not select by id',async()=>{
 const f=fixture();await f.collection.refresh();await f.collection.registerPushToken('token');assert.equal(f.calls.filter(([,cmd])=>cmd==='personal_push_register').length,4);f.collection.openNotification({notification:{data:{hostId:'beta',assistantId:'asst-1'}}});assert.deepEqual(f.collection.snapshot().selected,ref('beta'));assert.equal(f.collection.openNotification({notification:{data:{assistantId:'asst-1'}}}),null);assert.deepEqual(f.collection.snapshot().selected,ref('beta'));
});

test('a list started before a completed write cannot remove its updated owner', async()=>{
 const f=fixture();await f.collection.refresh();const slow=defer(), sent=defer();f.handlers['a:personal_list']=()=>slow.promise;f.handlers['a:personal_send']=()=>sent.promise;const write=f.collection.lane(ref('alpha')).send('new');const poll=f.collection.refresh();sent.resolve({assistant:record('alpha','asst-1',2)});await write;slow.resolve([]);await poll;assert.equal(f.collection.lane(ref('alpha')).assistant.revision,2);
});
test('deleting an owner while an attachment is pending rejects the saved path',async()=>{
 const f=fixture();await f.collection.refresh();const d=defer();f.routes.a.saveAttachment=async()=>d.promise;const work=f.collection.lane(ref('alpha')).saveAttachment('x',new Uint8Array([1]));f.lists.a=[];await f.collection.refresh();d.resolve('/old/x');await assert.rejects(work,/removed/i);assert.equal(f.collection.lane(ref('alpha')),null);
});
test('legacy configure rejects unsupported extended fields before sending any mutation',async()=>{
 const f=fixture();await f.collection.refresh();const lane=f.collection.lane(ref('alpha'));assert.throws(()=>lane.configure({profile:{}}),/support/i);assert.throws(()=>lane.configure({look:{seed:'new'}}),/support/i);assert.equal(f.calls.some(([,cmd])=>cmd==='personal_configure'),false);
});
test('a notification during initial discovery selects its exact owner after the list arrives',async()=>{
 const f=fixture();f.collection.openNotification({notification:{data:{hostId:'beta',assistantId:'asst-1'}}});await f.collection.refresh();assert.deepEqual(f.collection.snapshot().selected,ref('beta'));
});
test('malformed push identities open the safe view without throwing',async()=>{
 const f=fixture();await f.collection.refresh();assert.doesNotThrow(()=>f.collection.openNotification({notification:{data:{hostId:{},assistantId:'asst-1'}}}));assert.deepEqual(f.collection.snapshot().selected,ref('mac'));
});
test('a verified new alias rebinds a durable owner after the old route is removed',async()=>{
 const f=fixture();await f.collection.refresh();const old=f.collection.lane(ref('alpha'));const route=f.routes.a;f.collection.update({...f.options,hosts:[{id:'new-a',name:'New A',remote:true}],hostBackend:id=>id==='new-a'?route:f.routes[id]});await f.collection.refresh();await f.collection.lane(ref('alpha')).send('new route');await assert.rejects(old.send('old route'),/identity|offline|available/i);
});
test('a list completing after its alias backend was replaced cannot add the old owner',async()=>{
 const f=fixture(), pending=defer();f.handlers['a:personal_list']=()=>pending.promise;const poll=f.collection.refresh();f.routes.a=f.routes.b;pending.resolve([record('alpha')]);await poll;assert.equal(f.collection.lane(ref('alpha')),null);await f.collection.refresh();assert.equal(f.collection.snapshot().assistants.some(a=>a.ref.hostId==='alpha'),false);
});
test('negotiated workspace settings preserve editor revision and exact captured owner across selection changes',async()=>{
 const f=fixture();f.routes.a.supports=cap=>cap==='assistant_workspace_v4';await f.collection.refresh();const lane=f.collection.lane(ref('alpha'));const pending=defer();f.handlers['a:personal_workspace_configure']=()=>pending.promise;const input={expectedRevision:1,settings:{name:'Saved',look:{seed:'retained'}},profile:{id:'owned',display_name:'Owned',backend:{kind:'agent',tool:'claude_code'}},projects:[{project:{hostId:'beta',workspaceId:'w',cwd:'/repo'},tools:'full'}]};const save=lane.configureWorkspace(input);f.collection.select(ref('beta'));pending.resolve({assistant:record('alpha','asst-1',10)});await save;assert.deepEqual(f.collection.snapshot().selected,ref('beta'));assert.equal(f.collection.lane(ref('alpha')).assistant.revision,10);assert.deepEqual(f.calls.find(([,cmd])=>cmd==='personal_workspace_configure'),['a','personal_workspace_configure',{...input,assistantId:'asst-1'}]);assert.equal(f.collection.lane(ref('beta')).configureWorkspace,undefined);
});
test('cold exact push waits for its offline owner, while explicit selection cancels that pending target',async()=>{
 const f=fixture();f.offline.add('b');f.collection.openNotification({notification:{data:{hostId:'beta',assistantId:'asst-1'}}});await f.collection.refresh();f.offline.delete('b');await f.collection.refresh();assert.deepEqual(f.collection.snapshot().selected,ref('beta'));
 const g=fixture();g.offline.add('b');g.collection.openNotification({notification:{data:{hostId:'beta',assistantId:'asst-1'}}});await g.collection.refresh();g.collection.select(ref('alpha'));g.offline.delete('b');await g.collection.refresh();assert.deepEqual(g.collection.snapshot().selected,ref('alpha'));
});
test('bridge cannot deliver original command output to a replacement host after local execution',async()=>{
 const f=fixture(), executing=defer(), claimed=defer();let owner='alpha';f.routes.a.host.connection.get=()=>({status:{kind:'connected',hostId:owner}});f.lists.a[0].machines=[{hostId:'mac',name:'Mac',folder:'/folder'}];await f.collection.refresh();f.handlers['a:personal_machine_claim']=()=>[{taskId:'t',opId:'o',operation:{tool:'host.command',host:'mac',cwd:'/folder',argv:['echo','hi']}}];f.handlers['local:personal_execute_local']=()=>{claimed.resolve();return executing.promise;};const warn=console.warn;console.warn=()=>{};try{const work=f.collection.bridge();await claimed.promise;owner='beta';executing.resolve({exitCode:0,output:'alpha private output'});await work;assert.equal(f.calls.some(([,cmd])=>cmd==='personal_machine_result'),false);}finally{console.warn=warn;}
});
test('linking cannot mutate a replacement assistant host after local allowance completes',async()=>{
 const f=fixture(), allowed=defer();let owner='alpha';f.routes.a.host.connection.get=()=>({status:{kind:'connected',hostId:owner}});await f.collection.refresh();f.handlers['local:personal_machine_allow']=()=>allowed.promise;const work=f.collection.lane(ref('alpha')).linkThisMac('/folder');owner='beta';allowed.resolve({hostId:'mac',folder:'/folder'});await assert.rejects(work,/identity|offline/i);assert.equal(f.calls.some(([,cmd])=>cmd==='personal_machine_link'),false);
});
test('an exact push for an assistant created since the last poll selects it after authoritative discovery',async()=>{
 const f=fixture();await f.collection.refresh();f.collection.openNotification({notification:{data:{hostId:'beta',assistantId:'asst-2'}}});f.lists.b.push(record('beta','asst-2'));await f.collection.refresh();assert.deepEqual(f.collection.snapshot().selected,ref('beta','asst-2'));
});
test('an older in-flight list cannot discard a newer exact notification target',async()=>{
 const f=fixture();await f.collection.refresh();const old=defer();f.handlers['b:personal_list']=()=>old.promise;const work=f.collection.refresh();f.collection.openNotification({notification:{data:{hostId:'beta',assistantId:'asst-2'}}});old.resolve([record('beta')]);await work;delete f.handlers['b:personal_list'];f.lists.b.push(record('beta','asst-2'));await f.collection.refresh();assert.deepEqual(f.collection.snapshot().selected,ref('beta','asst-2'));
});
test('an unseen exact notification presents an attributed pending lane with no writable fallback',async()=>{
 const f=fixture();await f.collection.refresh();f.collection.openNotification({notification:{data:{hostId:'beta',assistantId:'asst-2'}}});const waiting=f.collection.pendingLane();assert.equal(waiting.assistant,null);assert.equal(waiting.offline,true);assert.deepEqual(waiting.ref,ref('beta','asst-2'));await assert.rejects(waiting.send('never to mac'),/waiting/i);assert.equal(f.calls.some(([,cmd])=>cmd==='personal_send'),false);f.collection.select(ref('alpha'));assert.equal(f.collection.pendingLane(),null);
});

test('imported assistant summaries retain the host legacy marker instead of looking verified', async () => {
 const f=fixture(); const legacy={sourceSha256:'a'.repeat(64),importedAtMs:1,verified:false};
 f.lists.local[0].legacy=legacy; await f.collection.refresh();
 assert.deepEqual(f.collection.snapshot().assistants.find(a=>a.ref.hostId==='mac').legacy,legacy);
 assert.equal(f.collection.snapshot().assistants.find(a=>a.ref.hostId==='beta').legacy,undefined);
});

test('phone creation checks the owner shown when setup opened before writing', async () => {
 const f = fixture();
 await f.collection.refresh();
 f.routes.a.supports = cap => cap === 'assistant_workspace_v4';
 await assert.rejects(f.collection.create('a', {}, 'previous-owner'), /identity changed/);
 assert.equal(f.calls.some(([,cmd]) => cmd === 'personal_create'), false);
});

test('explicit creation persists on its captured authenticated machine and selects the returned durable owner',async()=>{
 const f=fixture();await f.collection.refresh();f.routes.a.supports=cap=>cap==='assistant_workspace_v4';
 const pending=defer();f.handlers['a:personal_create']=()=>pending.promise;
 const input={workspaceVersion:4,name:'New teammate',folder:'~/apex-assistant',profile:{id:'p',display_name:'New teammate',backend:{kind:'agent',tool:'codex',model:'offered'},persona:'',access:'full',effort:'low'},look:{seed:'new-seed',color:'#aabbcc',kind:'pixel'},projects:[]};
 const creating=f.collection.create('a',input);f.collection.select(ref('beta'));pending.resolve({...record('alpha','new'),name:input.name,profile:input.profile,look:input.look});
 assert.deepEqual(await creating,ref('alpha','new'));assert.deepEqual(f.collection.snapshot().selected,ref('alpha','new'));assert.equal(f.collection.lane(ref('alpha','new')).assistant.profile.access,'full');assert.deepEqual(f.calls.find(([,cmd])=>cmd==='personal_create'),['a','personal_create',input]);
});
test('only a full verified desktop pairing can create on the selected host, with a checked identity', async () => {
 const f=fixture();
 const target=f.options.hosts[1];
 Object.assign(target,{transport:'paired',tier:'full',daemonHostId:'alpha',hostEndpointId:'endpoint'});
 const desktop=new PersonalAssistantsCollection({...f.options,device:'mac'});
 f.routes.a.supports=cap=>cap==='assistant_workspace_v4';
 await desktop.refresh();
 const input={workspaceVersion:4,name:'Guest',folder:'/work',profile:{},look:{},projects:[]};
 f.handlers['a:personal_create']=()=>record('alpha','new');
 assert.match(desktop.creationProblem('a','alpha'), /update/i);
 await assert.rejects(desktop.create('a',input,'alpha'),/update/i);
 f.routes.a.supports=cap=>['assistant_workspace_v4','alfred_paired_setup_v1'].includes(cap);
 for(const change of [{transport:undefined,ssh:'host'},{tier:'read_only'},{tier:'chat'},{daemonHostId:'other'},{hostEndpointId:undefined}]) {
  const before={...target};Object.assign(target,change);
  assert.match(desktop.creationProblem('a','alpha'), /pair|identity|access/i);
  await assert.rejects(desktop.create('a',input,'alpha'),/pair|identity|access/i);
  Object.assign(target,before);
 }
 assert.equal(f.calls.filter(([,cmd])=>cmd==='personal_create').length,0);
 assert.equal(desktop.creationProblem('a','alpha'), undefined);
 assert.match(desktop.creationProblem('a','beta'), /identity/i);
 assert.deepEqual(await desktop.create('a',input,'alpha'),ref('alpha','new'));
 assert.deepEqual(f.calls.find(([,cmd])=>cmd==='personal_create'),['a','personal_create',{...input,expectedHostId:'alpha'}]);
});

test('creation rejects a route rebound to another authenticated owner before completion',async()=>{
 const f=fixture();await f.collection.refresh();f.routes.a.supports=()=>true;const pending=defer();f.handlers['a:personal_create']=()=>pending.promise;
 const creating=f.collection.create('a',{workspaceVersion:4,name:'A',folder:'/work',profile:{},look:{},projects:[]});
 f.routes.a.host.connection.get=()=>({status:{kind:'connected',hostId:'different'}});pending.resolve(record('alpha','new'));
 await assert.rejects(creating,/identity changed/);assert.equal(f.collection.lane(ref('alpha','new')),null);
});

test('archive disappears only after the owning host confirms and restore retains the same durable identity',async()=>{
 const f=fixture();f.routes.a.supports=cap=>cap==='assistant_archive_v1';await f.collection.refresh();f.collection.select(ref('alpha'));const lane=f.collection.lane(ref('alpha'));assert.equal(typeof lane.archiveAssistant,'function');
 const pending=defer();f.handlers['a:personal_archive']=()=>pending.promise;const removing=lane.archiveAssistant(1);assert.equal(f.collection.snapshot().assistants.some(row=>row.ref.hostId==='alpha'&&row.ref.assistantId==='asst-1'),true);
 const archived={...record('alpha','asst-1',2),archivedAt:123,paused:true};pending.resolve({assistant:archived});await removing;
 assert.equal(f.collection.snapshot().assistants.some(row=>row.ref.hostId==='alpha'&&row.ref.assistantId==='asst-1'),false);assert.equal(f.collection.snapshot().archivedAssistants[0].archivedAt,123);assert.equal(f.collection.lane(ref('alpha')),null);assert.throws(()=>f.collection.select(ref('alpha')),/archiv|removed/i);await assert.rejects(lane.send('stale composer'),/archiv|removed/i);
 f.handlers['a:personal_archive']=args=>{assert.deepEqual(args,{assistantId:'asst-1',expectedRevision:2,archived:false});return {assistant:{...record('alpha','asst-1',3),paused:true}};};
 await f.collection.restoreAssistant(ref('alpha'),2);assert.equal(f.collection.snapshot().archivedAssistants.length,0);assert.equal(f.collection.lane(ref('alpha')).assistant.paused,true);assert.deepEqual(f.calls.find(([,cmd])=>cmd==='personal_archive'),['a','personal_archive',{assistantId:'asst-1',expectedRevision:1,archived:true}]);
});
test('phone archives distinguish read-only transfer copies from owners that can still be restored', async () => {
  const source = readFileSync(new URL('../src/phone/PhoneAssistantRoster.tsx', import.meta.url), 'utf8');
  const code = transform(source.replace(/^import .*;$/gm, '').replace(/^export /gm, ''), {
    transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'automatic', production: true,
  }).code;
  const Roster = new Function('require', 'useState', 'assistantIdentityKey', code + '\nreturn PhoneAssistantRoster;')(
    createRequire(import.meta.url), React.useState, assistantIdentityKey);
  for (const phase of ['frozen', 'released', 'active', 'restored']) {
    const f = fixture(), owner = ref('mac');
    const saved = { ...record('mac','asst-1',3), archivedAt:42, paused:true,
      ownerTransfer:{ phase, attempt:'move', peer:ref('alpha') } };
    f.lists.local = [saved];
    f.routes.local.supports = capability => capability === 'assistant_archive_v1';
    await f.collection.refresh();
    const { archivedAssistants } = f.collection.snapshot();
    const html = renderToStaticMarkup(React.createElement(Roster, { collection:{ roster:[], hosts:[], archivedAssistants }, hosts:[] }));
    if (phase === 'frozen' || phase === 'released') {
      assert.match(html, /mac\/asst-1.*Mac.*Read-only transfer copy/);
      assert.doesNotMatch(html, /<button/);
      assert.throws(() => f.collection.select(owner), /read-only transfer copy/i);
      await assert.rejects(f.collection.restoreAssistant(owner, 3), /read-only transfer copy/i);
      assert.equal(f.calls.some(([,cmd]) => cmd === 'personal_archive'), false);
    } else {
      assert.match(html, /<button[^>]*>Restore mac\/asst-1 on Mac<\/button>/);
      f.handlers['local:personal_archive'] = args => {
        assert.deepEqual(args, { assistantId:'asst-1', expectedRevision:3, archived:false });
        return { assistant:{ ...saved, revision:4, archivedAt:null } };
      };
      await f.collection.restoreAssistant(owner, 3);
      assert.equal(f.collection.lane(owner).assistant.paused, true);
    }
  }
});
test('archived assistants stay out of restored selection, notifications, machine bridges and active roster after restart',async()=>{
 const f=fixture();f.lists.local[0]={...f.lists.local[0],archivedAt:10,paused:true,machines:[{hostId:'mac',name:'Mac',folder:'/folder'}]};f.storage.value=JSON.stringify(ref('mac'));await f.collection.refresh();assert.deepEqual(f.collection.snapshot().selected,ref('alpha'));assert.equal(f.collection.snapshot().archivedAssistants.length,1);
 f.collection.openNotification({notification:{data:{hostId:'mac',assistantId:'asst-1'}}});assert.deepEqual(f.collection.snapshot().selected,ref('alpha'));await f.collection.bridge();assert.equal(f.calls.some(([route,cmd])=>route==='local'&&cmd==='personal_machine_claim'),false);
});

test('task lifecycle wire payload is minimal, revision bound and captured to its assistant',async()=>{
 const f=fixture();f.routes.a.supports=cap=>cap==='assistant_task_lifecycle_v1';await f.collection.refresh();const lane=f.collection.lane(ref('alpha'));
 f.collection.select(ref('beta'));
 await lane.taskLifecycle('delete',{source:'delegated',taskId:'task-1',revision:7,key:'delegated:task-1',title:'Display title',project:{cwd:'/irrelevant'}});
 const command=f.calls.find(([,cmd])=>cmd==='personal_task_lifecycle');
 assert.deepEqual(command,['a','personal_task_lifecycle',{assistantId:'asst-1',expectedRevision:1,action:'delete',task:{source:'delegated',taskId:'task-1',revision:7},expectedDeleted:undefined}]);
 assert.equal(f.collection.lane(ref('beta')).taskLifecycle,undefined);
});

test('a newer task tombstone snapshot updates at the same assistant revision without regressing settings',async()=>{
 const f=fixture();await f.collection.refresh();f.lists.a[0]={...record('alpha'),name:'old list value',purgedDelegatedTaskIds:['task-1'],taskLifecycleSnapshotRevision:4};await f.collection.refresh();
 const snapshot=f.collection.lane(ref('alpha')).assistant;
 assert.deepEqual(snapshot.purgedDelegatedTaskIds,['task-1']);assert.equal(snapshot.name,'alpha/asst-1');
 f.lists.a[0]={...record('alpha'),purgedDelegatedTaskIds:[],taskLifecycleSnapshotRevision:3};await f.collection.refresh();assert.deepEqual(f.collection.lane(ref('alpha')).assistant.purgedDelegatedTaskIds,['task-1']);
});

test('an archive response without persisted archivedAt cannot report successful removal',async()=>{
 const f=fixture();f.routes.a.supports=cap=>cap==='assistant_archive_v1';await f.collection.refresh();await assert.rejects(f.collection.lane(ref('alpha')).archiveAssistant(1),/confirm|archiv/i);assert.ok(f.collection.snapshot().assistants.some(row=>row.ref.hostId==='alpha'));
});

async function pairedChat(device, more={}) {
  const f = await pairedVoice(device);
  f.caps.add('alfred_chat_work_v1');
  f.caps.add('alfred_remote_projects_v1');
  const approval = { id:'pm-4', role:'system', kind:'approval', text:'Read invoice?', at:100, taskId:'pt-3', eventId:'pe-3' };
  const subject = {kind:'task',taskId:'pt-3'};
  f.lists.a[0] = { ...f.lists.a[0], revision:2, counters:{event:3,message:4}, messages:[approval],
    chatPrompt:{messageId:approval.id, text:approval.text, replaces:[]},
    chatReplyTarget:{kind:'decisions', decisions:[{subject, decisionId:'pd-2', paramsHash:'one', expectedOpenedAt:100}]},
    chatCancelTarget:{kind:'cancel', taskId:'pt-3', expectedUpdatedAt:100, expectedFromEvent:'pe-3'},
    ...more };
  f.handlers['a:personal_chat_reply_checked'] = () => ({assistant:structuredClone(f.lists.a[0])});
  f.handlers['a:personal_project_request'] = () => ({kind:'accepted'});
  await f.collection.refresh();
  const sends = () => f.calls.filter(([,cmd]) => /^personal_(send|chat_reply|project_request)/.test(cmd));
  return {...f, sends};
}

for (const device of ['phone', 'mac']) test(device + ' answers in the original conversation and never writes a control into the outbox', async () => {
  const f = await pairedChat(device);
  const lane = f.lane();
  f.collection.select(ref('beta'));
  assert.equal(lane.canAnswerWork, true);
  assert.deepEqual(lane.workQuestion, f.lists.a[0].chatPrompt);
  await lane.queueMessage('Yes, please!', undefined, [], 'phone:answer');
  await lane.send('no thank you');
  await lane.queueMessage('Cancel that');
  await lane.send('What needs my approval?');
  const requests = f.sends();
  assert.equal(requests.length,4);
  for (const [host,cmd,args] of requests) {
    assert.deepEqual([host,cmd,args.expectedHostId,args.assistantId,args.expectedAfterMessage,args.expectedAfterEvent],
      ['a','personal_chat_reply_checked','alpha','asst-1',4,3]);
  }
  assert.equal(requests[0][2].requestId, 'phone:answer');
  assert.equal(requests[0][2].text, 'Yes, please!');
  assert.deepEqual(requests.map(([, ,args]) => args.target),
    [lane.assistant.chatReplyTarget,lane.assistant.chatReplyTarget,lane.assistant.chatCancelTarget,{kind:'review'}]);
  assert.deepEqual(lane.delivery?.pending ?? [],[]);
  assert.equal(usesPairedAlfred('personal_chat_reply_checked'),true);
});

test('a cleared, ambiguous or out-of-view approval can be reviewed but never authorized', async () => {
  for (const patch of [{conversationFrom:100}, {messages:[]}, {chatReplyTarget:null,chatReviewNeeded:true},
    {tasks:[{id:'pt-3',deletedAt:112}]}, {messages:[{id:'pm-4',at:100,role:'system',kind:'approval',outside:'report'}]}]) {
    const f = await pairedChat('phone',patch);
    const lane = f.lane();
    assert.equal(lane.workQuestion,undefined);
    await lane.send('yes');
    assert.deepEqual(f.sends().map(([,cmd,args]) => [cmd,args.target]), [['personal_chat_reply_checked',{kind:'review'}]]);
  }
});

test('a checked reply never downgrades after disconnect, tier change, restart, stale view or uncertain outcome', async () => {
  for (const change of ['offline','tier','unsupported','identity','counter','unknown']) {
    const f=await pairedChat('phone');
    const lane=f.lane();
    if (change==='offline') f.offline.add('a');
    if (change==='tier') f.host.tier='chat';
    if (change==='unsupported') f.caps.delete('alfred_chat_work_v1');
    if (change==='identity') f.routes.a.host.connection.get=()=>({status:{kind:'connected', hostId:'beta'}});
    if (change==='counter') {
      f.lists.a[0]={...f.lists.a[0],revision:4,counters:{event:4,message:6}};
      await f.collection.refresh();
    }
    if (change==='unknown') f.handlers['a:personal_chat_reply_checked']=()=>{throw Error('lost reply')};
    await assert.rejects(lane.queueMessage('yes'),undefined,change);
    assert.deepEqual(f.sends().map(([,cmd])=>cmd), change==='unknown'?['personal_chat_reply_checked']:[], change);
    assert.deepEqual(f.lane()?.delivery?.pending ?? [],[]);
  }
});

test('plain replies bind only to a fresh host-authored worker question', async () => {
  for (const device of ['phone', 'mac']) {
    for (const text of ['yes', 'sure', 'yes, please!', 'do it', 'please do', 'okay', 'no thanks', 'cancel', 'cancel it', 'stop it']) {
      const state = {chatPrompt:null, chatReplyTarget:null, chatCancelTarget:null,
        messages:[{id:'pm-4',eventId:'pe-3',role:'assistant',kind:'chat',at:100,text:'Stop Maya in “West”?'}],
        events:[{id:'pe-3',state:'done',source:{kind:'human'}}],
        handoffControlConfirmations:[{eventId:'pe-3',action:'stop',natural:true,label:'Stop Maya in “West”?',binding:{assistantId:'asst-1'}}]};
      const f=await pairedChat(device,state);
      await f.lane().send(text);
      assert.equal(f.sends().length,1);
      assert.equal(f.sends()[0][1],'personal_chat_reply_checked');
      assert.deepEqual(f.sends()[0][2].target,{kind:'handoff',eventId:'pe-3'});
      const {chatWork}=await import('../src/alfred/chatWork.ts');
      for (const stale of [{events:[]}, {messages:[{...state.messages[0],text:'Stop Maya in “North”?'}]},
        {handoffControlConfirmations:[{...state.handoffControlConfirmations[0],natural:false}]}]) {
        assert.notEqual(chatWork({...state,...stale,id:'asst-1'},text)?.target?.kind,'handoff');
      }
    }
  }
});

function threadOffer(tool='room.addParticipant') {
  const label='Add Maya to “West”?';
  return {chatPrompt:null, chatReplyTarget:null, chatCancelTarget:null,
    messages:[{id:'pm-4',eventId:'pe-3',role:'assistant',kind:'chat',at:100,text:label}],
    events:[{id:'pe-3',state:'done',source:{kind:'human'}}],
    threadActionConfirmation:{label,eventId:'pe-3',binding:{assistantId:'asst-1',hostId:'alpha',taskId:'job',tool}}};
}

test('public thread confirmations use only the current checked chat on desktop and phone', async()=>{
  for (const device of ['phone','mac']) {
    for (const tool of ['room.addParticipant','room.removeParticipant','room.trash','room.restore']) {
      const f=await pairedChat(device,threadOffer(tool));
      assert.equal(f.lane().workQuestion?.text,'Add Maya to “West”?');
      const replies=['yes','yes, please!','do it','please do','Okay','no thanks','cancel','cancel it','cancel that'];
      for (const text of replies) await f.lane().queueMessage(text);
      assert.deepEqual(f.sends().map(([host,cmd,a])=>[host,cmd,a.assistantId,a.expectedHostId,a.expectedAfterEvent,a.expectedAfterMessage,a.target,a.text]),
        replies.map(text=>['a','personal_chat_reply_checked','asst-1','alpha',3,4,{kind:'handoff',eventId:'pe-3'},text]));
      assert.deepEqual(f.lane().delivery?.pending??[],[]);
      await assert.rejects(f.lane().send('stop this worker'),/Which worker|latest question/);
      assert.equal(f.sends().length,replies.length);
    }
  }
});

test('removing finished work requires a current reversible link and the exact latest question', async()=>{
  const {chatWork,workQuestion}=await import('../src/alfred/chatWork.ts');
  const state=threadOffer('delegated.removeFromAlfred');
  const offer=state.threadActionConfirmation;
  offer.binding.taskRevision=7;
  offer.label=state.messages[0].text='Remove the request for “Copper” in Original from Alfred?';
  state.messages.unshift({id:'pm-1',eventId:'pe-1',role:'human',kind:'chat',at:50,text:'Check the sample.'});
  const link={taskId:'job',sourceEventId:'pe-1',revision:7,status:'done',canRemove:true,canStop:false,deleted:false};
  state.delegatedWork=[link];
  for (const device of ['phone','mac']) {
    const f=await pairedChat(device,state);
    assert.equal(f.lane().workQuestion?.text,offer.label);
    for (const answer of ['yes','no','cancel it']) await f.lane().queueMessage(answer);
    assert.deepEqual(f.sends().map(([,cmd,a])=>[cmd,a.target,a.text]),['yes','no','cancel it'].map(answer=>
      ['personal_chat_reply_checked',{kind:'handoff',eventId:'pe-3'},answer]));
    assert.equal(f.calls.some(([,cmd])=>cmd==='personal_task_lifecycle'),false);
  }
  const live={...record('alpha'),...state};
  for (const change of [{conversationFrom:51},{delegatedWork:[]},{delegatedWork:[link,link]},
    ...[{revision:8},{deleted:true},{canRemove:false},{sourceEventId:'different'}].map(patch=>({delegatedWork:[{...link,...patch}]}))]) {
    const stale={...live,...change};
    assert.equal(workQuestion(stale),undefined);
    assert.equal(chatWork(stale,'yes')?.kind,'clarify');
  }
  assert.notEqual(chatWork(live,'ship it')?.target?.kind,'handoff');
});

test('thread permissions never accept another owner, an ambiguous, deleted or stale task, or a worker instruction',async()=>{
  const {chatWork, workQuestion}=await import('../src/alfred/chatWork.ts');
  const original={...record('alpha'),...threadOffer()};
  const offer=original.threadActionConfirmation;
  const last=original.messages[0];
  const worker={eventId:'pe-3',action:'stop',natural:true,label:last.text,binding:{assistantId:'asst-1',taskId:'job'}};
  const changedBinding=patch=>({threadActionConfirmation:{...offer,binding:{...offer.binding,...patch}}});
  for (const change of [{messages:[]},{events:[]},{conversationFrom:100},{archivedAt:101},
    {events:[{...original.events[0],state:'received'}]},{events:[{...original.events[0],source:{kind:'internal'}}]},
    ...[{legacy:{}},{text:'Changed?'},{eventId:'later'},{role:'human'},{kind:'result'},{card:{}},{outside:'report'}].map(patch=>({messages:[{...last,...patch}]})),
    ...[{assistantId:'other'},{hostId:'another'},{taskId:''},{tool:'room.delete'}].map(changedBinding),
    {handoffControlConfirmations:[worker]}, {deletedDelegatedTasks:[{id:'job',resultData:{deletedAtMs:101}}]},
    {delegatedWork:[{taskId:'job',deleted:true}]},{purgedDelegatedTaskIds:['job']}]) {
    const stale={...original,...change};
    assert.equal(workQuestion(stale),undefined);
    for(const text of ['yes','cancel','stop this worker']) assert.notEqual(chatWork(stale,text)?.target?.kind,'handoff');
  }
  const stop={...original,threadActionConfirmation:undefined,handoffControlConfirmations:[worker]};
  for (const state of [
    {...original, handoffControlConfirmations:[{...worker,eventId:'previous'}]},
    {...stop,threadActionConfirmation:{...offer,eventId:'previous'}},
  ]) assert.deepEqual(chatWork(state,'yes')?.target,{kind:'handoff',eventId:'pe-3'});
  const conflicting={...original,handoffControlConfirmations:[worker],chatCancelTarget:{kind:'cancel',taskId:'other'}};
  assert.equal(chatWork(conflicting,'cancel')?.kind,'clarify');
  for(const text of ['start','start it','go','ship it','okay?','“yes”','yes and then remove Kim']) {
    for(const row of [original,stop]) assert.notEqual(chatWork(row,text)?.target?.kind,'handoff');
  }
  for(const text of ['stop','stop this worker','continue this worker','continue','keep going']) {
    assert.notEqual(chatWork(original,text)?.target?.kind,'handoff');
  }
});

test('a drafted thread answer cannot survive a replacement prompt or an unseen question',async()=>{
  const {draftTurn,editDraft,draftProblem}=await import('../src/alfred/draftTurn.ts');
  const f=await pairedChat('phone',threadOffer());
  const lane=f.lane(), turn=draftTurn(lane,true);
  for(const text of ['okay','please do','cancel it']) {
    const draft=editDraft(null,turn,'',text,undefined,1);
    assert.equal(draftProblem(draft,turn,text,1,text),undefined);
    assert.match(draftProblem(draft,draftTurn(lane,false),text,1,text),/latest question/);
    for (const action of [threadOffer('room.trash').threadActionConfirmation,undefined]) {
      const next={...lane,assistant:{...lane.assistant,threadActionConfirmation:action}};
      assert.match(draftProblem(draft,draftTurn(next,true),text,1,text),/retype/);
    }
  }
});

test('an explicit worker command binds to the visible question and shows worker text only in the conversation', async () => {
  const {retainedConversationMessages}=await import('../src/assistantConversation.ts');
  const text = 'Keep Maya going? To confirm, say “continue this worker”.';
  const state = {chatPrompt:null, chatReplyTarget:null, chatCancelTarget:null,
    messages:[{id:'pm-4',eventId:'pe-3',role:'assistant',kind:'chat',at:100,text}],
    events:[{id:'pe-3',state:'done',source:{kind:'human'}}],
    handoffControlConfirmations:[{eventId:'pe-3',action:'continue',binding:{assistantId:'asst-1',questionId:'q'},
      questionText:'Use [this](https://example.invalid) as the label?'}]};
  const f = await pairedChat('phone',state);
  const lane = f.lane();
  const rows = retainedConversationMessages(lane.assistant,0,[],true,lane);
  assert.equal(rows.length,1);
  assert.equal(rows[0].kind,'approval');
  assert.equal(rows[0].text,'The worker asks “Use [this](https://example.invalid) as the label?”\n\n' + text);
  assert.equal(lane.assistant.messages.at(-1).text,text);
  await lane.send('continue this worker');
  assert.deepEqual(f.sends()[0][2].target,{kind:'handoff',eventId:'pe-3'});
  for(const changed of [{conversationFrom:100}, {events:[]}, {messages:[{...state.messages[0],outside:'report'}]},
      {handoffControlConfirmations:[{...state.handoffControlConfirmations[0],binding:{assistantId:'another'}}]}]) {
    const g=await pairedChat('mac',{...state,...changed});
    await assert.rejects(g.lane().send('continue this worker'), /Which worker/);
    assert.equal(g.sends().length,0);
  }
});

test('a worker confirmation only reaches the exact draft whose question was visible', async () => {
  const target = {kind:'draft', draftId:'draft-1', expectedRevision:3};
  const question = {id:'pm-4', eventId:'pe-3', at:100, role:'assistant', kind:'chat', text:'Ask Maya to check the quote?'};
  const prompt = {messageId:question.id, text:question.text, replaces:[]};
  const state = {messages:[question], chatPrompt:prompt, chatReplyTarget:target, chatCancelTarget:target};
  for (const device of ['phone','mac']) {
    const f = await pairedChat(device,state);
    assert.deepEqual(f.lane().workQuestion, prompt);
    for (const text of ['please do','go ahead','yes, please','No, thanks','stop here','never mind','👍']) {
      await f.lane().queueMessage(text);
      const [id,cmd,args] = f.sends().at(-1);
      assert.deepEqual([id,cmd,args.target,args.text], ['a','personal_chat_reply_checked',target,text]);
    }
    assert.deepEqual(f.lane().delivery?.pending ?? [],[]);
    await f.lane().send('go ahead?');
    assert.equal(f.sends().at(-1)[1], 'personal_send_checked');
  }
  for (const changed of [{conversationFrom:100},{messages:[{...question,outside:'report'}]},
    {messages:[{...question,text:'different'}]},{messages:[question,{...question,id:'pm-5'}]},{chatReplyTarget:null}]) {
    const f=await pairedChat('phone',{...state,...changed});
    await assert.rejects(f.lane().queueMessage('go'), /latest question/);
    assert.equal(f.sends().length,0);
    assert.deepEqual(f.lane().delivery?.pending ?? [],[]);
    if ('chatReplyTarget' in changed) {
      await f.lane().send('cancel');
      assert.deepEqual(f.sends().at(-1)[2].target, target);
    }
  }
});

test('status questions on an older host stay ordinary for every contraction', async () => {
  const f=await pairedVoice('phone');
  for (const text of ["What's running?", "What’s running", "What is running?", "What needs approval?"]) {
    await f.lane().send(text);
    assert.equal(f.calls.filter(([,cmd])=>cmd==='personal_send_checked').at(-1)[2].text,text);
  }
});

test('a failed numbered watch answer can retry only until the conversation changes', async () => {
  const messages = [1,2].map(i=>({id:'m'+i,role:'assistant',kind:'chat',at:100+i,outside:'report',text:'Ask Maya for an update?'}));
  const responsibilities = messages.map(m=>({state:'watching',decision:{messageId:m.id,workerName:'Maya',status:'pending'}}));
  const f=await pairedChat('phone',{messages,responsibilities,chatReplyTarget:null,chatCancelTarget:null,chatPrompt:null});
  f.handlers['a:personal_send_checked']=()=>{ throw new Error('No response') };
  await assert.rejects(f.lane().send('Wait'), /Which watch/);
  await assert.rejects(f.lane().send('Wait on watch 2'), /No response/);
  f.handlers['a:personal_send_checked']=()=>({assistant:structuredClone(f.lists.a[0])});
  await f.lane().send('Wait on watch 2');
  assert.deepEqual(f.sends().map(([, ,args])=>[args.requestId,args.text]), Array(2).fill(['watch-decision:m2','Wait']));
  await assert.rejects(f.lane().send('Wait on watch 2'), /Which watch/);
});

test('personal questions and mentions of yes stay ordinary messages',async()=>{
  const f=await pairedChat('phone');
  for(const text of ['Yes?', 'yes!!', 'Did you mean yes?', 'yes but wait', '> yes', 'Do not cancel that']) await f.lane().send(text);
  assert.deepEqual(f.sends().map(([,cmd])=>cmd),Array(6).fill('personal_send_checked'));
});

test('a linked project request is one checked human turn on the paired owner',async()=>{
  const grant={id:'0123abcd-2222-3333',computerId:'computer',computer:'Mac',project:'Quartz QA',worker:'Maya',isolated:false};
  const f=await pairedChat('mac',{remoteProjects:{grants:[grant],jobs:[]},chatReplyTarget:null,chatPrompt:null,messages:[]});
  const text='Ask Quartz QA to check the label.';
  const lane=f.lane();
  await lane.queueMessage(text,undefined,undefined,'mac:project');
  assert.deepEqual(f.sends(),[['a','personal_project_request',{assistantId:'asst-1',expectedHostId:'alpha',grantId:grant.id,
    request:{kind:'chat',requestId:'mac:project',text,expectedAfterEvent:3,expectedAfterMessage:4,action:{kind:'queue',mode:'readOnly'}}}]]);
  f.caps.delete('alfred_remote_projects_v1');
  await assert.rejects(lane.send(text));
  assert.equal(f.sends().length,1);
});

for (const device of ['mac','phone']) test(device + ' controls the linked work from chat only on the original current full pairing', async () => {
  const running = {taskId:'t',sourceEventId:'pe-2',revision:5,executionThreadId:'thread',status:'running',canStop:true,canRemove:false,deleted:false};
  const f = await pairedChat(device, {taskLifecycleSnapshotRevision:5,delegatedWork:[running]});
  const lane = () => f.collection.lane(ref('alpha'));
  const features = ['assistant_conversation_handoff_v1','assistant_task_lifecycle_v1','alfred_worker_threads_v1'];
  features.forEach(cap=>f.caps.add(cap));
  const initial = lane();
  assert.equal(typeof initial.manageChatWork,'function');
  for (const feature of features) {
    f.caps.delete(feature);
    assert.equal(lane().manageChatWork,undefined);
    await assert.rejects(initial.manageChatWork('stop',running),/refresh|reconnect/i);
    f.caps.add(feature);
  }
  for (const tier of ['chat','read_only']) {
    f.host.tier=tier;
    assert.equal(lane().manageChatWork,undefined);
    await assert.rejects(initial.manageChatWork('stop',running),/refresh|reconnect/i);
  }
  f.host.tier='full';
  for (const action of ['delete','restore']) await assert.rejects(initial.manageChatWork(action,running));
  for (const changed of [{sourceEventId:'other'}, {taskId:'other'}, {revision:2}, {executionThreadId:'elsewhere'}])
    await assert.rejects(initial.manageChatWork('stop',{...running,...changed}));
  const calls = () => f.calls.filter(([,cmd])=>['personal_task_lifecycle','personal_handoff_control'].includes(cmd));
  assert.deepEqual(calls(),[]);
  const settled = {...running,status:'cancelled',canStop:false,canRemove:true,revision:6};
  const common = {assistantId:'asst-1',expectedHostId:'alpha',expectedRevision:2};
  f.handlers['a:personal_handoff_control']=args=>{
    assert.ok(args.requestId);
    assert.deepEqual(args,{...common,requestId:args.requestId,taskId:'t',expectedTaskRevision:5,action:'stop'});
    f.lists.a[0] = {...f.lists.a[0],taskLifecycleSnapshotRevision:6,delegatedWork:[settled]};
    return {taskId:'t',controlRevision:1,outcome:'stopped'};
  };
  await initial.manageChatWork('stop',running);
  await assert.rejects(initial.manageChatWork('stop',running));
  assert.deepEqual(lane().assistant.delegatedWork,[settled]);
  f.handlers['a:personal_task_lifecycle']=args=>{
    const state = f.lists.a[0], work=state.delegatedWork[0];
    assert.deepEqual(args,{...common,expectedRevision:state.revision,action:work.deleted?'restore':'delete',task:{source:'delegated',taskId:'t',revision:work.revision}});
    const replacement = {...work,revision:work.revision+1,deleted:!work.deleted,canRemove:work.deleted};
    f.lists.a[0] = {...state,revision:state.revision+1,taskLifecycleSnapshotRevision:replacement.revision,delegatedWork:[replacement]};
    return {assistant:structuredClone(f.lists.a[0])};
  };
  await lane().manageChatWork('delete',settled);
  const deleted=lane().assistant.delegatedWork[0];
  assert.equal(deleted.deleted,true);
  await lane().manageChatWork('restore',deleted);
  assert.equal(lane().assistant.delegatedWork[0].deleted,false);
  assert.equal(calls().length,3);
  assert.deepEqual(f.sends(),[]);
});

test('an overtaken equal-revision poll cannot restore Stop after the current list removed it',async()=>{
  const running={taskId:'t',sourceEventId:'pe-2',revision:5,status:'running',canStop:true,canRemove:false,deleted:false};
  const f=await pairedChat('phone',{taskLifecycleSnapshotRevision:7,delegatedWork:[running]});
  for(const cap of ['assistant_conversation_handoff_v1','assistant_task_lifecycle_v1','alfred_worker_threads_v1']) f.caps.add(cap);
  const old=f.lane(), stale=structuredClone(f.lists.a), held=defer();
  f.calls.length=0;
  f.handlers['a:personal_list']=()=>held.promise;
  const late=f.collection.refresh();
  delete f.handlers['a:personal_list'];
  f.lists.a[0]={...f.lists.a[0],delegatedWork:[]};
  await f.collection.refresh();
  held.resolve(stale);
  await late;
  assert.deepEqual(f.lane().assistant.delegatedWork,[]);
  await assert.rejects(old.manageChatWork('stop',running),/refresh/i);
  assert.deepEqual(f.calls.filter(([host])=>host==='a').map(([,cmd])=>cmd),['personal_list','personal_list']);
});

for(const slow of ['personal_list','personal_react']) test('a late '+slow+' cannot override a newer live removal decision at equal revisions',async()=>{
  const work={taskId:'t',sourceEventId:'pe-2',revision:5,status:'done',canStop:false,canRemove:false,deleted:false};
  const f=await pairedChat('phone',{taskLifecycleSnapshotRevision:7,delegatedWork:[work],
    messages:[{id:'pm-4',role:'assistant',kind:'chat',text:'Done',at:100,reactions:['👍']}]});
  const react=()=>f.lane().react('pm-4','👍',true);
  const held=defer(), stale=structuredClone(f.lists.a);
  f.calls.length=0;
  f.handlers['a:'+slow]=()=>held.promise;
  const late=slow==='personal_list'?f.collection.refresh():react();
  f.lists.a[0]={...f.lists.a[0],delegatedWork:[{...work,canRemove:true}]};
  if(slow==='personal_list'){
    f.handlers['a:personal_react']=()=>({assistant:structuredClone(f.lists.a[0])});
    await react();
  } else await f.collection.refresh();
  assert.equal(f.lane().assistant.delegatedWork[0].canRemove,true);
  held.resolve(slow==='personal_list'?stale:{assistant:stale[0]});
  await late;
  assert.equal(f.lane().assistant.delegatedWork[0].canRemove,true);
  assert.deepEqual(f.calls.filter(([host])=>host==='a').map(([,cmd])=>cmd).sort(),['personal_list','personal_react']);
});

test('a delayed machine link and independent task snapshot keep the newest settings and ledger separately',async()=>{
  const f=fixture(), held=defer(), started=defer();
  const work={taskId:'t',sourceEventId:'pe-2',revision:5,status:'running',canStop:true,canRemove:false,deleted:false};
  f.lists.a[0]={...f.lists.a[0],taskLifecycleSnapshotRevision:7,delegatedWork:[work]};
  await f.collection.refresh();
  const read=()=>f.collection.lane(ref('alpha')).assistant;
  f.handlers['local:personal_machine_allow']=()=>({hostId:'mac',folder:'/folder'});
  f.handlers['a:personal_machine_link']=()=>{started.resolve();return held.promise;};
  const linked={...f.lists.a[0],revision:2,machines:[{hostId:'mac',folder:'/folder'}]};
  const pending=f.collection.lane(ref('alpha')).linkThisMac('/folder');
  await started.promise;
  const done={...work,status:'done',revision:6,canStop:false,canRemove:true};
  f.lists.a[0]={...f.lists.a[0],taskLifecycleSnapshotRevision:8,delegatedWork:[done]};
  await f.collection.refresh();
  held.resolve({assistant:linked});
  await pending;
  assert.deepEqual(read().machines,linked.machines);
  assert.deepEqual(read().delegatedWork,[done]);
  const deleted={...done,revision:7,canRemove:false,deleted:true};
  f.lists.a[0]={...f.lists.a[0],taskLifecycleSnapshotRevision:9,delegatedWork:[deleted]};
  await f.collection.refresh();
  assert.deepEqual(read().delegatedWork,[deleted]);
  assert.equal(read().taskLifecycleSnapshotRevision,9);
  assert.deepEqual(read().machines,linked.machines);
});

test('equal ledger revision can update live Stop status without replacing saved settings or reviving stale work',async()=>{
  const work = {taskId:'t',sourceEventId:'pe-2',revision:5,status:'running',canStop:true,canRemove:false,deleted:false};
  const f = await pairedChat('phone',{taskLifecycleSnapshotRevision:7,delegatedWork:[work]});
  const read=()=>f.collection.lane(ref('alpha')).assistant;
  const name=read().name;
  f.lists.a[0]={...f.lists.a[0],name:'older settings',delegatedWork:[{...work,canStop:false}]};
  await f.collection.refresh();
  assert.equal(read().delegatedWork[0].canStop,false);
  assert.equal(read().name,name);
  f.lists.a[0]={...f.lists.a[0],taskLifecycleSnapshotRevision:6,revision:3,delegatedWork:[work]};
  await f.collection.refresh();
  assert.equal(read().delegatedWork[0].canStop,false);
});

async function pairedVoice(device) {
  const f = fixture();
  const host = f.options.hosts[1];
  Object.assign(host, { transport:'paired', tier:'full', daemonHostId: device === 'phone' ? undefined : 'alpha' });
  Object.assign(f.options, { device, bridge:device !== 'phone' });
  const caps = new Set(['assistant_voice_v1','alfred_delivery_v1','alfred_reply_stop_v1','alfred_home_v1']);
  f.routes.a.supports = name => caps.has(name);
  const assistant = f.lists.a[0];
  Object.assign(assistant,{ counters:{event:2,message:0}, events:[] });
  f.handlers['a:personal_send_checked'] = args => {
    const eventId = 'pe-' + ++assistant.counters.event;
    assistant.revision++;
    assistant.events.push({id:eventId,requestId:args.requestId,source:{kind:'human',text:args.text},state:'processing'});
    return {assistant:structuredClone(assistant),eventId};
  };
  f.handlers['a:personal_reply_cancel'] = () => ({assistant:structuredClone(assistant)});
  await f.collection.refresh();
  return {...f, host, caps, lane:() => f.collection.lane(ref('alpha'))};
}

for (const device of ['mac','phone']) test(device + ' keeps voice, typed stops and watch responses on the original paired owner', async () => {
  const f = await pairedVoice(device);
  const lane = f.lane();
  const scope = {hostId:'alpha', roomId:'assistant:asst-1', participantId:'asst-1'};
  const bridge = createPersonalVoiceBridge({scope, send:lane.sendRequest, stop:lane.cancelReply,
    read:async()=>f.lane().assistant, schedule:()=>()=>{}});
  const turn = {scope,requestId:'turn',text:'How much?'};
  const sending = bridge.submit(turn);
  const stopping = bridge.cancel(turn.requestId);
  f.collection.select(ref('beta'));
  await Promise.all([sending, stopping]);
  bridge.dispose();
  await f.lane().send('A typed follow-up');
  await f.lane().cancelReply('pe-4');
  await f.lane().answerResponsibility('message-7','Keep watching');
  const writes = f.calls.filter(([,cmd]) => cmd !== 'personal_list');
  assert.deepEqual(writes.map(([route,cmd,args])=>[route,cmd,args.assistantId,args.expectedHostId]),
    ['personal_send_checked','personal_reply_cancel','personal_send_checked','personal_reply_cancel','personal_send_checked']
      .map(cmd=>['a',cmd,'asst-1','alpha']));
  const [voice, stop, typed, typedStop, watch] = writes.map(([, ,args])=>args);
  assert.deepEqual([voice.afterEvent,voice.requestId,stop.eventId,stop.expectedRequestId], [2,'voice:turn','pe-3','voice:turn']);
  assert.deepEqual([typedStop.eventId,typedStop.expectedRequestId], ['pe-4',typed.requestId]);
  assert.deepEqual([watch.requestId,watch.afterEvent], ['watch-decision:message-7',4]);
  assert.equal(f.lane().delivery.pending.length,0);
});

test('paired voice and stop refuse changed routes and never downgrade to unverified commands', async () => {
  const f = await pairedVoice('mac');
  const retained = f.lane();
  await retained.sendRequest('First', 'voice:first');
  const before = f.calls.length;
  await assert.rejects(f.lane().cancelReply('pe-3','voice:other'), /reply|message/i);
  for (const tier of ['chat','read_only']) {
    f.host.tier = tier;
    assert.equal(f.lane().cancelReply,undefined);
    await assert.rejects(retained.sendRequest('Again','voice:second'));
    await assert.rejects(retained.cancelReply('pe-3'));
  }
  f.host.tier = 'full';
  f.caps.delete('alfred_reply_stop_v1');
  assert.equal(f.lane().sendRequest,undefined);
  assert.match(f.lane().shared.replyProblem,/update/i);
  await assert.rejects(retained.cancelReply('pe-3'));
  f.caps.add('alfred_reply_stop_v1');
  f.host.daemonHostId = 'beta';
  await assert.rejects(retained.sendRequest('Again','voice:second'));
  await assert.rejects(retained.cancelReply('pe-3'));
  assert.equal(f.calls.length,before);
});

test('the pre-delivery phone uses its full-access legacy voice route until the host upgrades', async () => {
  const f = await pairedVoice('phone');
  f.caps.delete('alfred_reply_stop_v1');
  f.caps.delete('alfred_delivery_v1');
  await f.collection.refresh();
  f.handlers['a:personal_send'] = () => ({assistant:f.lists.a[0],eventId:'pe-1'});
  const lane = f.lane();
  await lane.sendRequest('Question','voice:turn');
  await lane.cancelReply('pe-1');
  assert.deepEqual(f.calls.slice(-2).map(([,cmd])=>cmd),['personal_send','personal_reply_cancel']);
  assert.equal(f.calls.at(-1)[2].expectedRequestId,undefined);
  f.caps.add('alfred_delivery_v1');
  await assert.rejects(lane.cancelReply('pe-1'),/refresh/i);
  await assert.rejects(lane.sendRequest('Again','voice:again'),/refresh/i);
});

test('typed and voice sends capture current view on their own host before awaiting a reply',async()=>{
 const f=fixture();f.routes.a.supports=()=>true;
 let focused='thread-a';const followed=['thread-z'];f.options.viewContext=(routeHostId)=>({hostId:routeHostId==='a'?'alpha':'mac',focusedThreadId:focused,openThreadIds:[focused],followedThreadIds:followed});
 await f.collection.refresh();const lane=f.collection.lane(ref('alpha'));
 const held=defer();f.handlers['a:personal_send']=async()=>{await held.promise;return {assistant:record('alpha','asst-1',2),eventId:'event-1'};};
 const pending=lane.sendRequest('Ask Jigga to fix this','voice-request');focused='thread-b';followed.push('thread-late');held.resolve();await pending;
 const sent=f.calls.find(([,cmd])=>cmd==='personal_send');assert.deepEqual(sent[2].viewContext,{hostId:'alpha',focusedThreadId:'thread-a',openThreadIds:['thread-a'],followedThreadIds:['thread-z']});
 await lane.send('What changed?');assert.deepEqual(f.calls.filter(([,cmd])=>cmd==='personal_send').at(-1)[2].viewContext,{hostId:'alpha',focusedThreadId:'thread-b',openThreadIds:['thread-b'],followedThreadIds:['thread-z','thread-late']});
});

test('pane context is omitted for old hosts and mismatched machine identities',async()=>{
 const f=fixture();f.options.viewContext=()=>({hostId:'beta',focusedThreadId:'secret',openThreadIds:['secret']});await f.collection.refresh();
 await f.collection.lane(ref('alpha')).send('Here');assert.equal(f.calls.at(-1)[2].viewContext,undefined);
 f.routes.a.supports=()=>true;await f.collection.lane(ref('alpha')).send('Here');assert.equal(f.calls.at(-1)[2].viewContext,undefined);
});

test('current-thread label is local display data and must match a permitted project and current view',async()=>{
 const f=fixture();f.routes.a.supports=()=>true;
 f.lists.a[0].projects=[{project:{hostId:'alpha',workspaceId:'w',cwd:'/repo'},tools:'full'}];
 f.options.viewContext=()=>({hostId:'alpha',focusedThreadId:'t',openThreadIds:['t']});
 f.options.currentThread=()=>({id:'t',title:'Visible work',project:{hostId:'alpha',cwd:'/repo'}});
 await f.collection.refresh();assert.equal(f.collection.lane(ref('alpha')).currentThread?.title,'Visible work');
 await f.collection.lane(ref('alpha')).send('this');assert.equal(f.calls.at(-1)[2].viewContext.title,undefined);
 f.options.currentThread=()=>({id:'t',title:'Other project',project:{hostId:'alpha',cwd:'/private'}});
 assert.equal(f.collection.lane(ref('alpha')).currentThread,undefined);
});

test('Always approval reads exact host-derived choices and submits one atomic current-revision command',async()=>{
 const f=fixture();f.routes.local.supports=cap=>cap==='assistant_approval_grants_v1';
 const options={decisionId:'pd',paramsHash:'exact',permissionRevision:4,capability:'threadDelete',label:'Permanently delete threads',scopes:[{scope:{kind:'thread',host:'mac',cwd:'/p',thread:'t'},label:'This thread'}]};
 f.handlers['local:personal_approval_options']=()=>options;
 await f.collection.refresh();const lane=f.collection.lane(ref('mac'));const current=await lane.approvalOptions('pd','exact');
 await lane.decideAlways(current,current.scopes[0].scope);
 const grants=f.calls.filter(([,cmd])=>cmd==='personal_decide_always');assert.equal(grants.length,1);
 assert.deepEqual({...grants[0][2],requestId:'normalized'}, {assistantId:'asst-1',requestId:'normalized',decisionId:'pd',paramsHash:'exact',expectedRevision:4,capability:'threadDelete',scope:options.scopes[0].scope});
 assert.equal(f.calls.some(([,cmd])=>cmd==='personal_permission_set'||cmd==='personal_decide'),false,'never split grant and old-hash approval into two calls');
 const old=fixture();await old.collection.refresh();assert.equal(old.collection.lane(ref('mac')).decideAlways,undefined);
});

test('handoff commands require capability and retain the authenticated assistant route', async () => {
 const f=fixture(); await f.collection.refresh();
 assert.equal(f.collection.lane(ref('alpha')).handoffControl,undefined);
 f.routes.a.supports=cap=>cap==='assistant_conversation_handoff_v1';
 f.handlers['a:personal_handoff_control']=args=>({taskId:args.taskId,controlRevision:3,runId:'run-1',outcome:'stopped'});
 const lane=f.collection.lane(ref('alpha')); f.collection.select(ref('beta'));
 const receipt=await lane.handoffControl({taskId:'task-a',expectedTaskRevision:4,action:'stop'});
 assert.equal(receipt.outcome,'stopped');
 const call=f.calls.find(([,cmd])=>cmd==='personal_handoff_control');
 assert.equal(call[0],'a');assert.equal(call[2].assistantId,'asst-1');assert.equal(call[2].expectedTaskRevision,4);
 assert.equal(f.collection.snapshot().selected.hostId,'beta');
});

test('Alfred sends design source only when attached to the message on the owning machine', async () => {
  const { publishDesignContext, captureDesignContext } = await import('../src/designContext.ts');
  const f = fixture();
  for (const route of Object.values(f.routes)) route.supports = () => true;
  await f.collection.refresh();
  const page = 'study/canvas.json';
  const design = { host: 'local', cwd: '/worktree', designPath: page, pageId: 'home', artboardId: 'phone',
    selection: { selector: '#save' }, dirty: true, files: { [page]: '{}', 'study/phone.html': '<button id="save">first</button>' } };
  const clear = publishDesignContext(design);
  try {
    const lane = f.collection.lane(ref('mac'));
    await lane.send('hello');
    assert.equal(f.calls.at(-1)[2].viewContext?.design, undefined);
    const attached = captureDesignContext(lane.designRoute, lane.ref.hostId);
    design.files['study/phone.html'] = 'edited later';
    await lane.send('Delegate a build from this', attached);
    const sent = f.calls.at(-1)[2];
    assert.equal(sent.viewContext.design.explicitlyAttached, true);
    await assert.rejects(f.collection.lane(ref('beta')).send('Wrong machine', attached), /another machine/);
    assert.equal(sent.text, 'Delegate a build from this');
    assert.equal(sent.viewContext.design.host, 'mac');
    assert.equal(sent.viewContext.design.files['study/phone.html'], '<button id="save">first</button>');
    assert.equal(sent.viewContext.design.selection.selector, '#save');
    await f.collection.lane(ref('beta')).send('Other machine');
    assert.equal(f.calls.at(-1)[2].viewContext?.design, undefined);
  } finally { clear(); }
  await f.collection.lane(ref('mac')).send('Design closed');
  assert.equal(f.calls.at(-1)[2].viewContext?.design, undefined);
});

test('oversized design pins exact UTF-8 bytes outside the human message', async () => {
  const { stageDesignContext } = await import('../src/designContext.ts');
  const source = '☀'.repeat(40_000);
  const original = {host:'mac',cwd:'/w',designPath:'canvas.json',pageId:'home',artboardId:'mobile',selection:null,dirty:true,
    files:{'canvas.json':'{}','phone.html':source}};
  const saved = new Map();
  const result = await stageDesignContext(original, async (name, bytes) => {
    saved.set(name, new TextDecoder().decode(bytes));
    return 'C:\\Deck\\attachments\\' + name;
  });
  assert.equal(saved.get(result.attachments['phone.html'].name), source);
  assert.match(result.attachments['phone.html'].sha256, /^[a-f0-9]{64}$/);
  assert.equal(result.files['phone.html'], '');
  assert.equal(original.files['phone.html'], source);
});

test('pull request cards and Ship it reach only a service that supports them, addressed to the lane’s assistant',async()=>{
 const old=fixture();await old.collection.refresh();old.collection.select(ref('alpha'));const plain=old.collection.lane(ref('alpha'));
 assert.equal(plain.shipOffers,undefined);assert.equal(plain.ship,undefined);assert.equal(plain.cancelShip,undefined);
 const f=fixture();f.routes.a.supports=cap=>cap==='assistant_ship_v1';await f.collection.refresh();f.collection.select(ref('alpha'));const lane=f.collection.lane(ref('alpha'));
 const sent=[];const head='a'.repeat(40);const expected={repo:'example/deck',branch:'fix/alert',root:'/repo',generation:1,head};
 f.handlers['a:personal_ship_offers']=args=>{sent.push(['offers',args]);return {offers:[{pr:84,messageId:'pm-1',state:'ready'}]};};
 f.handlers['a:personal_ship']=args=>{sent.push(['ship',args]);return {message:'Deck is merging PR #84.'};};
 f.handlers['a:room_thread_git_action']=args=>{sent.push(['cancel',args]);return {message:'Confirming cancellation with GitHub…'};};
 assert.deepEqual((await lane.shipOffers()).offers.map(offer=>offer.pr),[84]);
 assert.equal((await lane.ship(84,head,expected.repo)).message,'Deck is merging PR #84.');
 assert.equal((await lane.cancelShip('r',expected)).message,'Confirming cancellation with GitHub…');
 assert.deepEqual(sent,[['offers',{assistantId:'asst-1'}],['ship',{assistantId:'asst-1',pr:84,head,repo:expected.repo}],['cancel',{id:'r',action:{kind:'cancel_merge',expected}}]]);
});

test('unchanged assistant polls stay quiet while revisions and connection changes reach subscribers', async () => {
 const f=fixture();
 let updates=0;
 f.collection.subscribe(()=>updates++);
 await f.collection.refresh();
 await f.collection.refresh();
 assert.equal(updates,1);
 f.lists.local=[record('mac','asst-1',2)];
 await f.collection.refresh();
 assert.equal(updates,2);
 f.offline.add('a');
 await f.collection.refresh();
 assert.equal(updates,3);
 f.offline.clear();
 await f.collection.refresh();
 assert.equal(updates,4);
});

test('worker health requires the host capability and the same authenticated owner through the response', async () => {
 const f = fixture();
 f.routes.a.supports = name => name === 'alfred_worker_health_v1';
 await f.collection.refresh();
 const lane = f.collection.lane(ref('alpha','asst-2'));
 assert.equal(f.collection.lane(ref('beta')).workerHealth, undefined);
 const ready = {worker:'ready', provider:'unverified', lastTickAt:1234, blockedReason:null};
 f.handlers['a:personal_worker_health'] = () => ready;
 assert.deepEqual(await lane.workerHealth(), ready);
 assert.deepEqual(f.calls.at(-1), ['a','personal_worker_health',{assistantId:'asst-2'}]);
 const held = defer();
 f.handlers['a:personal_worker_health'] = () => held.promise;
 const response = lane.workerHealth();
 f.routes.a = {...f.routes.a};
 held.resolve(ready);
 await assert.rejects(response, /offline|identity/i);
 await f.collection.refresh();
 const reconnected = f.collection.lane(ref('alpha','asst-2'));
 assert.deepEqual(await reconnected.workerHealth(), ready);
 f.offline.add('a');
 await assert.rejects(reconnected.workerHealth(), /offline/i);
});

test('a moved owner waits for reciprocal online identity and never adopts an old draft or stale queued send', async () => {
  const f = fixture();
  const original = ref('mac');
  const next = ref('alpha', 'alfred-transfer1');
  await f.collection.refresh();
  f.collection.select(original);
  const old = f.collection.lane(original);
  f.lists.local = [{ ...record('mac', 'asst-1', 2), archivedAt: 100, ownerTransfer: { phase: 'frozen', attempt: 'transfer1', peer: next } }];
  await f.collection.refresh();
  assert.equal(f.collection.snapshot().selected, null);
  assert.equal(f.collection.snapshot().archivedAssistants[0].transferLocked, true);
  assert.match(f.collection.pendingLane().problem, /read-only/);
  await assert.rejects(f.collection.pendingLane().send("stay local"));
  await assert.rejects(old.send('offline'));
  assert.equal(f.calls.filter(([, cmd]) => cmd === 'personal_send').length, 0);
  const placed = (attempt, revision) => ({ ...record('alpha', next.assistantId, revision), ownerTransfer: { phase: 'active', attempt, peer: original } });
  f.lists.a = [placed('wrong', 1)];
  await f.collection.refresh();
  assert.equal(f.collection.snapshot().selected, null);
  f.lists.a = [placed('transfer1', 2)];
  f.offline.add('local');
  await f.collection.refresh();
  assert.equal(f.collection.snapshot().selected, null);
  f.offline.clear();
  await f.collection.refresh();
  assert.deepEqual(f.collection.snapshot().selected, next);
  const moved = f.collection.lane(next);
  assert.notEqual(moved.draftKey, old.draftKey);
  assert.equal(moved.previousDraftKey, old.draftKey);
  assert.equal(f.calls.filter(([, cmd]) => cmd === 'personal_send').length, 0);
  f.lists.a = [{ ...placed('transfer1', 3), archivedAt: 200, ownerTransfer: { phase: 'released', attempt: 'transfer1', peer: original } }];
  await f.collection.refresh();
  assert.equal(f.collection.snapshot().selected, null);
  f.lists.local = [{ ...record('mac', 'asst-1', 3), ownerTransfer: { phase: 'restored', attempt: 'transfer1', peer: next } }];
  await f.collection.refresh();
  assert.deepEqual(f.collection.snapshot().selected, original);
  assert.equal(f.collection.lane(original).previousDraftKey, moved.draftKey);
  await assert.rejects(old.send('stale after rollback'));
  await assert.rejects(moved.send('stale on server'));
  assert.equal(f.calls.filter(([, cmd]) => cmd === 'personal_send').length, 0);
});
test('a pinned Alfred follows only a verified move and disables offline sends while frozen', async () => {
  const f = sharedFixture(), original = ref('mac'), target = ref('alpha','move-1');
  const store = f.reopen();
  await store.refresh();
  store.lane(original).shared.set(true);
  f.lists.local = [{ ...record('mac','asst-1',2), archivedAt: 100, ownerTransfer: { phase:'frozen', attempt:'move-1', peer:target } }];
  f.lists.a = [{ ...record('alpha',target.assistantId,2), ownerTransfer: { phase:'active', attempt:'wrong', peer:original } }];
  await store.refresh();
  assert.equal(store.snapshot().selected, null);
  assert.equal(store.snapshot().queueOffline, undefined);
  assert.deepEqual(store.snapshot().shared.ref, original);
  f.lists.a = [{ ...record('alpha',target.assistantId,3), ownerTransfer: { phase:'active', attempt:'move-1', peer:original } }];
  await store.refresh();
  assert.deepEqual(store.snapshot().selected, target);
  assert.deepEqual(store.snapshot().shared.ref, target);
  assert.deepEqual(f.reopen().snapshot().shared.ref, target);
  assert.equal(f.calls.filter(([, name]) => ['personal_send','personal_send_checked'].includes(name)).length, 0);
});

test('checked task controls stay bound to their observed owner, operation revision and schedule', async () => {
  const f = fixture();
  Object.assign(f.options.hosts[1], { transport: 'paired', tier: 'full' });
  const a = f.lists.a[0];
  const decision = { id: 'pd-1', status: 'open', paramsHash: 'hash', openedAt: 101 };
  a.tasks = [{ id: 'pt-1', status: 'needsYou', fromEvent: 'pe-3', updatedAt: 112, decision }];
  a.schedules = [{ id: 's-1', status: 'proposed', everyMs: 900000, decision: { ...decision, id: 'pd-2' } }];
  f.routes.a.supports = capability => ['alfred_task_controls_v1', 'alfred_home_v1'].includes(capability);
  await f.collection.refresh();
  const lane = f.collection.lane(ref('alpha'));
  assert.equal(lane.taskControls, true);
  f.collection.select(ref('beta'));
  await lane.decide('pd-1', 'hash', true);
  await lane.answerNeed({ from: 'alfred', decisionId: 'pd-2', paramsHash: 'hash' }, { approve: false });
  await lane.cancel('pt-1');
  f.options.hosts[1].tier = 'chat';
  assert.equal(f.collection.lane(ref('alpha')).taskControls, false);
  await assert.rejects(lane.cancel('pt-1'));
  f.options.hosts[1].tier = 'full';
  const controls = f.calls.filter(([,cmd]) => /^personal_(decide|cancel)/.test(cmd));
  assert.deepEqual(controls.map(([host, cmd]) => [host, cmd]), [
    ['a','personal_decide_checked'], ['a','personal_decide_checked'], ['a','personal_cancel_checked'],
  ]);
  for (const [, , args] of controls) {
    assert.equal(args.assistantId, a.id);
    assert.equal(args.expectedHostId, a.hostId);
    assert.ok(args.requestId);
  }
  assert.deepEqual(controls[0][2].subject, { kind: 'task', taskId: 'pt-1' });
  assert.equal(controls[0][2].expectedOpenedAt, 101);
  assert.equal(controls[0][2].approve, true);
  assert.equal(controls[1][2].approve, false);
  assert.deepEqual(controls[1][2].subject, { kind: 'schedule', scheduleId: 's-1', everyMs: 900000, dailyAt: undefined, timezone: 'UTC' });
  assert.equal(controls[2][2].taskId, 'pt-1');
  assert.equal(controls[2][2].expectedFromEvent, 'pe-3');
  assert.equal(controls[2][2].expectedUpdatedAt, 112);
  await assert.rejects(lane.decide('pd-1', 'other', true), /changed/);
  f.routes.a.supports = () => false;
  await assert.rejects(lane.cancel('pt-1'), /Reconnect/);
  assert.equal(f.calls.filter(([,cmd]) => /^personal_(decide|cancel)/.test(cmd)).length, 3);
});

test('desktop remote routes show saved Access and Model without offering protected edits, local and phone routes stay editable', async () => {
  const f = fixture();
  Object.assign(f.options.hosts[1], { transport: 'paired', tier: 'full', daemonHostId: 'alpha' });
  Object.assign(f.options.hosts[2], { ssh: 'other' });
  for (const route of Object.values(f.routes)) route.supports = cap => ['assistant_workspace_v4', 'alfred_home_v1'].includes(cap);
  for (const records of Object.values(f.lists)) for (const assistant of records) {
    assistant.profile = { backend: { kind: 'agent', tool: 'codex', model: 'synthetic' }, access: 'ask' };
  }
  const desktop = new PersonalAssistantsCollection({ ...f.options, device: undefined, bridge: true });
  const direct = new PersonalAssistantsCollection({ ...f.options, device: undefined });
  await desktop.refresh();
  await direct.refresh();
  await f.collection.refresh();
  let lane;
  const load = (path, deps = {}) => {
    const source = readFileSync(new URL('../src/alfred/' + path, import.meta.url), 'utf8');
    const { code } = transform(source, { transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'classic', production: true });
    const exports = {};
    new Function('require', 'exports', 'React', code)(id => id === 'react' ? React : deps[id] ?? {}, exports, React);
    return exports;
  };
  const context = { ACCESS: load('useAlfred.tsx').ACCESS, useAlfred: () => ({
    lane, backend: {}, record: lane.assistant, offline: lane.offline, access: lane.assistant.profile.access, modern: true, name: lane.name,
  }) };
  const kit = load('kit.tsx', { './useAlfred.tsx': context });
  const parts = ['Access', 'Model'].map(name => load('parts/' + name + '.tsx', { '../kit.tsx': kit, '../useAlfred.tsx': context }).default);
  const render = () => parts.map(part => renderToStaticMarkup(React.createElement(part, { quick: true }))).join('');
  for (lane of [desktop.lane(ref('alpha')), desktop.lane(ref('beta'))]) {
    assert.equal(lane.offline, false);
    assert.equal(lane.configureWorkspace, undefined);
    assert.equal(lane.configure, undefined);
    const html = render();
    assert.match(html, /desktop app.*remote host/);
    assert.equal(html.match(/<button[^>]*role="radio"[^>]*disabled/g)?.length, 3);
    assert.match(html, /aria-checked="true"[^>]*>Ask first/);
    assert.match(html, /<select[^>]*aria-label="Model"[^>]*disabled/);
    assert.match(html, /synthetic/);
    await lane.newConversation();
  }
  assert.equal(f.calls.filter(([,cmd]) => cmd === 'personal_conversation_new').length, 2);
  assert.equal(f.calls.some(([,cmd]) => cmd === 'personal_workspace_configure' || cmd === 'personal_configure'), false);
  for (lane of [desktop.lane(ref('mac')), f.collection.lane(ref('alpha')), direct.lane(ref('alpha'))]) {
    assert.equal(lane.settingsReadOnly, undefined);
    assert.equal(typeof lane.configureWorkspace, 'function');
    assert.equal(typeof lane.configure, 'function');
    assert.doesNotMatch(render(), /desktop app|<(button|select)[^>]*disabled/);
  }
});

test('desktop remote controls follow protected command policy without losing paired machine or read actions', async () => {
  const f = fixture();
  Object.assign(f.options.hosts[1], { transport: 'paired', tier: 'full', daemonHostId: 'alpha' });
  Object.assign(f.options.hosts[2], { ssh: 'other' });
  const project = { hostId: 'alpha', workspaceId: 'notebook', cwd: '/synthetic' };
  f.lists.a[0].projects = [{ project, tools: 'full' }];
  f.lists.b[0].machines = [{ hostId: 'mac', name: 'Mac', folder: '/synthetic' }];
  f.handlers['a:project_memory_list'] = () => ({ project, notes: [], sources: [], readAt: 1 });
  for (const route of Object.values(f.routes)) route.supports = cap => ['assistant_project_memory_v1', 'alfred_home_v1', 'alfred_machine_v2', 'alfred_task_controls_v1'].includes(cap);
  const desktop = new PersonalAssistantsCollection({ ...f.options, device: undefined, bridge: true });
  await desktop.refresh();
  await f.collection.refresh();
  const paired = desktop.lane(ref('alpha'));
  assert.equal(paired.taskControls, true);
  assert.equal(desktop.lane(ref('mac')).taskControls, true);
  assert.equal(desktop.lane(ref('mac')).copyMachineFile, undefined);
  assert.equal(desktop.lane(ref('beta')).taskControls, false);
  assert.equal(f.collection.lane(ref('beta')).copyMachineFile, undefined);
  const controls = {
    remember: 'personal_memory_add', correctFact: 'personal_memory_correct', forgetFact: 'personal_memory_forget',
    cancelSchedule: 'personal_schedule_cancel', setWatch: 'personal_watch_set', decideProposal: 'personal_proposal_decide',
    linkThisMac: 'personal_machine_link', unlinkMachine: 'personal_machine_unlink',
  };
  for (const [control, command] of Object.entries(controls)) {
    assert.equal(needsAttestation(command, true) && !usesPairedAlfred(command), true, command);
    for (const lane of [paired, desktop.lane(ref('beta'))]) assert.equal(lane[control], undefined, control);
    for (const lane of [desktop.lane(ref('mac')), f.collection.lane(ref('alpha'))]) assert.equal(typeof lane[control], 'function', control);
  }
  assert.equal(paired.machineFolder.ref.ownerId, 'alpha');
  assert.equal(typeof paired.copyMachineFile, 'function');
  assert.equal(typeof paired.seeNotices, 'function');
  assert.equal(typeof paired.browserView, 'function');
  assert.equal(typeof paired.decide, 'function');
  await desktop.bridge();
  assert.equal(f.calls.some(([, cmd]) => cmd === 'personal_machine_claim'), false);
  assert.deepEqual((await paired.projectMemory.list(project)).notes, []);
  for (const op of ['save', 'forget', 'stage', 'promote']) {
    await assert.rejects(paired.projectMemory[op]({ project }), { message: paired.actionLimits.memory });
  }
  assert.deepEqual(f.calls.filter(([,cmd]) => cmd.startsWith('project_memory_')).map(([,cmd]) => cmd), ['project_memory_list']);
  assert.equal(f.collection.lane(ref('alpha')).projectMemory.writeProblem, undefined);
});
