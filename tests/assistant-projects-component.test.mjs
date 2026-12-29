import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import {transform} from 'sucrase';
import * as identity from '../src/assistantIdentity.ts';
import * as model from '../src/assistantProjectsModel.ts';
import * as tasks from '../src/assistantTaskModel.ts';
import * as status from '../src/assistantStatus.ts';
const source=await fs.readFile(new URL('../src/AssistantProjects.tsx',import.meta.url),'utf8');
const compiled=transform(source.replace(/^import .*;\n/gm,'').replace('export function AssistantProjects','function AssistantProjects'),{transforms:['typescript','jsx'],jsxRuntime:'classic'}).code;
const text=node=>node==null||typeof node==='boolean'?'':typeof node==='string'||typeof node==='number'?String(node):Array.isArray(node)?node.map(text).join(' '):text(node.children??[]);
const find=(node,predicate)=>{if(!node||typeof node!=='object')return null;if(Array.isArray(node)){for(const child of node){const match=find(child,predicate);if(match)return match;}return null;}if(predicate(node))return node;return find(node.children??[],predicate);};
const button=(tree,label)=>find(tree,node=>node.type==='button'&&text(node)===label);
const tick=()=>new Promise(resolve=>setTimeout(resolve,0));
const project={hostId:'host',workspaceId:'workspace',cwd:'/work/project'};
const owner={hostId:'route-host',workspaceId:'workspace',cwd:'/work/project',conversationId:'monitor'};
const profile={id:'worker',display_name:'Codex',backend:{kind:'agent',tool:'codex'}};
const record={id:'assistant',hostId:'host',revision:3,allowedFolders:['/work'],projects:[{project,tools:'ask'}],messages:[]};
const baseTask={id:'task',workspaceId:'workspace',owner,lineage:{assistant:{hostId:'host',assistantId:'assistant'},project,sourceEventId:'event',delegationId:'delegation'},status:'running',brief:'Inspect login',originalRequest:'Inspect login',workers:['worker'],attempts:[],reviewCriteria:[],result:null,revision:2,mode:'read_only',destination:{threadId:'thread',workers:['worker'],newThread:false},resultData:{}};

