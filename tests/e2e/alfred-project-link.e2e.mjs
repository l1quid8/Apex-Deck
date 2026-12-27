import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import { workspaceFixture, eventually } from './workspace-fixture.mjs';
import { socketLink } from '../../desktop/link.mjs';
import { verifiedCalls } from '../../desktop/verifiedCalls.mjs';
import { candidates, checkBinding } from '../../desktop/projectBinding.mjs';
import { createProjectBridge } from '../../desktop/projectBridge.mjs';

test('paired Alfred keeps the exact project and starts each approved attempt once across reconnects', { timeout: 90000 }, async t => {
  const f = await workspaceFixture(t, 'ap-proj');
  const marker = path.join(f.root, 'attempts');
  fs.writeFileSync(path.join(f.tools, 'claude'), `#!$NODE
const fs = require('node:fs');
if (process.argv.includes('--help')) { console.log('The workspace trust dialog is skipped when stdout is not a TTY.'); process.exit(); }
if (process.argv.includes('--version')) { console.log('0.0.0 (Claude Code fixture)'); process.exit(); }
require('node:readline').createInterface({ input: process.stdin }).on('line', line => {
  const frame = JSON.parse(line);
  if (frame.type === 'control_request' && frame.request.subtype === 'mcp_set_servers') {
    console.log(JSON.stringify({ type: 'control_response', response: { subtype: 'success', request_id: frame.request_id, response: { added: Object.keys(frame.request.servers), errors: {} } } }));
    return;
  }
  if (frame.type !== 'user') return;
  const index = /Work on sample ([012])/.exec(frame.message.content)?.[1];
  if (!index || !line.includes('Selected evidence ' + index)) process.exit(32);
  const followUp = frame.message.content.includes('Add the tax line');
  fs.appendFileSync($MARKER, (followUp ? 'follow-up' : index) + '\\n');
  console.log('{"type":"system","subtype":"init"}');
  if (index === '1' && !followUp) return;
  if (index !== '2') fs.writeFileSync('project-result.txt', 'result ' + index);
  const result = index === '2' ? fs.readFileSync('README.md', 'utf8').trim() : 'File ready';
  console.log(JSON.stringify({ type:'result', subtype:'success', is_error:false, result, usage:{input_tokens:10, output_tokens:4} }));
});
`.replace('$NODE', process.execPath).replace('$MARKER', JSON.stringify(marker)), { mode: 0o755 });
  const h = await f.host('computer');
  const projects = [0, 1, 2].map(index => ({ id: 'sample-' + index, hostId: h.hostId, name: 'Sample ' + index, path: f.project('sample-' + index) }));
  const panes = projects.map((p, index) => ({ id: 'room-' + index, kind: 'chat', workspaceId: p.id, title: 'Thread ' + index }));
  await h.client.call('session_save', { session: { version: 1, profiles: [f.profile], workspaces: projects, panes } });
  for (const [i, project] of projects.entries()) {
    const cwd = project.path;
    await h.client.call('room_create', { id: panes[i].id, cwd, options: { policy: 'mention', max_bot_hops: 0 },
      participants: [{ id: 'worker', display_name: 'Same worker', access: 'ask', backend: { kind: 'agent', tool: 'claude_code', model: null } }] });
    const input = { workspaceId: project.id, hostId: 'local', cwd };
    const monitor = await h.client.call('monitor_assign', { ...input, text: 'Track sample', files: [], threads: [], profile: f.profile });
    await h.client.call('monitor_pause', { ...input, conversationId: monitor.conversationId, paused: true });
  }
  const open = () => verifiedCalls({ open: callbacks => socketLink(path.join(h.data, 'daemon.sock'), callbacks), hostId: h.hostId });
  let local = await open();
  t.after(() => local.close());
  const offered = await candidates(local);
  assert.equal(offered.length, projects.length);
  for (const [i, project] of projects.entries()) {
    const binding = offered.find(v => v.binding.owner.workspaceId === project.id).binding;
    assert.equal(binding.threadId, panes[i].id);
    const grantId = randomUUID();
    let link = { grantId, ownerId: 'owner', assistantId: 'assistant', binding, isolated: true };
    const job = { id: 'job:' + grantId + ':e', grantId, eventId: 'e', messageId: 'm', revision: 1, request: 'Work on sample ' + i,
      context: [{ messageId: 'm2', role: 'assistant', text: 'Selected evidence ' + i }], mode: i === 2 ? 'readOnly' : 'isolated', snapshot: { state: 'waiting' } };
    let connected = true, dropProposal = true, writes = 0, dropWrite = true;
    const bridge = createProjectBridge({
      read: () => link, save: row => { link = row; }, connected: () => connected, confirm: async () => 'accept', authorize: async frame => frame,
      local: async () => ({ hostId: local.hostId, call: async (cmd, ...args) => {
        if (cmd === 'assistant_task_action') ++writes;
        const result = await local.call(cmd, ...args);
        if (cmd === 'assistant_handoff_prepare' && dropProposal) { dropProposal = false; local.close(); throw new Error('lost proposal'); }
        if (cmd === 'assistant_task_action' && dropWrite) { dropWrite = false; local.close(); throw new Error('lost action'); }
        return result;
      } }),
      remote: async (_, request) => {
        if (request.kind === 'poll') return { kind: 'work', job: structuredClone(job) };
        assert.equal(request.kind, 'report'); assert.equal(request.revision, job.revision);
        if (request.resolvedControl) { assert.equal(request.resolvedControl, job.pending.id); delete job.pending; }
        assert.equal(request.jobId, job.id); job.snapshot = request.snapshot; ++job.revision;
        return { kind: 'accepted' };
      },
    });
    await assert.rejects(bridge.sync(link), /lost proposal/);
    const saved = structuredClone(link);
    await h.stop(); await h.start(); local = await open(); link = saved;
    await bridge.sync(link);
    assert.equal(job.snapshot.state, 'proposed');
    const id = job.snapshot.taskId;
    assert.equal(writes, 0);
    connected = false;
    await assert.rejects(bridge.sync(link, true), /changed/);
    connected = true;
    await assert.rejects(checkBinding(local, { ...binding, threadId: panes[(i + 1) % projects.length].id }), /changed/);
    await assert.rejects(bridge.sync(link, true), /lost action/);
    local = await open();
    link = structuredClone(link);
    const list = () => local.call('assistant_tasks_list', { owner: binding.owner, includeDiffs: true });
    if (i === 1) {
      await eventually('second project worker started', async () => {
        await bridge.sync(link);
        return job.snapshot.state === 'running' && fs.readFileSync(marker, 'utf8').includes('1\n');
      });
      const running = job.snapshot;
      job.pending = { id: 'correction', control: { kind: 'followUp', text: 'Add the tax line' } };
      ++job.revision;
      assert.equal((await bridge.sync(link)).review, 'Stop current turn');
      await bridge.sync(link, true);
      local.close(); local = await open(); link = structuredClone(link);
      const [stopped] = (await list()).tasks;
      assert.equal(stopped.status, 'interrupted');
      assert.equal(stopped.attempts.length, 1);
      assert.equal(stopped.attempts[0].runId, running.runId);
      assert.equal(stopped.executionThreadId, running.threadId);
      assert.equal((await bridge.sync(link)).review, 'Send follow-up');
      await bridge.sync(link, true);
    }
    const ready = await eventually('review in selected project', async () => {
      await bridge.sync(link, true);
      const snapshot = await list();
      assert.equal(snapshot.tasks.length, 1);
      const [task] = snapshot.tasks;
      assert.equal(task.id, id);
      if (task.status === 'failed') assert.fail(task.result);
      return job.snapshot.state === 'review' && task;
    });
    assert.equal(writes, i === 1 ? 3 : 1);
    assert.equal(ready.attempts.length, i === 1 ? 2 : 1);
    assert.equal(job.snapshot.threadId, ready.executionThreadId);
    assert.equal(job.snapshot.runId, ready.attempts.at(-1).runId);
    assert.equal(fs.existsSync(path.join(project.path, 'project-result.txt')), false);
    const expected = { jobId: job.id, revision: job.revision, pending: false };
    if (job.mode === 'readOnly') {
      assert.equal(ready.mode, 'read_only');
      assert.equal(job.snapshot.summary, 'base');
      assert.equal((await bridge.sync(link, true)).review, 'Mark reviewed');
      assert.equal(writes, 1);
      dropWrite = true;
      await assert.rejects(bridge.sync(link, true, expected), /lost action/);
      local = await open();
      link = structuredClone(link);
      await bridge.sync(link);
      assert.equal(job.snapshot.state, 'done');
      assert.equal(job.snapshot.taskId, id);
      assert.equal(job.snapshot.runId, ready.attempts[0].runId);
      assert.equal(writes, 2);
      assert.equal(fs.existsSync(path.join(project.path, 'project-result.txt')), false);
      continue;
    }
    assert.equal((await bridge.sync(link, true, expected)).state, 'review');
    assert.match(ready.resultData.reviewDiff, /project-result.txt/);
    const done = await h.client.call('assistant_task_action', { taskId: id, owner: binding.owner, revision: ready.revision, action: 'accept' });
    assert.equal(done.status, 'done');
    await bridge.sync(link);
    assert.equal(job.snapshot.state, 'done');
    assert.equal(job.snapshot.taskId, id);
    assert.equal(fs.readFileSync(path.join(project.path, 'project-result.txt'), 'utf8'), 'result ' + i);
  }
  assert.equal(fs.readFileSync(marker, 'utf8'), '0\n1\nfollow-up\n2\n');
});
