import test from 'node:test';
import assert from 'node:assert/strict';
import { assistantSidebarPanes, assistantThreadKey } from '../src/assistantSidebar.ts';
import { emptyAssistantRegistry, mergeAssistantPanes, reduceAssistantSnapshot } from '../src/assistantRegistry.ts';

const owner = {hostId:'h', workspaceId:'w', cwd:'/project', conversationId:'owner'};
const human = {id:'user',workspaceId:'w',kind:'chat',title:'Normal chat'};
const routing = {...human,id:'route',assistantDraftFor:{hostId:'h',assistantId:'a'}};
const panes = ['new','fork','legacy'].map(id => ({...human,id,title:id,assistantTaskId:id,hostId:'h',started:true,executionPath:'/project',participants:[],options:{}}));
const tasks = panes.map(({id}) => ({id,owner,workspaceId:'w',executionThreadId:id,
  destination:{newThread:id==='new'},lineage:id==='legacy'?null:{assistant:routing.assistantDraftFor}}));
const registry = reduceAssistantSnapshot(emptyAssistantRegistry(), owner, {workspaceId:'w',revision:1,tasks,
  executions:panes.map(pane => ({threadId:pane.id,taskId:pane.id,workspaceId:'w',pane}))});
const visible = mergeAssistantPanes([human,routing], registry);

test('new named worker threads appear with ordinary conversations while routing drafts and private forks stay hidden', () => {
  assert.deepEqual(assistantSidebarPanes(visible,new Set()).map(p=>p.id), ['user','new','legacy']);
});

test('explicit Keep survives rename and is scoped by host and workspace', () => {
  const fork = visible.find(p=>p.id==='fork');
  const kept = new Set([assistantThreadKey(fork)]);
  assert.deepEqual(assistantSidebarPanes([{...fork,title:'Renamed'},{...fork,hostId:'other'},{...fork,workspaceId:'other'}],kept).map(p=>p.title), ['Renamed']);
});
