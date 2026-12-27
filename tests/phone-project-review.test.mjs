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
const tick = () => new Promise(resolve => setImmediate(resolve));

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

test('the phone dialog offers on-demand review, the desktop retains local review and neither loads source on render', async () => {
  const f = fixture();
  const assistant = { ...f.props.assistant, id: 'alfred', messages: [], remoteProjects: { grants: [f.grant], jobs: [f.job] } };
  const render = async (phone, connected = true) => {
    let first = true;
    const { RemoteProjects } = load('alfred/RemoteProjects.tsx', {
      react: { ...React, useState: initial => React.useState(first ? (first = false, true) : initial) },
      '../phone/icons': { Folder: () => null, X: () => null },
      './projectLinks': await import('../src/alfred/projectLinks.ts'),
    });
    const { ProjectRunReview } = load('phone/ProjectRunReview.tsx', {
      react: React, './projectReview.ts': { projectReviewTarget, readProjectReview },
    });
    return renderToStaticMarkup(React.createElement(RemoteProjects, { lane: { name: 'Alfred' }, assistant, phone,
      renderReview: !connected ? undefined : (grant, job) => React.createElement(ProjectRunReview, { ...f.props, grant, job }) }));
  };
  assert.match(await render(true), /Review Mac changes/);
  const offline = await render(true, false);
  assert.match(offline, /Reconnect to review/);
  assert.doesNotMatch(offline, /Review Mac changes|Inspect the diff/);
  f.job.pending = true;
  const pending = await render(true);
  assert.match(pending, /Waiting for the original computer/);
  assert.doesNotMatch(pending, /Review Mac changes|Summary only|Refresh|stale/i);
  f.job.pending = false;
  assert.match(await render(false), /Inspect the diff and apply changes in the original project/);
  f.host.tier = 'chat';
  const limited = await render(true);
  assert.match(limited, /Summary only.*full access/);
  assert.doesNotMatch(limited, /Review Mac changes/);
  assert.deepEqual(f.calls, []);
});

test('the phone view shows escaped source and checks only until dismissal, background or a changed connection', async () => {
  const f = fixture();
  let state, cleanup, visibility, connection;
  const ticket = { current: 0 };
  const document = { hidden: false, addEventListener(_, fn) { visibility = fn; }, removeEventListener() { visibility = null; } };
  f.host.connection.subscribe = fn => { connection = fn; return () => { connection = null; }; };
  const { ProjectRunReview } = load('phone/ProjectRunReview.tsx', {
    react: { useState: () => [state, value => { state = value; }], useRef: () => ticket,
      useLayoutEffect: effect => { cleanup ??= effect(); } },
    '../AssistantReview': load('AssistantReview.tsx', {}),
    './projectReview.ts': { projectReviewTarget, readProjectReview },
  }, document);
  const review = ProjectRunReview(f.props);
  const render = () => review.type(review.props);
  const click = () => React.Children.toArray(render().props.children).find(c => c.type === 'button').props.onClick();
  click();
  await tick();
  const html = renderToStaticMarkup(render());
  assert.match(html, /Passed.*test/);
  assert.match(html, /&lt;synthetic&gt;/);
  assert.doesNotMatch(html, /unrelated patch|Accept changes|<textarea/);
  click();
  assert.equal(state, undefined);
  click();
  document.hidden = true; visibility(); document.hidden = false;
  await tick();
  assert.equal(state, undefined);
  delete f.full.tasks[0].resultData.reviewDiff;
  click();
  await tick();
  assert.match(renderToStaticMarkup(render()), /Summary only/);
  f.host.tier = 'chat';
  connection();
  assert.equal(state, undefined);
  cleanup();
  assert.equal(visibility, null);
  assert.equal(connection, null);
});
