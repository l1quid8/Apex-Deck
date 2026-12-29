import { desktopActionLimits } from "../src/alfred/desktopActions.ts";
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import React from 'react';
import { transform } from 'sucrase';
import { projectIdentityKey } from '../src/assistantIdentity.ts';
import { workspaceTaskHostMatches, guardWorkspaceTaskBackend } from '../src/workspaceTasks.ts';
const source=await fs.readFile(new URL('../src/WorkspaceTaskDetails.tsx',import.meta.url),'utf8');
const code=transform(source.replace(/^import .*;\n/gm,'').replace(/export (function|const)/g,'$1'),{transforms:['typescript','jsx'],jsxRuntime:'classic'}).code;
const project={hostId:'host',workspaceId:'project',cwd:'/project'};
const record={id:'assistant',hostId:'host',name:'Alfred',revision:2,projects:[{project,tools:'full'}]};
const row={key:'task',source:'project',taskId:'task',owner:{...project,conversationId:'monitor'},project,assistant:{hostId:'host',assistantId:'assistant'},verifiedHostId:'host',routeHostId:'phone-route',offline:false};
const backend={supports:()=>false,host:{connection:{get:()=>({status:{kind:'connected',hostId:'host'}})}}};
test('portable task notebook opens the assigned project locally and returns to the detail',()=>{
 const state=[record];let index=0;
 const useState=initial=>{const slot=index++;if(!(slot in state))state[slot]=initial;return[state[slot],value=>{state[slot]=value;}];};
 const Projects=()=>null, Notebook=()=>null;
 const Component=new Function('React','useState','useMemo','useEffect','AssistantProjects','ProjectMemoryPanel','workspaceTaskHostMatches','guardWorkspaceTaskBackend','projectIdentityKey','PROJECT_MEMORY_CAPABILITY','desktopActionLimits',`${code};return WorkspaceTaskDetails;`)(React,useState,fn=>fn(),()=>{},Projects,Notebook,workspaceTaskHostMatches,guardWorkspaceTaskBackend,projectIdentityKey,'assistant_project_memory_v1',desktopActionLimits);
 const render=()=>{index=0;return Component({row,backend,profiles:[]});};
 const detail=render();assert.equal(typeof detail.props.onOpenNotebook,'function');detail.props.onFocusHandled();detail.props.onOpenNotebook(project);
 const notebook=render();const children=React.Children.toArray(notebook.props.children);
 const panel=children.find(child=>child.type===Notebook);assert.ok(panel);assert.deepEqual(panel.props.selectedProject,project);assert.equal(panel.props.lane.assistant,record);
 children.find(child=>child.type==='button').props.onClick();const restored=render();assert.equal(restored.type,Projects);assert.equal(restored.props.focusTask.taskId,row.taskId);
});
test('phone task callback adapters retain row and project identity for notebook and keep',async()=>{
 const phone=await fs.readFile(new URL('../src/phone/PhoneTasks.tsx',import.meta.url),'utf8');
 const compiled=transform(phone.replace(/^import .*;\n/gm,'').replace('export function','function'),{transforms:['typescript','jsx'],jsxRuntime:'classic'}).code;
 const Component=new Function('React','WorkspaceTasks','WorkspaceTaskDetails',`${compiled};return PhoneTasks;`)(React,()=>null,()=>null);
 const profiles=[{id:'route-worker'}];
 const calls=[];const tree=Component({rows:[row],problems:[],covered:false,backendForRow:()=>backend,profilesForHost:id=>id===row.routeHostId?profiles:[],panes:[],onOpenThread:()=>{},onKeepThread:(...args)=>calls.push(['keep',...args]),onOpenNotebook:(...args)=>calls.push(['notebook',...args])});
 const detail=tree.props.children.props.renderDetail(row).props.children[1];
 assert.equal(detail.props.profiles,profiles);
 detail.props.onKeepThread(project,'worker');detail.props.onOpenNotebook(project);
 assert.deepEqual(calls,[['keep',row,project,'worker'],['notebook',row,project]]);
});
test('popout task actions use owner IPC and shared quick add receives linked targets',async()=>{
 const source=await fs.readFile(new URL('../src/PopoutApp.tsx',import.meta.url),'utf8');
 const compiled=transform(source.slice(source.indexOf('function TabBody(')),{transforms:['typescript','jsx'],jsxRuntime:'classic'}).code;
 const List=()=>null, Detail=()=>null;
 const Component=new Function('React','WorkspaceTasks','WorkspaceTaskDetails','projectIdentityKey','assistantIdentityKey',`${compiled};return TabBody;`)(React,List,Detail,projectIdentityKey,ref=>JSON.stringify(ref));
 const calls=[];const create=async(...args)=>{calls.push(['create',...args]);return 'new-worker';};
 const tree=Component({snapshot:{tabKind:'tasks'},backend,taskRows:[row],taskProblems:[],bundle:{profiles:[{id:'worker'}]},send:action=>calls.push(action),createTaskWorker:create});
 assert.equal(tree.props.profiles[0].id,'worker');assert.deepEqual(tree.props.delegationTargets,[{assistant:row.assistant,project,name:row.projectName}]);
 assert.equal(await tree.props.onCreateWorkerThread(project,{id:'worker'},row.assistant),'new-worker');
 const detail=tree.props.renderDetail(row);
 detail.props.onOpenProject(project);detail.props.onKeepThread(project,'worker');detail.props.onOpenThread('worker');
 assert.deepEqual(calls.slice(1),[{type:'task-open-project',project},{type:'task-keep-thread',project,id:'worker'},{type:'task-open-thread',project,id:'worker'}]);
 assert.equal(await detail.props.onCreateWorkerThread(project,{id:'worker'}),'new-worker');
});
test('popout worker creation waits for the owner receipt and propagates failures',async()=>{
 const {createForkChannel}=await import('../src/popoutModel.ts');
 const source=await fs.readFile(new URL('../src/PopoutApp.tsx',import.meta.url),'utf8');
 const fragment=source.slice(source.indexOf('  const createTaskWorker:'),source.indexOf('  /** Saved Agents go back'));
 const compiled=transform(fragment,{transforms:['typescript']}).code;
 const channel=createForkChannel();const sent=[];const timers=[];
 const create=new Function('taskWorkers','send','setTimeout','clearTimeout',`${compiled};return createTaskWorker;`)({current:channel},action=>sent.push(action),callback=>{timers.push(callback);return timers.length;},()=>{});
 const pending=create(project,{id:'worker'},row.assistant);
 assert.equal(channel.pendingCount(),1);assert.equal(sent[0].type,'task-create-worker');assert.equal(sent[0].assistant,row.assistant);
 channel.settle({requestId:sent[0].requestId,title:'saved-thread'});assert.equal(await pending,'saved-thread');
 const failed=create(project,{id:'worker'},row.assistant);channel.settle({requestId:sent[1].requestId,error:'Project machine is offline.'});await assert.rejects(failed,/offline/);
 const empty=create(project,{id:'worker'},row.assistant);channel.settle({requestId:sent[2].requestId,title:''});await assert.rejects(empty,/no saved worker thread/);
 const timeout=create(project,{id:'worker'},row.assistant);timers.at(-1)();await assert.rejects(timeout,/did not confirm/);
});
test('popout quick add keeps supplied empty-assistant sources and empty-project bindings',async()=>{
 const source=await fs.readFile(new URL('../src/PopoutApp.tsx',import.meta.url),'utf8');
 const compiled=transform(source.slice(source.indexOf('function TabBody(')),{transforms:['typescript','jsx'],jsxRuntime:'classic'}).code;
 const Component=new Function('React','WorkspaceTasks','WorkspaceTaskDetails','projectIdentityKey','assistantIdentityKey',`${compiled};return TabBody;`)(React,()=>null,()=>null,projectIdentityKey,ref=>JSON.stringify(ref));
 const sources=[{assistant:row.assistant,name:'Alfred',tasks:[],revision:2,offline:false,observedAt:10,routeHostId:'local'}];
 const targets=[{assistant:row.assistant,project,name:'Empty project'}];
 const props={snapshot:{tabKind:'tasks'},backend,taskRows:[],taskProblems:[],bundle:{profiles:[]},taskPersonalSources:sources,taskDelegationTargets:targets};
 const tree=Component(props);assert.equal(tree.props.personalSources,sources);assert.equal(tree.props.delegationTargets,targets);
 const cleared=Component({...props,taskRows:[row],taskPersonalSources:[],taskDelegationTargets:[]});
 assert.deepEqual(cleared.props.personalSources,[]);assert.deepEqual(cleared.props.delegationTargets,[]);
});