test('linked project details recover pending integration before offering retry or deletion',async()=>{
  const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'interrupted',mode:'isolated',resultData:{integrationPlan:{},applyJournal:'pending.json'}});
  let tree=h.render();await tick();tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
  assert.ok(button(tree,'Recover interrupted integration'));
  assert.equal(button(tree,'Retry task'),null);
  assert.equal(button(tree,'Delete').props.disabled,true);
  button(tree,'Recover interrupted integration').props.onClick();await tick();
  assert.equal(h.calls.find(call=>call.cmd==='assistant_task_action').args.action,'reconcile');
});
test('linked terminal isolated tasks retain explicit worktree archiving',async()=>{
  const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'done',mode:'isolated'});
  let tree=h.render();await tick();tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
  assert.ok(button(tree,'Archive isolated worktree'));
  assert.match(text(tree),/Archiving removes only the isolated worktree\. The worker conversation stays readable\./);
  const asked=[];const previousWindow=globalThis.window;globalThis.window={confirm:message=>{asked.push(message);return true;}};
  try { button(tree,'Archive isolated worktree').props.onClick();await tick(); } finally { globalThis.window=previousWindow; }
  assert.deepEqual(asked,['Archive this isolated worktree? The task result, accepted changes and worker conversation stay.']);
  assert.equal(h.calls.find(call=>call.cmd==='assistant_task_action').args.action,'archive');
});
for(const [status,label,action] of [['ready_for_review','Request changes','request_changes'],['needs_clarification','Send clarification','clarify'],['running','Send note','note']])test(`linked task details retain ${action} with a written response`,async()=>{
  const h=harness({taskScopes:[{project,owner}]},{...baseTask,status,result:'Current result'});
  let tree=h.render();await tick();tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
  assert.ok(button(tree,label));assert.equal(button(tree,label).props.disabled,true);
  find(tree,node=>node.type==='textarea'&&node.props['aria-label']==='Task response').props.onChange({target:{value:'Please inspect the missing edge case.'}});
  tree=h.render();button(tree,label).props.onClick();await tick();
  const call=h.calls.find(call=>call.cmd==='assistant_task_action');assert.equal(call.args.action,action);assert.equal(call.args.text,'Please inspect the missing edge case.');assert.equal(call.args.revision,2);
});
test('linked budget-paused task exposes explicit budget continuation',async()=>{
 const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'needs_you',resultData:{budgetPaused:true}});
 let tree=h.render();await tick();tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 assert.ok(button(tree,'Continue with current budget'));button(tree,'Continue with current budget').props.onClick();await tick();
 assert.equal(h.calls.find(call=>call.cmd==='assistant_task_action').args.action,'resume_budget');
});
function harness(extra={},initialTask=null,routingThreads=[]){
  const calls=[],states=[],refs=[],effects=[];let cursor=0,task=initialTask;
  const React={createElement:(type,props,...children)=>({type,props:props??{},children:children.flat(Infinity)})};
  const hooks={useState(initial){const i=cursor++;if(!(i in states))states[i]=typeof initial==='function'?initial():initial;return [states[i],next=>{states[i]=typeof next==='function'?next(states[i]):next;}];},useRef(initial){const i=cursor++;return refs[i]??={current:initial};},useEffect(fn,deps){const i=cursor++,before=effects[i];if(!before||deps.some((value,index)=>!Object.is(value,before.deps[index])))effects[i]={fn,deps,changed:true,cleanup:before?.cleanup};}};
  const deps={...identity,...model,...tasks,...status,AssistantWatchDialog:function AssistantWatchDialog(){},setInterval:()=>0,clearInterval(){}};
  const component=new Function('React',...Object.keys(hooks),...Object.keys(deps),`${compiled};return AssistantProjects;`)(React,...Object.values(hooks),...Object.values(deps));
  const backend={demo:false,call:async(cmd,args)=>{calls.push({cmd,args});if(cmd==='assistant_tasks_list')return {project,workspaceId:'workspace',tasks:Array.isArray(task)?task:task?[task]:[],routingThreads,executions:[],revision:1};if(cmd==='assistant_task_action'){task={...task,status:args.action==='pause'?task.status:args.action==='resume'?task.status:args.action==='accept'||args.action==='review'?'done':'cancelled',desiredState:args.action==='pause'?'paused':'running',revision:task.revision+1};return task;}if(cmd==='personal_project_delegate_ui'){task={...baseTask,id:'new',status:'proposed',originalRequest:args.brief,brief:args.brief,reviewCriteria:args.reviewCriteria,destination:args.destination,mode:args.mode};return {taskId:task.id,status:'proposed'};}return {taskId:'new',status:'proposed'};}};
  const props={lane:{assistant:record,name:'Ada',offline:false},backend,projects:[{project,name:'Project'}],availableProjects:[{project,name:'Project'}],taskScopes:[],profiles:[profile],...extra};
  const render=()=>{cursor=0;const tree=component(props);for(const effect of effects)if(effect?.changed){effect.changed=false;effect.cleanup?.();effect.cleanup=effect.fn();}return tree;};
  const remount=()=>{for(const effect of effects)effect?.cleanup?.();states.length=0;refs.length=0;effects.length=0;cursor=0;};
  return {render,calls,backend,props,remount};
}
test('first delegation explicitly creates coordinator, shows live worker picker, refreshes new room then proposes without a model send',async()=>{
  let ensured=0,created=0;
  const h=harness({onEnsureCoordinator:async target=>{assert.deepEqual(target,project);ensured++;return {project,owner};},onCreateWorkerThread:async(target,worker)=>{assert.deepEqual(target,project);assert.deepEqual(worker,profile);created++;return 'new-thread';}});
  let tree=h.render();await tick();tree=h.render();assert.equal(ensured,0);
  await button(tree,'Delegate a task').props.onClick();tree=h.render();await tick();tree=h.render();
  assert.equal(ensured,1);assert.ok(find(tree,node=>node.props.role==='dialog'));
  find(tree,node=>node.type==='select'&&node.props['aria-label']==='Worker').props.onChange({target:{value:'worker'}});
  find(tree,node=>node.type==='textarea'&&node.props['aria-label']==='Task brief').props.onChange({target:{value:'Inspect login'}});
  tree=h.render();find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();tree=h.render();await tick();tree=h.render();
  assert.equal(created,1);const proposal=h.calls.find(call=>call.cmd==='personal_project_delegate_ui');assert.ok(proposal);assert.equal(proposal.args.destination.threadId,'new-thread');assert.equal(proposal.args.brief,'Inspect login');assert.equal(proposal.args.mode,'read_only');assert.ok(h.calls.findIndex(call=>call.cmd==='assistant_tasks_list')<h.calls.indexOf(proposal));assert.ok(!h.calls.some(call=>call.cmd==='personal_send'));assert.ok(button(tree,'Approve and start'));assert.equal(h.calls.some(call=>call.cmd==='assistant_task_action'),false);
});
test('task pause and resume use the recorded task owner and current revision',async()=>{
  const h=harness({taskScopes:[{project,owner}]},baseTask);let tree=h.render();await tick();tree=h.render();
  find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
  button(tree,'Pause task').props.onClick();await tick();tree=h.render();const pause=h.calls.find(call=>call.cmd==='assistant_task_action');assert.equal(pause.args.action,'pause');assert.deepEqual(pause.args.owner,owner);assert.equal(pause.args.revision,2);
  button(tree,'Resume task').props.onClick();await tick();tree=h.render();assert.equal(h.calls.filter(call=>call.cmd==='assistant_task_action')[1].args.action,'resume');
});
test('accepting a result requires opening evidence and acknowledging the current revision and each criterion',async()=>{
  const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'ready_for_review',result:'Reviewed result',reviewCriteria:['Tests pass']});let tree=h.render();await tick();tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
  assert.equal(button(tree,'Mark reviewed').props.disabled,true);
  find(tree,node=>node.type==='details'&&text(node).includes('Inspect result, changes and checks')).props.onToggle({currentTarget:{open:true}});tree=h.render();
  find(tree,node=>node.type==='label'&&/I reviewed:\s+Tests pass/.test(text(node))).children.find(node=>node?.type==='input').props.onChange({target:{checked:true}});
  tree=h.render();assert.equal(find(tree,node=>node.type==='label'&&text(node).includes('I opened and reviewed revision')),null);assert.equal(button(tree,'Mark reviewed').props.disabled,false);
  button(tree,'Mark reviewed').props.onClick();await tick();const action=h.calls.find(call=>call.cmd==='assistant_task_action');assert.equal(action.args.action,'review');assert.equal(action.args.revision,2);
});
for(const [status,label,action] of [['running','Cancel task','cancel'],['failed','Retry task','retry'],['proposed','Approve and start','approve']])test(`${label} submits the host-owned task revision`,async()=>{
  const h=harness({taskScopes:[{project,owner}]},{...baseTask,status});let tree=h.render();await tick();tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();assert.equal(button(tree,label).props.disabled,false);button(tree,label).props.onClick();await tick();const call=h.calls.find(call=>call.cmd==='assistant_task_action');assert.equal(call.args.action,action);assert.equal(call.args.taskId,baseTask.id);assert.equal(call.args.revision,baseTask.revision);assert.deepEqual(call.args.owner,owner);if(action==='approve')assert.deepEqual(call.args.destination,baseTask.destination);
});
test('a stopped task that ran offers Reopen, which retries it',async()=>{
  const open=async extra=>{const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'cancelled',...extra});let tree=h.render();await tick();tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();return {h,tree:h.render()};};
  const ran={attempts:[{number:1,runId:'run',status:'cancelled',startedAtMs:1,finishedAtMs:2}]};
  const {h,tree}=await open({...ran,resultData:{...baseTask.resultData,reopenable:true}});
  button(tree,'Reopen task').props.onClick();await tick();
  assert.equal(h.calls.find(call=>call.cmd==='assistant_task_action').args.action,'retry');
  assert.equal(button((await open(ran)).tree,'Reopen task'),null);
  const spent=(await open({...ran,resultData:{...baseTask.resultData,reopenBlocked:true}})).tree;
  assert.equal(button(spent,'Reopen task'),null);assert.ok(find(spent,node=>node.type==='p'&&text(node).includes('reached its spend limit')));
});
for(const changed of [false,true])test(`delegation ${changed?'creates current worker room when saved config changed':'reuses saved worker only with identical complete configuration'}`,async()=>{
  let created=0;const saved=changed?{...profile,access:'read',backend:{kind:'open_ai_compatible',base_url:'http://old.invalid',model:'old'}}:{...profile};
  const h=harness({taskScopes:[{project,owner}],onCreateWorkerThread:async(target,current)=>{created++;assert.deepEqual(current,profile);return 'current-worker-thread';}},null,[{id:'saved-thread',workers:[saved]}]);
  let tree=h.render();await tick();tree=h.render();await button(tree,'Delegate a task').props.onClick();tree=h.render();await tick();tree=h.render();find(tree,node=>node.type==='select'&&node.props['aria-label']==='Worker').props.onChange({target:{value:'worker'}});find(tree,node=>node.type==='textarea'&&node.props['aria-label']==='Task brief').props.onChange({target:{value:'Inspect login'}});tree=h.render();find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();tree=h.render();await tick();
  assert.equal(created,changed?1:0);assert.equal(h.calls.find(call=>call.cmd==='personal_project_delegate_ui').args.destination.threadId,changed?'current-worker-thread':'saved-thread');
});

