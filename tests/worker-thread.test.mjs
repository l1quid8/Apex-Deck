import assert from 'node:assert/strict';
import test from 'node:test';
import { emptyAssistantRegistry, jobThreadProps, mergeAssistantPanes, reduceAssistantSnapshot } from '../src/assistantRegistry.ts';
import { reconcileWorkPanes, workPresentation } from '../src/workThreadMetadata.ts';
import { parseChatEntry, readCatalog } from '../src/chatCatalog.ts';
import { matchesAlfredThread, teammate, teammateBlock, workerControlBlock, workerMemberBlock, workerTrashBlock } from '../src/workerThread.ts';

const workspace = {id:'ws',hostId:'mac',path:'/repo',name:'Lab'};
const second = {...workspace,id:'pc',hostId:'pc'};
const owner = {workspaceId:'ws',hostId:'mac',cwd:'/repo',conversationId:'monitor'};
const assistant = {hostId:'daemon',assistantId:'alfred'};
const task = {id:'task',owner,workspaceId:'ws',mode:'isolated',status:'running',workers:['a'],executionThreadId:'same',
  lineage:{assistant,project:{hostId:'daemon',workspaceId:'ws',cwd:'/repo'}},destination:{newThread:true}};
const pane = {workspaceId:'ws',hostId:'mac',kind:'chat',id:'same',assistantTaskId:'task',executionPath:'/copy',started:true,title:'Monitor',options:{},participants:[]};
const execution = {workspaceId:'ws',taskId:'task',threadId:'same',pane};
const snapshot = {workspaceId:'ws',revision:1,tasks:[task],executions:[execution]};
const row = {kind:'work',id:'same',cwd:'/copy',projectCwd:'/repo',title:'Named worker',titleExplicit:true,metadataRevision:1,assistantTaskId:'task',
  assistantTaskStatus:'running',assistantTaskWorkers:['a'],assistantTaskMode:'isolated',assistantTaskAttempts:2};
const catalog = {hosts:{mac:{listedAt:1,rooms:[row]}}};
const online = () => true;

test('same room ID on another computer cannot grab the worker or its controls',()=>{
  const other={id:'same',workspaceId:'pc',kind:'chat',title:'Other'};
  const state=reduceAssistantSnapshot(emptyAssistantRegistry(),owner,snapshot);
  const workspaces=[workspace,second];
  const desktop=reconcileWorkPanes([other],workspaces,catalog,{hosts:{}},online);
  assert.deepEqual(mergeAssistantPanes(desktop,state,workspaces,catalog),[other]);
  const phone=reconcileWorkPanes([other],workspaces,catalog,{hosts:{}},online,true);
  const [normal,child]=mergeAssistantPanes(phone,state,workspaces,catalog,true);
  assert.equal(normal,other);
  assert.deepEqual([child.id,child.hostId,child.workspaceId,child.title,child.assistantTaskId,child.assistantTaskHidden],['same','mac','ws','Named worker','task',false]);
  assert.ok(matchesAlfredThread('same',child,assistant,[task]));
  assert.ok(!matchesAlfredThread('same',normal,assistant,[task]));
  assert.ok(!matchesAlfredThread('same',child,{...assistant,assistantId:'other'},[task]));
  assert.ok(!matchesAlfredThread('same',child,assistant,[task,{...task,id:'other'}]));
  assert.ok(matchesAlfredThread('watch',normal,assistant,[task]));
  const work = {taskId:'task',executionThreadId:'same',deleted:false};
  assert.ok(matchesAlfredThread('same',child,assistant,[],[work]));
  assert.ok(!matchesAlfredThread('same',normal,assistant,[],[work]));
  assert.ok(!matchesAlfredThread('same',child,assistant,[],[{...work,deleted:true}]));
  assert.throws(()=>reduceAssistantSnapshot(state,owner,{...snapshot,executions:[{...execution,pane:{...pane,hostId:'pc'}}]}),/invalid child/);
});

test('a catalog-only worker stays protected, retains its attempt, and respects monitor and machine tombstones',()=>{
  const [saved]=reconcileWorkPanes([], [workspace],catalog,{hosts:{}},online);
  const [worker]=mergeAssistantPanes([saved],emptyAssistantRegistry(),[workspace],catalog);
  assert.equal(saved.assistantTaskId,undefined);
  assert.deepEqual([worker.hostId,worker.executionPath,worker.assistantTaskMode],['mac','/copy','isolated']);
  assert.deepEqual(jobThreadProps(emptyAssistantRegistry(),worker),{composerHint:null,jobReopenAfter:null,jobAttempt:2});
  const state=reduceAssistantSnapshot(emptyAssistantRegistry(),owner,snapshot);
  const deleted=reduceAssistantSnapshot(state,owner,{...snapshot,executions:[{...execution,pane:null,tombstonedAtMs:1}]});
  assert.deepEqual(mergeAssistantPanes([saved],deleted,[workspace],catalog),[]);
  assert.deepEqual(mergeAssistantPanes([saved],deleted,[workspace]),[]);
  assert.deepEqual(mergeAssistantPanes([],state,[workspace],{hosts:{mac:{rooms:[],deletedThreads:['same']}}}),[]);
});

test('only untouched worktree projects fold away after a worker is linked to its original project',()=>{
  const copy={...workspace,id:'copy',path:'/copy',name:'copy',family:'copy',hostProjectRevision:1};
  const shown=(changes={},panes=[])=>workPresentation([workspace,{...copy,...changes}],panes,catalog,online).workspaces.length;
  assert.equal(shown(),1);
  for(const prefs of [{pinned:true},{family:'kept'},{sidebarOrder:0},{collapsed:true},{hostProjectRevision:2},{name:'Custom'}]) assert.equal(shown(prefs),2);
  assert.equal(shown({},[{id:'other',kind:'chat',workspaceId:'copy'}]),2);
});

