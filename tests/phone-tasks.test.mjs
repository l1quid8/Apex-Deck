import test from 'node:test';
import assert from 'node:assert/strict';
import { collectPhoneTasks, phoneTaskBackend, phoneTasksNeedAttention, phoneHandoffTasks, handoffQuestionThread, onAlfredThreadRoute, backReturnsToAlfred } from '../src/phone/taskFeed.ts';
const owner = {hostId:'local',workspaceId:'p',cwd:'/p',conversationId:'c'};
const task = {id:'t',owner,workspaceId:'p',status:'ready_for_review',revision:2,originalRequest:'Review result',updatedAtMs:10};
function fixture() {
  let status={kind:'connected',hostId:'real-host'};
  const calls=[];
  const host={machine:{id:'local',name:'Mac'},connection:{get:()=>({status})},backend:{host:{connection:{get:()=>({status})}},call:async (...args)=>calls.push(args)}};
  const input={hosts:[host],projects:[{workspace:{id:'p',path:'/p',name:'Project',hostId:'local'},allowed:true}],registry:{owners:{one:{owner,snapshot:{workspaceId:'p',revision:3,tasks:[task],executions:[]},authenticatedHostId:'real-host',observedAt:20}}},assistants:[{ref:{hostId:'real-host',assistantId:'a'},name:'Alfred',personalTasks:[{id:'t',goal:'Personal task',status:'done',updatedAt:5,receipts:[]}],lastSeen:20,revision:4,offline:false}]};
  return {host,input,calls,disconnect:()=>{status={kind:'disconnected'};}};
}
test('phone collects all personal/project rows with exact authenticated owner and attention',()=>{
  const f=fixture();const rows=collectPhoneTasks(f.input);
  assert.equal(rows.length,2);assert.equal(new Set(rows.map(r=>r.key)).size,2);
  assert.ok(rows.every(row=>row.routeHostId==='local'&&row.verifiedHostId==='real-host'));
  assert.equal(phoneTasksNeedAttention(rows),true);
  assert.ok(rows.every(row=>phoneTaskBackend(row,()=>f.input.hosts)));
});
test('offline and mismatched host identity never authorize tasks',()=>{
 const f=fixture();const rows=collectPhoneTasks(f.input);f.disconnect();
 assert.ok(collectPhoneTasks(f.input).every(row=>row.offline));
 assert.ok(rows.every(row=>phoneTaskBackend(row,()=>f.input.hosts)===null));
 const other=fixture();other.host.connection.get=()=>({status:{kind:'connected',hostId:'other'}});
 assert.ok(rows.every(row=>phoneTaskBackend(row,()=>other.input.hosts)===null));
});
test('retained detail or deletion callbacks reject a host that disconnected since rendering',async()=>{
 const f=fixture();const row=collectPhoneTasks(f.input)[0];const backend=phoneTaskBackend(row,()=>f.input.hosts);
 f.disconnect();await assert.rejects(()=>backend.call('project_task_lifecycle',{}),/owning machine/);
 assert.equal(f.calls.length,0);
});
test('polling retains a stable phone task backend without weakening disconnect checks',async()=>{
 const f=fixture();const hosts=()=>f.input.hosts;
 const row=collectPhoneTasks(f.input)[0];const backend=phoneTaskBackend(row,hosts);
 assert.equal(phoneTaskBackend({...row,observedAt:999},hosts),backend);
 f.disconnect();await assert.rejects(()=>backend.call('assistant_task_action',{}),/owning machine/);
 assert.equal(f.calls.length,0);
});

test('Tasks are offered for a QR-paired host with no access information',()=>{
 const f=fixture();f.host.machine.transport='iroh';
 const rows=collectPhoneTasks(f.input);assert.ok(rows.every(row=>!row.offline));
 assert.ok(rows.every(row=>phoneTaskBackend(row,()=>f.input.hosts)!==null));
});

test('task access also rejects an unpaired/replaced connection retained by a dialog',async()=>{
 const f=fixture();const backend=phoneTaskBackend(collectPhoneTasks(f.input)[0],()=>f.input.hosts);
 f.input.hosts=[];
 await assert.rejects(()=>backend.call('personal_task_lifecycle',{}),/owning machine/);
 assert.equal(f.calls.length,0);
});

test('phone Tasks uses the shared list, complete detail, and owner-qualified thread route',async()=>{
 const {readFile}=await import('node:fs/promises');
 const {transform}=await import('sucrase');
 const React=(await import('react')).default;
 const source=await readFile(new URL('../src/phone/PhoneTasks.tsx',import.meta.url),'utf8');
 const code=transform(source.replace(/^import .*;\n/gm,''),{transforms:['typescript','jsx'],jsxRuntime:'classic'}).code.replace('export function','function');
 const list=(props)=>props;const details=(props)=>props;
 const Component=new Function('React','WorkspaceTasks','WorkspaceTaskDetails',`${code};return PhoneTasks;`)(React,list,details);
 const f=fixture();const rows=collectPhoneTasks(f.input);const calls=[];const resolver=row=>phoneTaskBackend(row,()=>f.input.hosts);
 const tree=Component({rows,problems:[],covered:true,backendForRow:resolver,profilesForHost:id=>[{id}],panes:[],onOpenThread:(row,id)=>calls.push([row,id]),onOpenProject:(row,project)=>calls.push(['project',row,project]),onCreateWorkerThread:async(row,project,profile)=>{calls.push(['create',row,project,profile]);return 'new-worker';}});
 assert.equal(tree.props.inert,true);
 const shared=tree.props.children;assert.equal(shared.type,list);assert.equal(shared.props.rows,rows);assert.equal(shared.props.backendForRow,resolver);
 const detail=shared.props.renderDetail(rows[0]).props.children[1];assert.equal(detail.type,details);
 assert.deepEqual(detail.props.profiles,[{id:rows[0].routeHostId}]);
 detail.props.onOpenThread('worker');assert.deepEqual(calls,[[rows[0],'worker']]);
 assert.equal(await detail.props.onCreateWorkerThread({workspaceId:'p'},{id:'worker'}),'new-worker');
 detail.props.onOpenProject({workspaceId:'p'});
 assert.deepEqual(calls.slice(1),[['create',rows[0],{workspaceId:'p'},{id:'worker'}],['project',rows[0],{workspaceId:'p'}]]);
 const app=await readFile(new URL('../src/phone/PhoneApp.tsx',import.meta.url),'utf8');
 assert.match(app,/const moreAttention = taskAttention \|\| terminalNeedsAnswer \|\| reviewAttention/);
 const more=await readFile(new URL('../src/phone/PhoneMore.tsx',import.meta.url),'utf8');
 assert.match(more,/item: "tasks", title: "Tasks"/);
 assert.match(more,/item: "review", title: "Code Review"/);
});