test('assigned project can be removed before any delegation or task snapshot; host validates final revision',async()=>{
  const saved=[];const h=harness({lane:{assistant:record,name:'Ada',offline:false,configureWorkspace:async input=>saved.push(input)}});
  let tree=h.render();await tick();tree=h.render();button(tree,'Assign projects').props.onClick();tree=h.render();
  const dialog=find(tree,node=>node.props.role==='dialog');const checkbox=find(dialog,node=>node.type==='input'&&node.props.type==='checkbox');
  assert.equal(checkbox.props.checked,true);assert.equal(checkbox.props.disabled,false);checkbox.props.onChange({target:{checked:false}});tree=h.render();
  assert.equal(find(find(tree,node=>node.props.role==='dialog'),node=>node.type==='input'&&node.props.type==='checkbox').props.checked,false);
  find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();
  assert.deepEqual(saved,[{expectedRevision:record.revision,projects:[]}]);assert.ok(!h.calls.some(call=>call.cmd==='assistant_tasks_list'||call.cmd==='personal_project_delegate_ui'));
});

test('fresh discovered folder inside existing grants is assignable before its first coordinator or task',async()=>{
  const qa={hostId:'host',workspaceId:'fresh-qa',cwd:'/Users/tylercaldwell/apex-assistant/fidelity-qa'};
  const saved=[];const h=harness({lane:{assistant:{...record,projects:[],allowedFolders:['/Users/tylercaldwell/apex-assistant']},name:'Fidelity QA',offline:false,configureWorkspace:async input=>saved.push(input)},projects:[],availableProjects:[{project,name:'apex-deck'},{project:qa,name:'fidelity-qa'}]});
  let tree=h.render();await tick();tree=h.render();button(tree,'Assign projects').props.onClick();tree=h.render();
  let dialog=find(tree,node=>node.props.role==='dialog');const outside=find(dialog,node=>node.type==='label'&&text(node).includes('apex-deck'));assert.equal(find(outside,node=>node.type==='input').props.disabled,true);
  const qaLabel=find(dialog,node=>node.type==='label'&&text(node).includes('fidelity-qa'));const checkbox=find(qaLabel,node=>node.type==='input');assert.equal(checkbox.props.disabled,false);checkbox.props.onChange({target:{checked:true}});tree=h.render();
  find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();
  assert.deepEqual(saved,[{expectedRevision:record.revision,projects:[{project:qa,tools:'ask'}]}]);assert.equal(h.calls.length,0);
});

test('unverified candidates remain visible with exact folder failure and cannot be assigned',async()=>{
  const h=harness({lane:{assistant:record,name:'Ada',offline:false,configureWorkspace:async()=>{}},unavailableProjects:[{id:'unavailable-project',name:'fidelity-qa',path:'/work/fidelity-qa',problem:'Folder permission denied.'}]});let tree=h.render();await tick();tree=h.render();button(tree,'Assign projects').props.onClick();tree=h.render();const dialog=find(tree,node=>node.props.role==='dialog');const label=find(dialog,node=>node.type==='label'&&text(node).includes('fidelity-qa'));assert.equal(find(label,node=>node.type==='input').props.disabled,true);assert.match(text(dialog),/Folder permission denied/);
});

test('failed delegated work stays assigned until explicit cancellation, then the project can be removed',async()=>{
  const saved=[];const h=harness({lane:{assistant:record,name:'Ada',offline:false,configureWorkspace:async input=>saved.push(input)},taskScopes:[{project,owner}]},{...baseTask,status:'failed',result:'Git preparation failed.'});let tree=h.render();await tick();tree=h.render();
  button(tree,'Assign projects').props.onClick();tree=h.render();let dialog=find(tree,node=>node.props.role==='dialog');let checkbox=find(dialog,node=>node.type==='input'&&node.props.type==='checkbox');assert.equal(checkbox.props.disabled,true);assert.match(text(dialog),/Finish or cancel active assignments before removing/);
  find(dialog,node=>node.type==='button'&&node.props['aria-label']==='Close dialog').props.onClick();tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();assert.equal(button(tree,'Cancel task').props.disabled,false);button(tree,'Cancel task').props.onClick();await tick();tree=h.render();
  assert.equal(h.calls.find(call=>call.cmd==='assistant_task_action').args.action,'cancel');button(tree,'← Projects').props.onClick();tree=h.render();button(tree,'Assign projects').props.onClick();tree=h.render();dialog=find(tree,node=>node.props.role==='dialog');checkbox=find(dialog,node=>node.type==='input'&&node.props.type==='checkbox');assert.equal(checkbox.props.disabled,false);checkbox.props.onChange({target:{checked:false}});tree=h.render();find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();assert.deepEqual(saved,[{expectedRevision:record.revision,projects:[]}]);
});

test('separate-copy editing mode is sent only after explicit Task access selection',async()=>{
 const h=harness({taskScopes:[{project,owner}],onCreateWorkerThread:async()=> 'new-thread'});let tree=h.render();await tick();tree=h.render();await button(tree,'Delegate a task').props.onClick();tree=h.render();await tick();tree=h.render();const access=find(tree,node=>node.type==='select'&&node.props['aria-label']==='Task access');assert.equal(access.props.value,'read_only');assert.match(text(tree),/can’t edit project files/);access.props.onChange({target:{value:'isolated'}});find(tree,node=>node.type==='select'&&node.props['aria-label']==='Worker').props.onChange({target:{value:'worker'}});find(tree,node=>node.type==='textarea'&&node.props['aria-label']==='Task brief').props.onChange({target:{value:'Edit in a separate copy'}});tree=h.render();assert.match(text(tree),/private copy of this project/);find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();await tick();assert.equal(h.calls.find(call=>call.cmd==='personal_project_delegate_ui').args.mode,'isolated');
});

test('Project tools Off blocks new delegation regardless of read-only default',async()=>{
 const h=harness({lane:{assistant:{...record,projects:[{project,tools:'off'}]},name:'Ada',offline:false},taskScopes:[{project,owner}],onCreateWorkerThread:async()=>{assert.fail('must not create worker');}});let tree=h.render();await tick();tree=h.render();assert.equal(button(tree,'Delegate a task').props.disabled,true);await button(tree,'Delegate a task').props.onClick();tree=h.render();assert.equal(find(tree,node=>node.props.role==='dialog'),null);assert.ok(!h.calls.some(call=>call.cmd==='personal_project_delegate_ui'));
});

