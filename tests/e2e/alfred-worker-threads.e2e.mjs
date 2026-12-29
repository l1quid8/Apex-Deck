import test from 'node:test';
import assert from 'node:assert/strict';
import { configure, eventually, readAssistant, workspaceFixture } from './workspace-fixture.mjs';

test('a person adds, addresses and stops agents in the same Alfred thread, then restores it after restart', { timeout: 90_000 }, async t => {
  const calls = [];
  let release;
  const held = new Promise(resolve => { release = resolve; });
  const f = await workspaceFixture(t, 'alfred-team', { replyForPrompt: async prompt => {
    const { model } = JSON.parse(prompt);
    if (model !== 'lead' && model !== 'maya') return;
    calls.push(model);
    if (calls.length === 1 || calls.length === 3 || calls.length === 4) await held;
    return `Report from ${model}`;
  } });
  try {
    const host = await f.host('desktop');
    const desktop = host.client;
    const phone = await host.connect();
    const cwd = f.project('quartz');
    const project = { workspaceId: 'quartz', hostId: host.hostId, cwd };
    const worker = id => ({ ...f.profile, access: 'read', id, display_name: id, backend: { ...f.profile.backend, model: id } });
    const profile = { ...f.profile, access: 'ask' };
    await desktop.call('session_save', { session: {
      version: 1, profiles: [profile, worker('lead'), worker('maya')],
      workspaces: [{ id: project.workspaceId, path: cwd, hostId: host.hostId }],
    } });
    const { id: assistantId } = await desktop.call('personal_create', { name: 'Alfred', folder: f.root, profile, workspaceVersion: 4 });
    await configure(host, assistantId, { projects: [{ project, tools: 'full' }], profile });
    const { conversationId } = await desktop.call('monitor_assign', {
      ...project, hostId: 'local', text: 'Track requested work', files: [], threads: [], profile: f.profile,
    });
    const owner = { ...project, hostId: 'local', conversationId };
    await desktop.call('monitor_pause', { ...owner, paused: true });
    const destination = { newThread: true, newThreadTitle: 'Quartz review', workers: ['lead'], threadId: null };
    const brief = 'Inspect the Quartz project with lead.';
    const { eventId } = await desktop.call('personal_send', { assistantId, requestId: 'source', text: brief });
    const { taskId } = await eventually('one delegated request', async () => {
      const { revision } = await readAssistant(host, assistantId);
      try {
        return await desktop.call('personal_project_delegate', {
          assistantId, expectedRevision: revision, sourceEventId: eventId, project, delegationId: 'delegate',
          brief, destination, mode: 'read_only', reviewCriteria: [],
        });
      } catch (error) {
        if (/changed|revision/i.test(error.message)) return false;
        throw error;
      }
    });
    const read = async () => (await host.client.call('assistant_tasks_list', { owner })).tasks.find(task => task.id === taskId);
    const settled = (number, status) => eventually(`attempt ${number} ${status}`, async () => {
      const task = await read();
      return task.attempts.length === number && task.status === status && task.attempts.at(-1).finishedAtMs ? task : false;
    });
    const plan = await read();
    assert.equal(plan.status, 'proposed');
    await desktop.call('assistant_task_action', {
      taskId, owner, revision: plan.revision, action: 'approve', mode: 'read_only', destination, newWorkerProfiles: [], checks: [],
    });
    const id = await eventually('lead is working', async () => calls.length === 1 && (await read()).executionThreadId);
    const state = () => host.client.call('room_state', { id });
    const post = (targets, text, reopenAfterAttempts) => host.client.call('room_post_to', { id, text, targets, reopenAfterAttempts });
    const row = async () => (await host.client.call('chat_list', {})).rooms.find(room => room.id === id);
    assert.equal((await row()).assistantTaskId, taskId);
    await assert.rejects(phone.call('room_set_trashed', { id, trashed: true }), /finish|cancel|stop/i);
    await assert.rejects(phone.call('room_add_participant', { id, participant: { ...worker('maya'), access: 'full' } }), /read.only/i);
    await phone.call('room_add_participant', { id, participant: worker('maya') });
    assert.deepEqual((await desktop.call('room_state', { id })).snapshot.participants.map(p => p.id), ['lead', 'maya']);
    await assert.rejects(phone.call('room_remove_participant', { id, participant: 'lead' }), /original|assigned/i);
    await phone.call('room_stop', { id, participant: 'lead' });
    await settled(1, 'cancelled');
    const recipients = await phone.call('room_targets', { id, text: '@maya' });
    assert.deepEqual(recipients, ['maya']);
    await post(recipients, '@maya Check this instead.', 1);
    const second = await settled(2, 'ready_for_review');
    assert.equal(second.executionThreadId, id);
    assert.deepEqual(second.workers, ['lead']);
    assert.deepEqual(second.destination.workers, ['lead']);
    assert.match(second.result, /Report from maya/);
    assert.deepEqual(calls, ['lead', 'maya']);
    const options = (await state()).snapshot.options;
    assert.equal(options.policy, 'round_robin');
    await desktop.call('room_set_options', { id, options: { ...options, policy: 'everyone' } });
    assert.equal((await state()).snapshot.options.policy, 'everyone');
    await post(['lead', 'maya'], 'Review together.');
    await eventually('both workers are active', async () => calls.length === 4 && (await state()).active.length === 2);
    await phone.call('room_stop', { id, participant: 'maya' });
    await eventually('only lead remains active', async () => (await state()).active.join() === 'lead');
    assert.equal((await read()).status, 'running');
    await assert.rejects(phone.call('room_stop', { id, participant: 'maya' }), /no longer working/i);
    assert.deepEqual((await state()).active, ['lead']);
    assert.equal((await read()).status, 'running');
    await phone.call('room_stop', { id });
    const third = await settled(3, 'cancelled');
    release();
    const before = (await state()).snapshot.transcript;
    assert.equal((await row()).assistantTaskCanRemoveOriginal, true);
    await phone.call('room_remove_participant', { id, participant: 'lead' });
    const roster = async () => (await state()).snapshot.participants.map(p => p.id);
    assert.deepEqual(await roster(), ['maya']);
    await assert.rejects(phone.call('room_add_participant', { id, participant: worker('lead') }), /original/i);
    assert.deepEqual((await read()).workers, ['lead']);
    await phone.call('room_set_trashed', { id, trashed: true });
    await host.stop();
    await host.start();
    assert.ok((await row()).trashedAt);
    await assert.rejects(post(['maya'], 'While in Trash', 3), /trash/i);
    await host.client.call('room_set_trashed', { id, trashed: false });
    assert.deepEqual((await state()).snapshot.transcript, before);
    assert.deepEqual((await read()).attempts, third.attempts);
    assert.deepEqual(await roster(), ['maya']);
    const restored = await read();
    await assert.rejects(host.client.call('assistant_task_action', {
      taskId, owner, revision: restored.revision, action: 'retry',
    }), /original agent/i);
    await assert.rejects(post(['lead', 'maya'], 'Old team', 3), /left this thread/i);
    await assert.rejects(post(['lead'], 'Old lead', 3), /left this thread/i);
    await assert.rejects(post(['maya'], 'Stale offline message', 1));
    assert.deepEqual((await read()).attempts, third.attempts);
    assert.equal(calls.length, 4);
    await post(['maya'], 'Review after restore.', 3);
    assert.equal((await settled(4, 'ready_for_review')).executionThreadId, id);
    assert.equal(calls.length, 5);
    assert.equal(calls.at(-1), 'maya');
    await host.client.call('room_remove_participant', { id, participant: 'maya' });
    assert.deepEqual(await roster(), []);
  } finally {
    release();
  }
});
