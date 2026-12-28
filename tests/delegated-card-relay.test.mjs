import test from 'node:test';
import assert from 'node:assert/strict';
import { delegatedReplyOffer, delegatedWaitRun, liveDelegatedWaits, answerDelegatedWait, delegatedShipKey, guardDelegatedReplyBackend } from '../src/delegatedCardModel.ts';
import { guardWorkspaceTaskBackend } from '../src/workspaceTasks.ts';
import { actOnDecision } from '../src/replyDecision.ts';

const assistant = {hostId:'assistant-host',assistantId:'a'};
const project = {hostId:'worker-host',workspaceId:'p',cwd:'/fixture'};
const task = {id:'task',workspaceId:'p',owner:{...project,conversationId:'monitor'},lineage:{assistant,project},executionThreadId:'worker',status:'needs_you',desiredState:'running',revision:3,attempts:[{runId:'run',finishedAtMs:null}],resultData:{pendingApprovals:[{request:'approval'}],pendingQuestions:[{request:'ask'}]}};
const approval = {id:'bot',request:'approval',action:{kind:'plan',title:'Plan',detail:'Review this harmless plan'}};
const ask = {id:'bot',request:'ask',questions:[{header:'First',question:'Which?',options:[{label:'A'},{label:'B'}],multi_select:false},{header:'Second',question:'Which two?',options:[{label:'C'},{label:'D'}],multi_select:true}]};
const state = {assistantTaskId:'task',assistantOwner:assistant,runId:'run',approvals:[approval],questions:[ask]};
const checkout = {repo:'fixture/deck',root:'/fixture',branch:'fix/one',generation:1};
const head = 'a'.repeat(40);
const offer = kind=>({mode:'decision_card',replySeq:1,checkout,decision:{kind,key:kind,head,pr:42,question:'Decision?',primary:'Act',turns:0,dismissible:true,cancellable:kind==='merging',...(kind==='question'?{to:'bot',prompt:'Yes',choices:['Yes','No']}: {})}});