test('Assign projects explicitly allows one exact folder without losing the assignment draft',async()=>{
 const outside={project:{...project,workspaceId:'outside',cwd:'/outside/exact'},name:'Outside'};const saves=[];
 const h=harness({availableProjects:[{project,name:'Project'},outside],lane:{assistant:record,name:'Ada',offline:false,configureWorkspace:async input=>saves.push(input)}});
 h.backend.supports=cap=>cap==='assistant_project_folder_grant_v1';
 const originalCall=h.backend.call;h.backend.call=async(cmd,args)=>cmd==='personal_workspace_configure'?(h.calls.push({cmd,args}),{assistant:{...record,revision:4,allowedFolders:[...record.allowedFolders,'/outside/exact']}}):originalCall(cmd,args);
 h.render();let tree=h.render();button(tree,'Assign projects').props.onClick();tree=h.render();
 const row=()=>find(h.render(),node=>node.props.className==='assistant-project-assignment'&&text(node).includes('Outside'));
 assert.equal(find(row(),node=>node.type==='input').props.disabled,true);
 button(row(),'Allow this folder…').props.onClick();assert.match(text(h.render()),/\/outside\/exact/);assert.equal(h.calls.filter(c=>c.cmd==='personal_workspace_configure').length,0);
 button(h.render(),'Cancel folder access').props.onClick();assert.equal(h.calls.filter(c=>c.cmd==='personal_workspace_configure').length,0);
 button(row(),'Allow this folder…').props.onClick();await button(h.render(),'Allow this folder').props.onClick();await tick();tree=h.render();
 assert.deepEqual(h.calls.find(c=>c.cmd==='personal_workspace_configure').args,{assistantId:'assistant',expectedRevision:3,folderGrant:outside.project});
 assert.equal(find(row(),node=>node.type==='input').props.disabled,false);assert.equal(find(row(),node=>node.type==='input').props.checked,false);
 find(row(),node=>node.type==='input').props.onChange({target:{checked:true}});tree=h.render();find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();
 assert.equal(saves[0].expectedRevision,4);assert.deepEqual(saves[0].projects,[{project,tools:'ask'},{project:outside.project,tools:'ask'}]);assert.equal(saves[0].folderGrant,undefined);
});

test('compact mode hides the intro, stats and filter for the Work view',async()=>{
  const h=harness({compact:true});let tree=h.render();await tick();tree=h.render();
  assert.equal(find(tree,node=>node.props?.className==='assistant-project-intro'),null);
  assert.equal(find(tree,node=>node.props?.className==='assistant-project-overview'),null);
  assert.equal(find(tree,node=>node.type==='select'&&node.props['aria-label']==='Projects to show'),null);
  assert.ok(button(tree,'Assign projects'),'actions stay');
});
test('project cards show the folder, not the host id',async()=>{
  const h=harness();let tree=h.render();await tick();tree=h.render();
  const card=find(tree,node=>node.props?.className==='assistant-project-card');
  assert.match(text(card),/\/work\/project/);assert.doesNotMatch(text(card),/host\s*·/);
});
test('focusTask selects that task when Work opens it',async()=>{
  const h=harness({taskScopes:[{project,owner}],focusTask:{project,taskId:'task',nonce:1}},{...baseTask,status:'ready_for_review',result:'Done'});let tree=h.render();await tick();tree=h.render();await tick();tree=h.render();
  assert.match(text(tree),/Inspect result, changes and checks/);
});

test('opening a task from Work resets the previous review and the focus is used once',async()=>{
  const a={...baseTask,id:'a',brief:'Task A',status:'ready_for_review',result:'A',reviewCriteria:['Tests pass']};
  const b={...baseTask,id:'b',brief:'Task B',status:'ready_for_review',result:'B',reviewCriteria:['Tests pass']};
  const handled=[];const h=harness({taskScopes:[{project,owner}],onFocusHandled:()=>handled.push(1)},[a,b]);let tree=h.render();await tick();tree=h.render();
  find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task'&&text(node).includes('Task A')).props.onClick();tree=h.render();
  find(tree,node=>node.type==='details'&&text(node).includes('Inspect result, changes and checks')).props.onToggle({currentTarget:{open:true}});
  find(h.render(),node=>node.type==='label'&&/I reviewed:\s+Tests pass/.test(text(node))).children.find(node=>node?.type==='input').props.onChange({target:{checked:true}});
  tree=h.render();assert.equal(button(tree,'Mark reviewed').props.disabled,false,'A is reviewed');
  h.props.focusTask={project,taskId:'b',nonce:2};h.render();tree=h.render();
  assert.equal(button(tree,'Mark reviewed').props.disabled,true,'B starts unreviewed');
  assert.equal(find(tree,node=>node.type==='label'&&/I reviewed:\s+Tests pass/.test(text(node))).children.find(node=>node?.type==='input').props.checked,false);
  assert.equal(handled.length,1);h.render();assert.equal(handled.length,1,'focus is consumed once');
});

test('a paused worker card says Paused, matching the shared status',async()=>{
  const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'running',desiredState:'paused'});let tree=h.render();await tick();tree=h.render();
  const card=find(tree,node=>node.props?.className==='assistant-project-card');
  assert.doesNotMatch(text(card),/1\s*working/);assert.match(text(find(card,node=>node.props?.className==='assistant-project-status')),/Paused/);
});

test('task detail returns to its actual source and exposes host backed deletion',async()=>{
 const opened=[],back=[],deleted=[];
 const h=harness({taskScopes:[{project,owner}],detailBackLabel:'Work',onDetailChange:value=>opened.push(value),onDetailBack:()=>back.push(1),lane:{assistant:record,name:'Ada',offline:false,taskLifecycle:async(...args)=>deleted.push(args)}},{...baseTask,status:'done',result:'Verified result'});
 let tree=h.render();await tick();tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 assert.ok(button(tree,'← Work')); assert.ok(opened.includes(true));
 button(tree,'Delete').props.onClick();await tick();assert.deepEqual(deleted,[['delete',{source:'delegated',taskId:'task',revision:2}]]);
 button(h.render(),'← Work').props.onClick();assert.deepEqual(back,[1]);
});

test('deleted task details expose restore without execution actions and are absent from project rows',async()=>{
 const restored=[];
 const deleted={...baseTask,status:'cancelled',resultData:{deletedAtMs:2}};
 const h=harness({taskScopes:[{project,owner}],focusTask:{project,taskId:'task',nonce:1},lane:{assistant:record,name:'Ada',offline:false,taskLifecycle:async(...args)=>restored.push(args)}},deleted);
 h.render();await tick();h.render();const tree=h.render();
 assert.ok(button(tree,'Restore'));assert.equal(button(tree,'Resume task'),null);assert.equal(button(tree,'Retry task'),null);assert.equal(button(tree,'Approve and start'),null);
 button(tree,'Restore').props.onClick();await tick();assert.deepEqual(restored,[['restore',{source:'delegated',taskId:'task',revision:2}]]);
});

test('startup failure leads with cause and states execution has not started',async()=>{
 const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'needs_you',attempts:[],result:'Worker failed.',resultData:{startup:{message:'Separate-copy mode is unsupported by this worker.'}}});
 h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 assert.match(text(tree),/Couldn’t start/);assert.match(text(tree),/Separate-copy mode is unsupported/);assert.match(text(tree),/Execution has not started/);assert.equal(button(tree,'Retry task'),null);
});

test('blocked startup checks a revised worker plan before a separate explicit approval',async()=>{
 const h=harness({taskScopes:[{project,owner}],onCreateWorkerThread:async()=> 'supported-thread'},{...baseTask,status:'needs_you',attempts:[],resultData:{startup:{message:'Unsupported worker'}}});
 h.backend.supports=cap=>cap==='assistant_task_revise_startup_v1';
 h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 const select=find(tree,node=>node.type==='select'&&node.props['aria-label']==='Revised task worker');assert.ok(select);select.props.onChange({target:{value:'worker'}});
 button(h.render(),'Check revised plan').props.onClick();await tick();
 const action=h.calls.find(call=>call.cmd==='assistant_task_action');assert.equal(action.args.action,'revise_startup');assert.equal(action.args.taskId,'task');assert.equal(action.args.revision,2);assert.equal(action.args.mode,'read_only');assert.deepEqual(action.args.destination,{threadId:'supported-thread',workers:['worker'],newThread:false});
 assert.ok(!h.calls.some(call=>call.args?.action==='approve'),'checking the plan must not approve or start it');
});