test('phone shares personal todos and scheduled rows with the same owner and revision',()=>{
 const f=fixture();f.input.assistants[0].taskManagerTodos=[{id:'todo',text:'Call supplier',status:'open',createdAt:1,updatedAt:5,dueAt:Date.now()+86400000}];
 const row=collectPhoneTasks(f.input).find(row=>row.source==='todo');
 assert.equal(row.title,'Call supplier');assert.equal(row.group,'scheduled');
 assert.equal(row.assistantRevision,4);assert.equal(row.routeHostId,'local');assert.equal(row.verifiedHostId,'real-host');
});

test('standalone personal schedules keep owner-qualified routes and disconnect checks',()=>{
 const f=fixture();f.input.assistants[0].schedules=[{id:'schedule',goal:'Daily fixture report',argv:['echo','fixture'],dailyAt:'09:00',nextAt:Date.now()+86400000,status:'active',createdAt:5,runs:0,paramsHash:'fixture-hash'}];
 const row=collectPhoneTasks(f.input).find(row=>row.source==='schedule');
 assert.equal(row.group,'scheduled');assert.equal(row.routeHostId,'local');assert.equal(row.verifiedHostId,'real-host');
 assert.ok(phoneTaskBackend(row,()=>f.input.hosts));f.disconnect();assert.equal(phoneTaskBackend(row,()=>f.input.hosts),null);
});

test('phone conversation projects only its selected assistant tasks and wires shared controls', async()=>{
 const f=fixture(); const ref={hostId:'real-host',assistantId:'a'};
 f.input.registry.owners.one.snapshot.tasks[0]={...task,lineage:{assistant:ref,project:{hostId:'real-host',workspaceId:'p',cwd:'/p'},sourceEventId:'e',delegationId:'d'}};
 const rows=collectPhoneTasks(f.input);
 assert.deepEqual(phoneHandoffTasks(rows,f.input.registry,ref).map(t=>t.id),['t']);
 assert.deepEqual(phoneHandoffTasks(rows,f.input.registry,{...ref,assistantId:'other'}),[]);
 const app=await (await import('node:fs/promises')).readFile(new URL('../src/phone/PhoneApp.tsx',import.meta.url),'utf8');
 assert.match(app,/delegatedTasks=\{handoffTasks\}/);
 assert.match(app,/onOpenProjectTask=\{openHandoffTask\}/);
 assert.match(app,/WorkspaceTaskDetails row=\{handoffDetail\}/);
 const phoneFrame = app.slice(app.indexOf('<div className="phone-frame">'), app.indexOf('{assistantWorkspace && assistantWorkspaceHost'));
 assert.match(phoneFrame, /<main className="ph-alfred" inert=\{covered\}>[\s\S]*?\{showAlfredConversation && handoffDetail && <Sheet/, 'task sheet and its inert conversation share the phone frame');
 assert.doesNotMatch(phoneFrame, /className="apex-agent-backdrop"/);
});

test('an Alfred handoff waiting on you opens its thread; other handoffs open details',()=>{
  assert.equal(handoffQuestionThread({status:'needs_you',executionThreadId:'room-qa'}),'room-qa');
  assert.equal(handoffQuestionThread({status:'needs_you',executionThreadId:null}),null,'no thread yet: details');
  for (const status of ['running','proposed','ready_for_review','failed','done']) assert.equal(handoffQuestionThread({status,executionThreadId:'room-qa'}),null,status);
  assert.equal(handoffQuestionThread(undefined),null);
  const route = {hostId:'mac',id:'room-qa'};
  assert.equal(backReturnsToAlfred(route,'room-qa','mac','room-qa'),true,'the question thread opened: Back goes to Alfred');
  assert.equal(backReturnsToAlfred(route,'room-qa','mac',undefined),false,'thread not loaded yet: no Alfred route');
  assert.equal(onAlfredThreadRoute(route,'room-other','mac'),false,'another thread opened from the list ends the route');
  assert.equal(backReturnsToAlfred(route,'room-other','mac','room-other'),false,'Back from that other thread stays in Threads');
  assert.equal(onAlfredThreadRoute(route,'room-qa','vps'),false,'same id on another machine is a different thread');
  assert.equal(backReturnsToAlfred(null,'room-qa','mac','room-qa'),false);
});