test('all native reply decision kinds relay, incomplete or unknown offers do not',()=>{
 for(const kind of ['pull_request','merge','fix_checks','fix_failed','merging','question']) assert.equal(delegatedReplyOffer(offer(kind)).decision.kind,kind);
 assert.equal(delegatedReplyOffer({...offer('merge'),checkout:null}),null);
 assert.equal(delegatedReplyOffer({...offer('unknown')}),null);
 assert.equal(delegatedReplyOffer({...offer('question'),decision:{kind:'question',key:'q'}}),null);
 assert.equal(delegatedReplyOffer({...offer('question'),checkout:null}).decision.kind,'question');
});
test('the six decisions reuse the exact worker actions including queued merge cancellation and question answers',async()=>{
 for(const [kind,action] of Object.entries({pull_request:'open_pull_request',merge:'merge_ready',fix_checks:'fix_checks',fix_failed:'ask_fix',merging:'cancel_merge'})){
  const shown=offer(kind),calls=[]; const backend={call:async(cmd,args)=>{calls.push({cmd,args});return cmd==='room_reply_decision'?shown:{message:'ok'};}};
  await actOnDecision(backend,'worker',delegatedReplyOffer(shown),false);
  assert.deepEqual(calls.filter(c=>c.cmd==='room_thread_git_action'),[{cmd:'room_thread_git_action',args:{id:'worker',action:{kind:action,expected:{...checkout,head}}}}]);
 }
 const shown=offer('question'), calls=[]; const backend={call:async(cmd,args)=>{calls.push({cmd,args});return shown;}};
 await actOnDecision(backend,'worker',shown,false,{choice:'No'});
 assert.deepEqual(calls.at(-1),{cmd:'room_post_to',args:{id:'worker',targets:['bot'],text:'No',decisionKey:'question'}});
});
test('legacy ship dedupe keys are exact to assistant, host, room, repo and PR',()=>{
 const key=delegatedShipKey('h','a','r','o/p',42);
 for(const args of [['h2','a','r','o/p',42],['h','a2','r','o/p',42],['h','a','r2','o/p',42],['h','a','r','o/q',42],['h','a','r','o/p',43]])assert.notEqual(key,delegatedShipKey(...args));
});
test('blocking cards match live task, assistant and run and never bypass paused work',()=>{
 assert.deepEqual(liveDelegatedWaits(task,state),[{kind:'approval',entry:approval},{kind:'question',entry:ask}]);
 for(const wrong of [{...state,assistantTaskId:'other'},{...state,runId:'previous'},{...state,assistantOwner:{...assistant,hostId:'other'}}])assert.deepEqual(liveDelegatedWaits(task,wrong),[]);
 assert.equal(delegatedWaitRun({...task,desiredState:'paused'}),null);
 assert.deepEqual(liveDelegatedWaits({...task,resultData:{pendingQuestions:[{request:'another'}]}},state),[]);
 assert.deepEqual(liveDelegatedWaits({...task,attempts:[{runId:'run',finishedAtMs:2}]},state),[]);
});
function fixture(){
 let latest=task,live=state,hostId=project.hostId; const writes=[];
 const raw={host:{connection:{get:()=>({status:{kind:'connected',hostId}})}},call:async()=>({workspaceId:'p',tasks:[latest]}),roomState:async()=>live,roomDecide:async(...args)=>writes.push(['decide',...args]),roomAnswer:async(...args)=>writes.push(['answer',...args])};
 return {backend:guardWorkspaceTaskBackend({verifiedHostId:project.hostId},raw),writes,setTask:v=>latest=v,setState:v=>live=v,setHost:v=>hostId=v};
}
test('reviewed approval once and multi-question answer target only exact worker requests',async()=>{
 const {backend,writes}=fixture();
 await answerDelegatedWait(backend,task,{kind:'approval',entry:approval},true);
 await answerDelegatedWait(backend,task,{kind:'approval',entry:approval},false);
 await answerDelegatedWait(backend,task,{kind:'question',entry:ask},[['A'],['C','D']]);
 assert.deepEqual(writes,[['decide','worker','approval',true,false],['decide','worker','approval',false,false],['answer','worker','ask',[['A'],['C','D']]]]);
});
test('stale task, host rebound, changed action, changed question and ended run cannot respond',async()=>{
 for(const change of [f=>f.setTask({...task,revision:4}),f=>f.setTask({...task,desiredState:'paused'}),f=>f.setHost('other'),f=>f.setState({...state,runId:'new'}),f=>f.setState({...state,approvals:[{...approval,action:{...approval.action,detail:'Changed'}}]}),f=>f.setState({...state,approvals:[]})]){
  const f=fixture();change(f);await assert.rejects(answerDelegatedWait(f.backend,task,{kind:'approval',entry:approval},true));assert.deepEqual(f.writes,[]);
 }
 const f=fixture();f.setState({...state,questions:[{...ask,questions:[{...ask.questions[0],question:'Different?'}]}]});
 await assert.rejects(answerDelegatedWait(f.backend,task,{kind:'question',entry:ask},[['A'],['C','D']]));assert.deepEqual(f.writes,[]);
});

test('reply action re-verifies exact task immediately before mutation',async()=>{
  for(const changed of [{...task,revision:4},{...task,executionThreadId:'someone-else'},{...task,lineage:{...task.lineage,assistant:{...assistant,assistantId:'other'}}},{...task,resultData:{archivedAtMs:1}}]) {
    let writes=0;const raw={call:async(cmd)=>cmd==='assistant_tasks_list'?{workspaceId:'p',tasks:[changed]}:(writes++,{})};
    const backend=guardDelegatedReplyBackend(raw,task);
    await assert.rejects(backend.call('room_thread_git_action',{id:'worker'}),/changed/);assert.equal(writes,0);
  }
  let writes=0;const raw={call:async(cmd)=>cmd==='assistant_tasks_list'?{workspaceId:'p',tasks:[task]}:(writes++,{})};
  const backend=guardDelegatedReplyBackend(raw,task);
  await assert.rejects(backend.call('room_post_to',{id:'different-worker'}),/different worker/);assert.equal(writes,0);
  await backend.call('room_thread_git_action',{id:'worker'});assert.equal(writes,1);
});
