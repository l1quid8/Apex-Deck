import test from 'node:test';
import assert from 'node:assert/strict';
import { hostConnectionStore } from '../src/hostConnections.ts';
import { filterRemoteWorkerProfiles, openWorkerPicker, workerProfileChoices } from '../src/workerProfiles.ts';
import { teammate, teammateBlock } from '../src/workerThread.ts';
import { addInOrder, checkBatch } from '../src/batchAdd.ts';

const pane = {id:'thread', assistantTaskId:'task', assistantTaskMode:'read_only', assistantTaskWorkers:['lead']};
const agent = (id, display_name) => ({id, display_name, access:'full', backend:{kind:'agent', tool:'codex'}, persona:'', effort:null});
const owner = agent('agent-opaque','Pine');
const local = agent('agent-local','Birch');
const list = {revision:7, profiles:[owner]};

function fixture() {
  const connection = hostConnectionStore('server','Project host');
  const connect = () => connection.setStatus({kind:'connected',hostId:'server'});
  connect();
  const reads = [], adds = [];
  const backend = {
    get host() { return {id:'server',connection}; },
    call: async (cmd,args) => { reads.push([cmd,args]); return structuredClone(list); },
    roomAddParticipant: async (id,config) => { adds.push([id,config]); },
  };
  const picker = openWorkerPicker(backend,pane);
  return {backend,picker,connection,connect,reads,adds};
}

test('a picked owner profile keeps its identity, beats a local collision and joins read-only',async()=>{
  const {picker,reads,adds} = fixture();
  const roster = await picker.read();
  const profiles = [local,agent(owner.id,'Local collision'),agent('lead','Original')];
  const available = workerProfileChoices(profiles,roster).filter(p=>!teammateBlock(pane,p));
  assert.deepEqual(available,[owner,local]);
  assert.equal(await picker.verify(roster,available),true);
  const batch = checkBatch(available.map(p=>teammate(pane,p)),{agents:available,others:[]});
  const result = await addInOrder(batch.ok,picker.add);
  assert.equal(result.added.length,2);
  assert.deepEqual(adds,[['thread',{...owner,access:'read'}],['thread',{...local,access:'read'}]]);
  assert.deepEqual(reads,[['agent_profile_list',{}],['agent_profile_list',{}]]);
  assert.deepEqual(roster,list);
  assert.equal(profiles[1].display_name,'Local collision');
});

test('a reconnect with the same connection revision cannot reuse an open picker or late reply',async()=>{
  const {backend,connection,connect,picker,adds} = fixture();
  assert.ok(picker.current(backend,{...pane}));
  assert.ok(!picker.current({...backend},pane));
  assert.ok(!picker.current(backend,{...pane,id:'elsewhere'}));
  assert.ok(!picker.current(backend,{...pane,assistantTaskId:'other'}));
  const revision = connection.get().revision;
  const late = picker.read();
  connection.setStatus({kind:'reconnecting'});
  connect();
  assert.equal(connection.get().revision,revision);
  assert.equal(await late,null);
  assert.equal(await picker.verify(null,[local]),false);
  await assert.rejects(picker.add(owner), /changed/);
  assert.deepEqual(adds,[]);
  const reopened = openWorkerPicker(backend,pane);
  const abandoned = reopened.read();
  reopened.close();
  assert.equal(await abandoned,null);
  const next = openWorkerPicker(backend,pane);
  assert.deepEqual(await next.read(),list);
});

test('closing mid-batch never dispatches the remaining choices',async()=>{
  const {backend,picker,adds} = fixture();
  backend.roomAddParticipant = async (id,profile) => { adds.push([id,profile]); picker.close(); };
  const result = await addInOrder([owner,local],picker.add);
  assert.equal(result.failed.index,1);
  assert.deepEqual(adds,[['thread',owner]]);
});

test('changed or missing owner profiles fail verification and failed loads preserve local choices',async()=>{
  const {backend,picker,reads} = fixture();
  const roster = await picker.read();
  assert.equal(await picker.verify(roster,[local]),true);
  assert.equal(reads.length,1);
  for (const result of [{...list,revision:8},{...list,profiles:[]},{...list,profiles:[{...owner,persona:'changed'}]},null]) {
    backend.call = async () => result;
    assert.equal(await picker.verify(roster,roster.profiles),false);
  }
  for (const result of [{...list,profiles:[owner,owner]}, {...list,profiles:[{}]}]) {
    backend.call = async () => result;
    assert.equal(await picker.read(),null);
  }
  backend.call = async () => { throw Error('Unavailable'); };
  assert.deepEqual(workerProfileChoices([local],await picker.read()),[local]);
});

test('local, ordinary, linked and offline threads do not start a remote picker',()=>{
  const {backend,connection,reads} = fixture();
  assert.equal(openWorkerPicker({...backend,host:{id:'local',connection}},pane),null);
  assert.equal(openWorkerPicker(backend,{id:'thread'}),null);
  assert.equal(openWorkerPicker(backend,{...pane,assistantTaskLinked:true}),null);
  connection.setStatus({kind:'reconnecting'});
  assert.equal(openWorkerPicker(backend,pane),null);
  assert.deepEqual(reads,[]);
});

test('local disabledProviders do not hide the remote owner’s own saved agents', () => {
  const vpsOnly = agent('agent-vps-model', 'VPS model');
  const localDisabled = agent('agent-local-disabled', 'Local Codex');
  const localAllowed = {
    id: 'agent-local-claude',
    display_name: 'Local Claude',
    access: 'full',
    backend: { kind: 'agent', tool: 'claude_code' },
    persona: '',
    effort: null,
  };
  const ownerList = { revision: 3, profiles: [vpsOnly] };
  const localEnabled = (p) => !(p.backend.kind === 'agent' && p.backend.tool === 'codex');
  const allowed = (p) => !teammateBlock(pane, p);
  const shown = filterRemoteWorkerProfiles([localDisabled, localAllowed], ownerList, localEnabled, allowed);
  assert.deepEqual(shown, [vpsOnly, localAllowed]);
});