test('remote desktop schedule review remains available with checked decisions, while cancellation stays local', () => {
  const Detail = new Function('React', 'useState', code + ';return WorkspaceScheduleDetail;')(React, value => [value, () => {}]);
  const schedule = { id: 'task', status: 'proposed', goal: 'Review', runs: 0, decision: { id: 'decision', status: 'open' } };
  const commands = [];
  const run = (limits, checked) => {
    const tree = Detail({ row, record: { ...record, schedules: [schedule] }, act: cmd => commands.push(cmd), cancelProblem: limits?.schedule, checked });
    const buttons = [];
    const walk = element => {
      if (!React.isValidElement(element)) return;
      if (element.type === 'button') buttons.push(element);
      else React.Children.forEach(element.props.children, walk);
    };
    walk(tree);
    for (const button of buttons) button.props.onClick();
    return buttons.map(button => button.props.disabled);
  };
  assert.deepEqual(run(desktopActionLimits('remote', true), false), [true, true, true]);
  assert.deepEqual(commands, []);
  assert.deepEqual(run(desktopActionLimits('remote', true), true), [false, false, true]);
  assert.deepEqual(commands, ['personal_decide', 'personal_decide']);
  for (const limits of [desktopActionLimits('local', true), desktopActionLimits('remote', false)]) {
    assert.deepEqual(run(limits, false), [false, false, false]);
    assert.equal(commands.at(-1), 'personal_schedule_cancel');
  }
});