for(const [status,resultData] of [
 ['needs_you',{startup:{message:'Unsupported worker'}}],
 ['proposed',{startupPreflight:{configuration:'validated'}}],
])test(`new-thread ${status} task withholds unsupported startup revision options`,async()=>{
 const h=harness({taskScopes:[{project,owner}],onCreateWorkerThread:async()=>{assert.fail('new-thread startup revision must not create a saved chat');}},{...baseTask,status,attempts:[],destination:{threadId:null,workers:['worker'],newThread:true,newThreadTitle:'Delegated work'},resultData});
 h.backend.supports=cap=>cap==='assistant_task_revise_startup_v1';
 h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 assert.equal(find(tree,node=>node.type==='select'&&node.props['aria-label']==='Revised task worker'),null);
 assert.equal(button(tree,'Check revised plan'),null);
 assert.doesNotMatch(text(tree),/Choose a configured worker and check the revised plan/);
 assert.ok(find(tree,node=>node.type==='summary'&&text(node)==='Startup diagnostics'));
 assert.ok(button(tree,'Cancel task'));
 assert.equal(h.calls.some(call=>call.cmd==='assistant_task_action'),false);
});

test('editable acceptance requires separate Changes and Checks inspection and exact revision confirmation',async()=>{
 const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'ready_for_review',mode:'isolated',result:'Code result',reviewCriteria:[],resultData:{reviewDiff:'diff',checkResults:[{success:true}]}});
 h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 find(tree,node=>node.type==='details'&&text(node).includes('Inspect result, changes and checks')).props.onToggle({currentTarget:{open:true}});tree=h.render();
 assert.equal(button(tree,'Accept changes').props.disabled,true);
 find(tree,node=>node.type==='details'&&node.children[0]?.type==='summary'&&text(node.children[0])==='Changes').props.onToggle({currentTarget:{open:true}});
 find(tree,node=>node.type==='details'&&node.children[0]?.type==='summary'&&text(node.children[0])==='Checks').props.onToggle({currentTarget:{open:true}});tree=h.render();assert.equal(button(tree,'Accept changes').props.disabled,false);
 const previous=globalThis.window;try {globalThis.window={confirm:()=>false};button(tree,'Accept changes').props.onClick();await tick();assert.equal(h.calls.some(call=>call.cmd==='assistant_task_action'),false);let prompt='';globalThis.window.confirm=text=>(prompt=text,true);button(h.render(),'Accept changes').props.onClick();await tick();assert.match(prompt,/revision 2/);assert.equal(h.calls.find(call=>call.cmd==='assistant_task_action').args.revision,2);}finally{globalThis.window=previous;}
});

test('keeping a worker conversation in sidebar is an explicit exact-thread action',async()=>{
 const kept=[];const h=harness({taskScopes:[{project,owner}],onKeepThread:(...args)=>kept.push(args)},{...baseTask,executionThreadId:'exact-worker'});
 h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 assert.deepEqual(kept,[]);button(tree,'Keep conversation in sidebar').props.onClick();assert.deepEqual(kept,[[project,'exact-worker']]);
});

test('offline detail keeps the cached task and disables host actions',async()=>{
 const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'ready_for_review',result:'Cached worker result'});h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 h.props.lane={...h.props.lane,offline:true};h.render();await tick();tree=h.render();assert.match(text(tree),/Cached worker result/);assert.equal(button(tree,'Cancel task').props.disabled,true);
});

test('task questions and approvals stay in the detail with exact worker request identities',async()=>{
 const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'needs_you',executionThreadId:'execution',resultData:{pendingQuestions:[{request:'question-1',questions:[{header:'Target',question:'Which target?',options:[{label:'Staging'}],multi_select:false}]}],pendingApprovals:[{request:'approval-1',action:{title:'Run check',detail:'Run the selected test command'}}]}});
 h.backend.roomAnswer=async(...args)=>h.calls.push({cmd:'room_answer',args});h.backend.roomDecide=async(...args)=>h.calls.push({cmd:'room_decide',args});
 h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 assert.match(text(tree),/Which target\?/);assert.match(text(tree),/Run the selected test command/);
 assert.equal(button(tree,'Send answers').props.disabled,true);
 find(tree,node=>node.type==='input'&&node.props['aria-label']==='Your answer 1').props.onChange({target:{value:'Staging'}});tree=h.render();assert.equal(button(tree,'Send answers').props.disabled,false);button(tree,'Send answers').props.onClick();await tick();assert.deepEqual(h.calls.find(call=>call.cmd==='room_answer').args,['execution','question-1',[['Staging']]]);
 button(h.render(),'Approve this action').props.onClick();await tick();assert.deepEqual(h.calls.find(call=>call.cmd==='room_decide').args,['execution','approval-1',true,false]);
});

test('a stale task revision cannot approve an old worker request',async()=>{
 const task={...baseTask,status:'needs_you',executionThreadId:'execution',resultData:{pendingApprovals:[{request:'approval-1',action:{title:'Run check',detail:'Run the selected test command'}}]}};
 const h=harness({taskScopes:[{project,owner}]},task);let decisions=0;h.backend.roomDecide=async()=>decisions++;
 h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 h.backend.call=async()=>({project,workspaceId:'workspace',tasks:[{...task,revision:3}],routingThreads:[],executions:[],revision:2});
 button(tree,'Approve this action').props.onClick();await tick();assert.equal(decisions,0);assert.match(text(h.render()),/changed.*Refresh before responding/);
});

test('direct delegation reviews one durable task immediately and only explicit Approve and start executes it',async()=>{
 const opened=[];const h=harness({onDetailChange:open=>opened.push(open),taskScopes:[{project,owner}],onCreateWorkerThread:async()=> 'chosen-worker'});
 const original=h.backend.call;let proposed=null;
 h.backend.call=async(cmd,args)=>{
  if(cmd==='personal_project_delegate_ui'){h.calls.push({cmd,args});proposed={...baseTask,id:'direct-human',status:'proposed',brief:args.brief,originalRequest:args.brief,reviewCriteria:args.reviewCriteria,mode:args.mode,destination:args.destination};return {taskId:proposed.id,status:'proposed'};}
  if(cmd==='assistant_tasks_list'&&proposed){h.calls.push({cmd,args});return {project,workspaceId:'workspace',tasks:[proposed],routingThreads:[],executions:[],revision:2};}
  if(cmd==='assistant_task_action'){h.calls.push({cmd,args});return {...proposed,status:'queued',revision:3};}
  return original(cmd,args);
 };
 h.render();await tick();let tree=h.render();await button(tree,'Delegate a task').props.onClick();h.render();await tick();tree=h.render();
 find(tree,node=>node.type==='select'&&node.props['aria-label']==='Worker').props.onChange({target:{value:'worker'}});find(tree,node=>node.type==='textarea'&&node.props['aria-label']==='Task brief').props.onChange({target:{value:'Inspect auth without edits'}});tree=h.render();
 assert.ok(button(tree,'Review plan'));find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();tree=h.render();
 assert.equal(find(tree,node=>node.props.role==='dialog'),null);assert.ok(opened.includes(true));assert.ok(find(tree,node=>node.type==='article'&&node.props.className==='assistant-project-detail'));assert.match(text(tree),/Inspect auth without edits/);assert.match(text(tree),/\/work\/project/);assert.ok(button(tree,'Approve and start'));
 assert.equal(h.calls.filter(call=>call.cmd==='personal_project_delegate_ui').length,1);assert.equal(h.calls.some(call=>call.cmd==='assistant_task_action'),false);
 button(tree,'Approve and start').props.onClick();await tick();assert.equal(h.calls.find(call=>call.cmd==='assistant_task_action').args.taskId,'direct-human');assert.equal(h.calls.find(call=>call.cmd==='assistant_task_action').args.action,'approve');
});

