import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { transform } from 'sucrase';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { createPreparation } from '../desktop/projectBinding.mjs';
import { taskStatus } from '../desktop/projectBridge.mjs';
import { emptyAssistantRegistry, reduceAssistantSnapshot } from '../src/assistantRegistry.ts';
import { collectPhoneTasks } from '../src/phone/taskFeed.ts';
import { projectReviewTarget, readProjectReview } from '../src/phone/projectReview.ts';

const always = () => true;

function fixture() {
  const assistant = { hostId: 'vps', assistantId: 'alfred' };
  const owner = { workspaceId: 'project', hostId: 'local', cwd: '/example', conversationId: 'monitor' };
  const grant = { id: 'link', computerId: 'mac', computer: 'Mac', project: 'Work', isolated: true, worker: 'One' };
  const binding = { owner, identity: { real: owner.cwd }, threadId: 'thread', profile: { id: 'worker' } };
  const job = { id: 'job:link:event', eventId: 'event', messageId: 'message', grantId: grant.id,
    revision: 2, request: 'Review', mode: 'isolated', context: [], pending: false };
  const monitor = { ...owner, revision: 1, completed: false };
  const input = createPreparation({ grantId: grant.id, ownerId: assistant.hostId, assistantId: assistant.assistantId, binding, isolated: true }, job, monitor);
  const task = { id: 'task', owner, workspaceId: owner.workspaceId, status: 'ready_for_review', mode: input.mode,
    originalRequest: input.originalRequest, result: 'Review available', revision: 7, executionThreadId: 'execution',
    attempts: [{ runId: 'run', status: 'ready_for_review', reviewRevision: 7, finishedAtMs: 100 }],
    resultData: { delegationContext: input.context, checkResults: [{ argv: ['test'], success: true }] } };
  job.snapshot = taskStatus(task, binding);
  const project = { workspaceId: owner.workspaceId, hostId: grant.computerId, cwd: owner.cwd };
  const execution = { taskId: task.id, workspaceId: owner.workspaceId, threadId: 'execution', mode: task.mode };
  const snapshot = { workspaceId: project.workspaceId, project, revision: 1, tasks: [task], executions: [execution] };
  const registry = reduceAssistantSnapshot(emptyAssistantRegistry(), owner, snapshot, 1, grant.computerId);
  const full = structuredClone(snapshot);
  full.tasks[0].resultData.reviewDiff = '+ <synthetic>';
  full.tasks.push({ ...task, id: 'unrelated', resultData: { reviewDiff: 'unrelated patch' } });
  const calls = [];
  const status = { kind: 'connected', hostId: grant.computerId };
  const host = { machine: { id: 'local', name: 'Lab', transport: 'iroh', hostEndpointId: 'ab'.repeat(32) },
    connection: { get: () => ({ status }), subscribe: () => () => {} },
    supports: name => name === 'assistant_delegation', tier: 'full',
    backend: { async call(cmd, args) {
      calls.push([cmd, args]);
      if (cmd === 'monitor_get') return monitor;
      if (cmd === 'assistant_tasks_list') return full;
      throw new Error('Unexpected mutation');
    } } };
  const vps = { ...host, machine: { ...host.machine, id: 'server' }, connection: { get: () => ({ status: { kind: 'connected', hostId: assistant.hostId } }) },
    backend: { call() { assert.fail('Review must not contact the VPS'); } } };
  const hosts = [vps, host];
  const workspace = { id: owner.workspaceId, path: owner.cwd, name: grant.project };
  const rows = collectPhoneTasks({ assistants: [], registry, projects: [{ workspace }], hosts });
  const props = { hosts: () => hosts, assistant, grant, job, registry, rows };
  return { props, owner, job, grant, task, host, hosts, status, monitor, full, snapshot, calls };
}

test('a direct review uses the desktop job provenance and returns only its recorded changes and checks', async () => {
  const f = fixture();
  const target = projectReviewTarget(f.props);
  assert.equal(target.host, f.host);
  assert.deepEqual(f.calls, []);
  assert.deepEqual(await readProjectReview(target, always), { diff: '+ <synthetic>', checks: f.task.resultData.checkResults });
  const assignment = ['monitor_get', { workspaceId: 'project' }];
  assert.deepEqual(f.calls, [assignment, ['assistant_tasks_list', { owner: f.owner, includeDiffs: true }], assignment]);
  assert.doesNotMatch(JSON.stringify(f.props.registry), /synthetic|unrelated patch/);
});

test('summary only until exactly one separate full paired computer has the matching local task', () => {
  for (const change of [
    f => { delete f.host.tier; }, f => { f.host.tier = 'chat'; }, f => { f.host.tier = 'read_only'; }, f => { f.host.machine.transport = 'http'; },
    f => { f.status.kind = 'offline'; }, f => { f.status.hostId = 'another'; }, f => f.hosts.push({ ...f.host }),
    f => { f.grant.computerId = 'vps'; }, f => { f.host.supports = () => false; },
    f => { f.props.rows = []; }, f => { f.props.rows[0].offline = true; }, f => { f.job.pending = true; },
    f => { f.props.rows[0].projectName = 'Another'; }, f => { f.grant.isolated = false; },
    f => { f.task.resultData.delegationContext[0].jobId = 'another'; },
    f => { f.task.resultData.delegationContext[0].hostId = 'another'; },
    f => { f.task.resultData.delegationContext[0].assistantId = 'another'; },
    f => { f.task.resultData.delegationContext[0].messageId = 'another'; },
    f => { f.task.resultData.delegationContext = []; },
  ]) {
    const f = fixture();
    change(f);
    assert.equal(typeof projectReviewTarget(f.props), 'string', String(change));
    assert.deepEqual(f.calls, []);
  }
});