test('worker controls preserve original membership, linked authorization, isolated eligibility and read-only scope',()=>{
  const profile={id:'new',backend:{kind:'agent',tool:'codex'},access:'full'};
  const read={...row,assistantTaskMode:'read_only'};
  assert.equal(teammate(read,profile).access,'read');
  assert.equal(profile.access,'full');
  assert.match(teammateBlock(row,profile),/Claude Code/);
  assert.equal(teammateBlock(row,{...profile,backend:{kind:'agent',tool:'claude_code'}}),undefined);
  assert.match(teammateBlock(read,{...profile,backend:{kind:'cli'}}),/built-in/);
  assert.match(workerMemberBlock(row,'a'),/original/);
  assert.equal(workerMemberBlock(row,'new'),undefined);
  assert.match(workerMemberBlock({...row,assistantTaskLinked:true}),/linked/);
  assert.match(workerControlBlock(false,true,true),/Reconnect/);
  assert.match(workerControlBlock(true,false,true),/Update/);
  assert.match(workerControlBlock(true,true,false),/Full access/);
  assert.match(workerTrashBlock(row),/Stop/);
  assert.match(workerTrashBlock({...row,assistantTaskStatus:'ready_for_review'}),/Review/);
  assert.equal(workerTrashBlock({...row,assistantTaskStatus:'interrupted'}),undefined);
});

test('only a settled public thread can release original agents, with a current host grant and no rejoin',()=>{
  const finished={...row,assistantTaskStatus:'done',assistantTaskCanRemoveOriginal:true};
  const cached=readCatalog(JSON.stringify({version:1,hosts:{mac:{rooms:[finished]}}})).hosts.mac.rooms[0];
  assert.ok(workerMemberBlock(cached,'a'));
  const base={kind:'chat',workspaceId:'ws',id:'same'};
  const present=(patch={},monitor=null,bases=[base])=>{
    const room=parseChatEntry('mac',{...finished,...patch});
    const state=monitor?reduceAssistantSnapshot(emptyAssistantRegistry(),owner,{...snapshot,tasks:[{...task,status:'done',...monitor}]}):emptyAssistantRegistry();
    return mergeAssistantPanes(bases,state,[workspace],{hosts:{mac:{rooms:[room]}}})[0];
  };
  for(const room of [present(),present({assistantTaskStatus:'cancelled'}),present({},{}),present({}, {}, [])]){
    assert.equal(workerMemberBlock(room,'a'),undefined);
    assert.match(workerMemberBlock(room,'a',true),/finish/i);
    assert.match(teammateBlock(room,{id:'a',backend:{kind:'scripted'}}),/back/i);
    assert.equal(workerMemberBlock(room,'new'),undefined);
  }
  for(const patch of [{assistantTaskCanRemoveOriginal:undefined},{assistantTaskCanRemoveOriginal:'true'},
    {assistantTaskHidden:true},{assistantTaskLinked:true},{archived:true},{trashedAt:2},
    {assistantTaskStatus:'running'},{assistantTaskStatus:'interrupted'},{assistantTaskStatus:'ready_for_review'}]){
    for(const monitor of [null,{}]) assert.ok(workerMemberBlock(present(patch,monitor),'a'),JSON.stringify(patch));
  }
  for(const monitor of [{status:'running'},{resultData:{deletedAtMs:1}},{resultData:{archivedAtMs:2}}]){
    assert.ok(workerMemberBlock(present({},monitor),'a'));
  }
  assert.equal(teammateBlock({},{id:'a',backend:{kind:'scripted'}}),undefined);
});

test('a finished read-only reply can leave the project without accepting edits or reviving cached controls',()=>{
  const review={...row,assistantTaskStatus:'ready_for_review',assistantTaskMode:'read_only',
    assistantTaskCanRemoveOriginal:true,assistantTaskSettledReadOnlyReview:true};
  const live=parseChatEntry('mac',review);
  const cached=readCatalog(JSON.stringify({version:1,hosts:{mac:{rooms:[review]}}})).hosts.mac.rooms[0];
  const present=(entry,assigned)=>{
    const state=assigned?reduceAssistantSnapshot(emptyAssistantRegistry(),owner,{...snapshot,tasks:[{...task,status:'ready_for_review',mode:'read_only',...assigned}]}):emptyAssistantRegistry();
    return mergeAssistantPanes([{kind:'chat',workspaceId:'ws',id:'same'}],state,[workspace],{hosts:{mac:{rooms:[entry]}}})[0];
  };
  for(const room of [live,present(live),present(live,{})]){
    assert.equal(workerTrashBlock(room),undefined);
    assert.equal(workerMemberBlock(room,'a'),undefined);
    assert.ok(workerTrashBlock(room,true));
    assert.ok(workerMemberBlock(room,'a',true));
  }
  for(const other of [cached,present(live,{mode:'isolated'}),present(live,{status:'running'}),
    {...live,assistantTaskHidden:true},{...live,assistantTaskLinked:true},{...live,assistantTaskMode:'isolated'},
    parseChatEntry('mac',{...review,assistantTaskSettledReadOnlyReview:'true'}),
    {...live,assistantTaskSettledReadOnlyReview:undefined}]){
    assert.ok(workerTrashBlock(other));
    assert.ok(workerMemberBlock(other,'a'));
  }
});