test('failed direct plan preparation keeps the delegation draft and does not execute',async()=>{
 const h=harness({taskScopes:[{project,owner}],onCreateWorkerThread:async()=> 'chosen-worker'});const original=h.backend.call;
 h.backend.call=async(cmd,args)=>{if(cmd==='personal_project_delegate_ui'){h.calls.push({cmd,args});throw new Error('Worker configuration unavailable.');}return original(cmd,args);};
 h.render();await tick();let tree=h.render();await button(tree,'Delegate a task').props.onClick();h.render();await tick();tree=h.render();
 find(tree,node=>node.type==='select'&&node.props['aria-label']==='Worker').props.onChange({target:{value:'worker'}});find(tree,node=>node.type==='textarea'&&node.props['aria-label']==='Task brief').props.onChange({target:{value:'Retain my task draft'}});tree=h.render();find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();tree=h.render();
 assert.ok(find(tree,node=>node.props.role==='dialog'));assert.equal(find(tree,node=>node.type==='textarea'&&node.props['aria-label']==='Task brief').props.value,'Retain my task draft');assert.equal(find(tree,node=>node.type==='select'&&node.props['aria-label']==='Worker').props.value,'worker');assert.match(text(tree),/Worker configuration unavailable/);assert.equal(h.calls.some(call=>call.cmd==='assistant_task_action'),false);
});

test('a lost plan read keeps the draft and retry reopens the same durable proposal and worker chat',async()=>{
 let created=0,saved=null,failRead=true;const h=harness({taskScopes:[{project,owner}],onCreateWorkerThread:async()=>{created++;return 'only-worker-thread';}});const original=h.backend.call;
 h.backend.call=async(cmd,args)=>{
  if(cmd==='personal_project_delegate_ui'){h.calls.push({cmd,args});saved??={...baseTask,id:'saved-once',status:'proposed',brief:args.brief,originalRequest:args.brief,destination:args.destination,mode:args.mode};return {taskId:saved.id,status:'proposed'};}
  if(cmd==='assistant_tasks_list'&&saved){h.calls.push({cmd,args});if(failRead){failRead=false;throw new Error('Plan saved; snapshot unavailable.');}return {project,workspaceId:'workspace',tasks:[saved],routingThreads:[],executions:[],revision:2};}
  return original(cmd,args);
 };
 h.render();await tick();let tree=h.render();await button(tree,'Delegate a task').props.onClick();h.render();await tick();tree=h.render();find(tree,node=>node.type==='select'&&node.props['aria-label']==='Worker').props.onChange({target:{value:'worker'}});find(tree,node=>node.type==='textarea'&&node.props['aria-label']==='Task brief').props.onChange({target:{value:'Keep the saved scope'}});tree=h.render();find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();tree=h.render();
 assert.ok(find(tree,node=>node.props.role==='dialog'));assert.equal(find(tree,node=>node.type==='textarea'&&node.props['aria-label']==='Task brief').props.value,'Keep the saved scope');assert.match(text(tree),/snapshot unavailable/);
 find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();tree=h.render();assert.ok(button(tree,'Approve and start'));assert.equal(created,1);
 const proposals=h.calls.filter(call=>call.cmd==='personal_project_delegate_ui');assert.equal(proposals.length,2);assert.equal(proposals[0].args.delegationId,proposals[1].args.delegationId);assert.equal(proposals[1].args.destination.threadId,'only-worker-thread');assert.equal(h.calls.some(call=>call.cmd==='assistant_task_action'),false);
});

test('task detail has a compact header and one primary action with secondary controls disclosed',async()=>{
 const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'proposed'});h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 const header=find(tree,node=>node.props.className==='assistant-task-heading');assert.ok(header);assert.ok(find(header,node=>node.type==='h2'));assert.ok(find(tree,node=>node.props.className==='assistant-task-back'));
 const actions=find(tree,node=>node.type==='details'&&node.props.className==='assistant-task-actions-menu');assert.ok(actions);assert.ok(button(actions,'Pause task'));assert.ok(button(actions,'Dismiss proposal'));assert.equal(button(actions,'Approve and start'),null);
 assert.equal(find(tree,node=>node.props['aria-label']==='Task plan').children.some(node=>node?.type==='p'&&text(node)===baseTask.brief),false);
});

test('review result renders one result body before evidence and secondary project knowledge',async()=>{
 const result='Unique finished report body';const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'ready_for_review',result});h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 assert.equal(text(tree).split(result).length-1,1);assert.ok(find(tree,node=>node.type==='button'&&text(node)==='Mark reviewed'&&node.props.className==='primary assistant-task-primary'));
});

test('blocked startup shows one human reason with the saved worker name and keeps raw data in diagnostics',async()=>{
 const reason='The current adapter cannot establish isolated folder trust.';
 const h=harness({taskScopes:[{project,owner}]},{...baseTask,status:'needs_you',result:`Task startup needs you. worker: ${reason}`,resultData:{startup:{message:`Task startup needs you. worker: ${reason}`,workers:[{needsYou:{profile_id:'worker',detail:reason}}]}}});h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 const startup=find(tree,node=>node.type==='section'&&node.props.className==='assistant-project-outcome');assert.ok(startup.children.some(node=>node?.type==='p'&&text(node)===`Codex: ${reason}`));assert.equal(find(tree,node=>node.props.className==='assistant-task-result-body'),null);
});