test('rejects a stale monitor and mismatched fresh project, assignment, task, run, execution or review', async () => {
  for (const change of [
    f => { f.monitor.conversationId = 'other'; },
    f => { f.full.project.hostId = 'other'; }, f => { f.full.project.cwd = '/other'; },
    f => { f.full.tasks[0].owner.conversationId = 'other'; }, f => { f.full.tasks[0].id = 'other'; },
    f => { f.full.tasks[0].revision++; }, f => { f.full.tasks[0].status = 'applying'; },
    f => { f.full.tasks[0].desiredState = 'cancelled'; },
    f => { f.full.tasks[0].attempts[0].reviewRevision--; },
    f => { f.full.tasks[0].attempts.push({ ...f.task.attempts[0], runId: 'other' }); },
    f => { f.full.tasks[0].executionThreadId = 'other'; }, f => { f.full.executions[0].tombstonedAtMs = 1; },
    f => { f.full.tasks[0].resultData.delegationContext[0].eventId = 'other'; },
    f => { f.full.tasks.push(f.full.tasks[0]); },
  ]) {
    const f = fixture();
    const target = projectReviewTarget(f.props);
    change(f);
    await assert.rejects(readProjectReview(target, always), /out of date/, String(change));
    if (f.monitor.conversationId === 'other') assert.equal(f.calls.length, 1);
  }
});

test('a disconnect, reassignment, changed route or cancelled view cannot release an in-flight review', async () => {
  for (const change of [
    f => { f.host.tier = 'chat'; }, f => { f.status.kind = 'offline'; },
    f => { f.hosts[1] = { ...f.host }; }, f => { f.closed = true; }, f => { f.monitor.conversationId = 'other'; },
  ]) {
    const f = fixture();
    const call = f.host.backend.call;
    f.host.backend.call = async (cmd, args) => {
      const result = await call(cmd, args);
      if (cmd === 'assistant_tasks_list') change(f);
      return result;
    };
    await assert.rejects(readProjectReview(projectReviewTarget(f.props), () => !f.closed), /out of date/);
    assert.equal(f.calls[1][0], 'assistant_tasks_list');
  }
});

function load(file, deps, document) {
  const source = readFileSync(new URL('../src/' + file, import.meta.url), 'utf8');
  const { code } = transform(source, { transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'classic', production: true });
  const exports = {};
  new Function('React', 'require', 'exports', 'document', code)(React, id => deps[id] ?? {}, exports, document);
  return exports;
}

test('project settings manage only links and never request work or load private changes', async () => {
  const f = fixture();
  const assistant = { ...f.props.assistant, id: 'alfred', messages: [], remoteProjects: { grants: [f.grant], jobs: [f.job] } };
  let first = true;
  const { RemoteProjects } = load('alfred/RemoteProjects.tsx', {
    react: { ...React, useState: initial => React.useState(first ? (first = false, true) : initial) },
    '../phone/icons': { Folder: () => null, X: () => null },
    './projectLinks': await import('../src/alfred/projectLinks.ts'),
  });
  const html = renderToStaticMarkup(React.createElement(RemoteProjects, {lane: { name: 'Alfred' }, assistant}));
  assert.match(html, /Linked projects/);
  assert.match(html, /Disconnect a project/);
  assert.doesNotMatch(html, /Review Mac changes|Request a project job|Finished jobs|Submit|synthetic/);
  assert.deepEqual(f.calls, []);
});

test('changes appear as a local reply to an explicit question and disappear on background, disconnect or revision change', async () => {
  const f = fixture();
  let state, visibility, connection, pos;
  const refs = [];
  const document = {hidden:false, addEventListener(_, fn) {visibility=fn;}, removeEventListener() {visibility=null;}};
  f.host.connection.subscribe = fn => { connection = fn; return () => { connection = null; }; };
  const { usePhoneProjectChanges } = load('phone/usePhoneProjectChanges.ts', {
    react: { useState: () => [state, value => { state = value; }], useRef: initial => refs[pos++] ??= {current:initial},
      useLayoutEffect: effect => {effect();} },
    '../AssistantReview': load('AssistantReview.tsx', {}),
    './projectReview.ts': {projectReviewTarget, readProjectReview},
  }, document);
  const record = {hostId:f.props.assistant.hostId,id:f.props.assistant.assistantId,counters:{message:5},
    remoteProjects:{grants:[f.grant],jobs:[f.job]}};
  const render = () => { pos = 0; return usePhoneProjectChanges({...f.props,record,active:true}); };
  const ask = () => render().show(f.props.assistant,f.grant,f.job,'Show changes for Work');
  assert.equal(render().exchange,undefined);
  assert.deepEqual(f.calls,[]);
  await ask();
  assert.match(render().exchange.reply, /Passed.*test/);
  assert.match(render().exchange.reply, /<synthetic>/);
  assert.doesNotMatch(render().exchange.reply, /unrelated patch/);
  visibility();
  assert.equal(render().exchange, undefined);
  const inflight = ask();
  document.hidden = true;
  visibility();
  await assert.rejects(inflight);
  assert.equal(state,undefined);
  document.hidden=false;
  await ask();
  f.job.revision++;
  assert.equal(render().exchange,undefined);
  await ask();
  record.counters.message++;
  assert.equal(render().exchange,undefined);
  delete f.full.tasks[0].resultData.reviewDiff;
  await ask();
  assert.match(render().exchange.reply, /couldn’t find a recorded diff/);
  f.host.tier = 'chat';
  connection();
  assert.equal(state,undefined);
  await assert.rejects(ask(), /full access/);
});