test('failed startup preflight retries the same exact worker room without creating duplicate chats',async()=>{
 let created=0,attempt=0;
 const h=harness({taskScopes:[{project,owner}],onCreateWorkerThread:async()=> `retry-worker-${++created}`},{...baseTask,status:'needs_you',attempts:[],resultData:{startup:{message:'Unsupported worker'}}});
 h.backend.supports=cap=>cap==='assistant_task_revise_startup_v1';
 const call=h.backend.call;h.backend.call=async(cmd,args)=>{if(cmd==='assistant_task_action'&&args.action==='revise_startup'){h.calls.push({cmd,args});if(++attempt===1)throw new Error('Worker temporarily unavailable');return {...baseTask,status:'proposed',revision:3};}return call(cmd,args);};
 h.render();await tick();let tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();tree=h.render();
 find(tree,node=>node.type==='select'&&node.props['aria-label']==='Revised task worker').props.onChange({target:{value:'worker'}});
 button(h.render(),'Check revised plan').props.onClick();await tick();assert.match(text(h.render()),/Worker temporarily unavailable/);
 button(h.render(),'Check revised plan').props.onClick();await tick();
 assert.equal(created,1,'a failed preflight does not create another worker chat');
 const attempts=h.calls.filter(call=>call.cmd==='assistant_task_action');assert.equal(attempts.length,2);assert.deepEqual(attempts[1].args,attempts[0].args,'same task revision and exact destination on retry');
 assert.ok(!attempts.some(call=>call.args.action==='approve'));
});

test('compact project management shows connection and access without repeating Work tasks or boilerplate',async()=>{
 const h=harness({compact:true,taskScopes:[{project,owner}],lane:{assistant:record,name:'Ada',offline:false,configureWorkspace:async()=>{}}},[{...baseTask,id:'active',brief:'Active task'}, {...baseTask,id:'done',brief:'Finished task',status:'done'}]);h.render();await tick();const tree=h.render();
 assert.equal(find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task'),null);assert.doesNotMatch(text(tree),/Finished task|No project goal recorded|No active assignments|Completed and previous assignments/);assert.match(text(tree),/Connected/);assert.match(text(tree),/Ask first/);assert.match(text(tree),/\/work\/project/);assert.ok(button(tree,'Assign projects'));assert.ok(button(tree,'Manage access'));assert.equal(find(tree,node=>node.props.className==='assistant-project-job'),null);
 assert.doesNotMatch(text(tree),/Active task|Watchdog on|Waiting for approval|Delegate a task/);
 button(tree,'Manage access').props.onClick();
 const assignment=find(h.render(),node=>node.props.className==='assistant-project-assignment');
 assert.equal(find(assignment,node=>node.type==='input'&&node.props.type==='checkbox').props.disabled,true);

});

test('creation requests open the normal modal while management is collapsed, once across rerender and remount',async()=>{
 let ensured=0;const h=harness({compact:true,managementOpen:false,onEnsureCoordinator:async()=>{ensured++;return {project,owner};}});
 h.render();await tick();let tree=h.render();assert.equal(find(tree,node=>node.props.className==='assistant-project-management').props.hidden,true);assert.equal(find(tree,node=>node.props.role==='dialog'),null);
 h.props.newTaskRequest=1001;h.render();await tick();tree=h.render();assert.ok(find(tree,node=>node.props.role==='dialog'));assert.equal(ensured,1);
 button(tree,'Review plan');find(tree,node=>node.type==='button'&&node.props['aria-label']==='Close dialog').props.onClick();h.render();h.render();assert.equal(ensured,1);assert.equal(find(h.render(),node=>node.props.role==='dialog'),null);
 h.remount();h.render();await tick();tree=h.render();assert.equal(ensured,1);assert.equal(find(tree,node=>node.props.role==='dialog'),null);
 h.props.newTaskRequest=1002;h.render();await tick();tree=h.render();assert.equal(ensured,2);assert.ok(find(tree,node=>node.props.role==='dialog'));
});

test('a focused task detail stays visible when compact project management is closed',async()=>{
 const h=harness({compact:true,managementOpen:false,taskScopes:[{project,owner}],focusTask:{project,taskId:'task',nonce:42}},{...baseTask,status:'proposed'});h.render();await tick();h.render();const tree=h.render();
 assert.ok(find(tree,node=>node.type==='article'&&node.props.className==='assistant-project-detail'));assert.ok(button(tree,'Approve and start'));assert.equal(find(tree,node=>node.props.className==='assistant-project-card'),null);
});

test('mounting with an already existing creation nonce does not invent a fresh click',async()=>{
 let ensured=0;const h=harness({compact:true,managementOpen:false,newTaskRequest:2001,onEnsureCoordinator:async()=>{ensured++;return {project,owner};}});h.render();await tick();let tree=h.render();assert.equal(ensured,0);assert.equal(find(tree,node=>node.props.role==='dialog'),null);
 h.props.newTaskRequest=2002;h.render();await tick();tree=h.render();assert.equal(ensured,1);assert.ok(find(tree,node=>node.props.role==='dialog'));
});

function watchHarness(extra={},initialTask=null,start=null){
  const h=harness({compact:true,...extra},initialTask);let monitor=start;const call=h.backend.call;
  h.backend.supports=capability=>capability==='monitor_watch_v1';
  h.backend.call=async(cmd,args)=>{
    if(cmd==='monitor_get'){h.calls.push({cmd,args});return monitor;}
    if(cmd==='monitor_watch_save'){h.calls.push({cmd,args});monitor={...monitor,checksOff:false,paused:false,profileId:args.profile.id,responsibility:args.text,watchRevision:monitor.watchRevision+1};return monitor;}
    if(cmd==='monitor_watch_stop'){h.calls.push({cmd,args});monitor={...monitor,checksOff:true,paused:true,watchRevision:monitor.watchRevision+1};return monitor;}
    return call(cmd,args);
  };
  return {...h,connect(){monitor={workspaceId:'workspace',cwd:'/work/project',hostId:'route-host',conversationId:'monitor',profileId:'',responsibility:'',checksOff:true,paused:true,watchRevision:0,threads:[],files:[]};}};
}
const dialogOf=tree=>find(tree,node=>node.type?.name==='AssistantWatchDialog');
const settings={text:'Keep it on track',files:[],threads:[],profile};
const settle=async h=>{let tree=h.render();for(let i=0;i<4;i++){await tick();tree=h.render();}return tree;};
test('compact project settings ignore delegated work, detail and creation requests without changing the watch',async()=>{
  let ensured=0;
  const h=watchHarness({managementOpen:true,taskScopes:[{project,owner}],focusTask:{project,taskId:'task',nonce:42},
    delegateRequest:5,onEnsureCoordinator:async()=>{ensured++;return {project,owner};}},baseTask);
  await settle(h);
  h.props.newTaskRequest=3002;
  const tree=await settle(h);
  assert.match(text(tree),/Not watching/);
  assert.ok(button(tree,'Watch project'));
  assert.equal(button(tree,'Delegate a task'),null);
  assert.equal(find(tree,node=>node.props.role==='dialog'||node.props.className==='assistant-project-detail'),null);
  assert.equal(ensured,0);
  assert.equal(h.calls.some(call=>['monitor_watch_save','monitor_assign','personal_project_delegate_ui'].includes(call.cmd)),false);
});
test('Start watching connects a new project, then saves with the fresh watch revision and start on',async()=>{
  const seen=[];const h=watchHarness({onEnsureCoordinator:async()=>{h.connect();return {project,owner};},onWatchChanged:monitor=>seen.push(monitor)});
  let tree=await settle(h);await button(tree,'Watch project').props.onClick();tree=await settle(h);
  assert.equal(dialogOf(tree).props.monitor,null);
  assert.equal(h.calls.some(call=>call.cmd==='monitor_watch_save'),false,'opening the form changes nothing');
  dialogOf(tree).props.onSubmit(settings);tree=await settle(h);
  const save=h.calls.find(call=>call.cmd==='monitor_watch_save');
  assert.equal(save.args.start,true);assert.equal(save.args.watchRevision,0);assert.equal(save.args.conversationId,'monitor');assert.equal(save.args.text,'Keep it on track');
  assert.equal(dialogOf(tree),null);assert.match(text(tree),/Watching · Codex/);assert.ok(button(tree,'Watch settings'));assert.equal(seen.length,1);
});
test('a form opened with no coordinator refuses to overwrite watching set up meanwhile',async()=>{
  const h=watchHarness({onEnsureCoordinator:async()=>{h.connect();await h.backend.call('monitor_watch_save',{text:'Elsewhere',profile});h.calls.length=0;return {project,owner};}});
  let tree=await settle(h);await button(tree,'Watch project').props.onClick();tree=await settle(h);
  dialogOf(tree).props.onSubmit(settings);tree=await settle(h);
  assert.equal(h.calls.some(call=>call.cmd==='monitor_watch_save'),false);
  assert.ok(dialogOf(tree),'the form stays open');assert.match(dialogOf(tree).props.error,/changed since this form opened/);
});
test('saving a watched project keeps checks as they are and Stop watching leaves its job alone',async()=>{
  const live={workspaceId:'workspace',cwd:'/work/project',hostId:'route-host',conversationId:'monitor',profileId:'worker',responsibility:'Old duty',checksOff:false,paused:false,watchRevision:7,threads:[],files:[]};
  const h=watchHarness({taskScopes:[{project,owner}]},baseTask,live);
  let tree=await settle(h);assert.doesNotMatch(text(tree),/Inspect login|Watchdog on/);
  await button(tree,'Watch settings').props.onClick();tree=await settle(h);
  dialogOf(tree).props.onSubmit(settings);tree=await settle(h);
  const save=h.calls.find(call=>call.cmd==='monitor_watch_save');assert.equal(save.args.start,false);assert.equal(save.args.watchRevision,7);
  await button(tree,'Watch settings').props.onClick();tree=await settle(h);
  dialogOf(tree).props.onStop();tree=await settle(h);
  assert.ok(h.calls.some(call=>call.cmd==='monitor_watch_stop'));
  assert.equal(h.calls.some(call=>call.cmd==='assistant_task_action'),false,'stopping sends the job nothing');
  assert.match(text(tree),/Not watching/);assert.match(text(tree),/Checks are off/);assert.doesNotMatch(text(tree),/Inspect login|Running jobs/);
});
test('a stopped project starts again only through the form, with its kept settings',async()=>{
  const stopped={workspaceId:'workspace',cwd:'/work/project',hostId:'route-host',conversationId:'monitor',profileId:'worker',responsibility:'Old duty',checksOff:true,paused:true,watchRevision:3,threads:[],files:[]};
  const h=watchHarness({},null,stopped);let tree=await settle(h);assert.ok(button(tree,'Watch project'));
  await button(tree,'Watch project').props.onClick();tree=await settle(h);
  dialogOf(tree).props.onSubmit(settings);await settle(h);
  assert.equal(h.calls.find(call=>call.cmd==='monitor_watch_save').args.start,true);
});
test('a host without the watch capability offers no Watch button',async()=>{
  const h=harness({compact:true});const tree=await settle(h);
  assert.equal(button(tree,'Watch project'),null);assert.equal(h.calls.some(call=>call.cmd==='monitor_get'),false);
});
test('the generic project manager still handles an explicit delegation request once',async()=>{
  let handled=0;const h=harness({compact:false,delegateRequest:5,onDelegateHandled:()=>{handled++;h.props.delegateRequest=null;},onEnsureCoordinator:async()=>({project,owner})});
  const tree=await settle(h);assert.equal(handled,1);assert.ok(find(tree,node=>node.props.role==='dialog'));
});
test('job rows say what is running, what waits for approval and what the Watchdog covers',()=>{
  const attempts=[{startedAtMs:1000}];
  assert.deepEqual(model.projectJobState({status:'proposed',attempts:[]},0),{state:'Waiting for approval',detail:'Not started'});
  assert.deepEqual(model.projectJobState({status:'running',desiredState:'running',attempts},1000+3*60000+5),{state:'Running · 3m',detail:'Watchdog on'});
  assert.deepEqual(model.projectJobState({status:'running',desiredState:'running',attempts},1000+65*60000),{state:'Running · 1h 5m',detail:'Watchdog on'});
  assert.equal(model.projectJobState({status:'running',desiredState:'paused',attempts},1000).detail,'');
  assert.equal(model.projectJobState({status:'needs_you',attempts},1000).detail,'');
});
test('Assign projects lists assignments Deck no longer knows so they can be removed',async()=>{
  const gone={hostId:'host',workspaceId:'deleted',cwd:'/work/watchdog-test'};
  const saved=[];const h=harness({lane:{assistant:{...record,projects:[{project,tools:'ask'},{project:gone,tools:'full'}]},name:'Ada',offline:false,configureWorkspace:async input=>saved.push(input)}});
  let tree=h.render();await tick();tree=h.render();button(tree,'Assign projects').props.onClick();tree=h.render();
  const dialog=find(tree,node=>node.props.role==='dialog');assert.match(text(dialog),/watchdog-test\s+is no longer in Deck/);
  const label=find(dialog,node=>node.type==='label'&&text(node).includes('watchdog-test'));const checkbox=find(label,node=>node.type==='input');
  assert.equal(checkbox.props.checked,true);assert.equal(checkbox.props.disabled,false);checkbox.props.onChange({target:{checked:false}});tree=h.render();
  find(tree,node=>node.type==='form').props.onSubmit({preventDefault(){}});await tick();
  assert.deepEqual(saved,[{expectedRevision:record.revision,projects:[{project,tools:'ask'}]}]);
});

for(const status of ['failed','interrupted'])test(`an archived ${status} task offers no Retry, Resume or Cancel, and an unarchived one keeps them`,async()=>{
  const open=async extra=>{const h=harness({taskScopes:[{project,owner}]},{...baseTask,status,mode:'isolated',executionThreadId:'thread',...extra});let tree=h.render();await tick();tree=h.render();find(tree,node=>node.type==='button'&&node.props.className==='assistant-project-task').props.onClick();return h.render();};
  let tree=await open({});
  assert.ok(button(tree,'Retry task'));assert.ok(button(tree,'Cancel task'));
  assert.ok(button(await open({desiredState:'paused'}),'Resume task'));
  tree=await open({desiredState:'paused',resultData:{archivedAtMs:5}});
  for(const label of ['Retry task','Resume task','Cancel task'])assert.equal(button(tree,label),null,label);
  assert.ok(button(tree,'Open worker thread'));assert.ok(button(tree,'Delete'));
});
