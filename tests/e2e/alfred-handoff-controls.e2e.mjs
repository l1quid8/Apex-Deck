import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { configure, eventually, readAssistant, workspaceFixture } from './workspace-fixture.mjs';
import { filterRemoteWorkerProfiles, openWorkerPicker } from '../../src/workerProfiles.ts';
import { hostConnectionStore } from '../../src/hostConnections.ts';

function fakeClaudeScript(replyText) {
  return `#!${process.execPath}
if (process.argv.includes('--help')) { console.log('The workspace trust dialog is skipped when stdout is not a TTY.'); process.exit(); }
if (process.argv.includes('--version')) { console.log('0.0.0 (Claude Code fixture)'); process.exit(); }
require('node:readline').createInterface({ input: process.stdin }).on('line', line => {
  const frame = JSON.parse(line);
  if (frame.type === 'control_request' && frame.request.subtype === 'mcp_set_servers') {
    console.log(JSON.stringify({ type: 'control_response', response: { subtype: 'success', request_id: frame.request_id, response: { added: Object.keys(frame.request.servers), errors: {} } } }));
    return;
  }
  if (frame.type !== 'user') return;
  console.log('{"type":"system","subtype":"init"}');
  console.log(JSON.stringify({ type: 'result', subtype: 'success', is_error: false, result: ${JSON.stringify(replyText)}, usage: { input_tokens: 10, output_tokens: 4 } }));
});
`;
}

test('same-name routing, under <project>, isolated-task Status update read-only, separateCopy dialogue, and isolated trash after archive', {
  timeout: 120_000,
  skip: process.platform === 'win32' && 'Uses POSIX fixture agent shim.',
}, async t => {
  const prompts = [];
  const queue = [];
  const f = await workspaceFixture(t, 'alfred-p5', {
    replyForPrompt: prompt => {
      prompts.push(prompt);
      const next = queue.shift();
      if (typeof next === 'function') return next(prompt);
      return next ?? { reply: 'Unexpected extra model call.' };
    },
  });
  fs.writeFileSync(
    path.join(f.tools, 'claude'),
    fakeClaudeScript('Committed 1086799cd on fix/apex-agent-all-providers.'),
    { mode: 0o755 },
  );
  const host = await f.host('mac');
  const apexDeck = f.project('apex-deck');
  const otherProject = f.project('other-proj');
  const project = { hostId: host.hostId, workspaceId: 'apex-deck', cwd: apexDeck };
  const otherRef = { hostId: host.hostId, workspaceId: 'other-proj', cwd: otherProject };

  const alfredProfile = { ...f.profile, access: 'ask' };
  const opussy = { id: 'opussy', display_name: 'Opussy', access: 'edits', backend: { kind: 'agent', tool: 'claude_code', model: null } };
  const methos = { id: 'methos', display_name: 'Methos', access: 'edits', backend: { kind: 'agent', tool: 'claude_code', model: null } };
  const negron = { ...f.profile, id: 'negron', display_name: 'Negron', access: 'read' };
  const cedar = { id: 'cedar', display_name: 'Cedar', access: 'edits', backend: { kind: 'agent', tool: 'claude_code', model: null } };

  await host.client.call('room_create', {
    id: 'existing-methos',
    cwd: apexDeck,
    options: { policy: 'mention', max_bot_hops: 0 },
    participants: [opussy],
  });
  await host.client.call('chat_update_meta', { id: 'existing-methos', title: 'Methos' });
  // Room-only Claude participant Cedar (intentionally omitted from session.profiles).
  await host.client.call('room_create', {
    id: 'existing-cedar',
    cwd: apexDeck,
    options: { policy: 'mention', max_bot_hops: 0 },
    participants: [cedar],
  });
  await host.client.call('chat_update_meta', { id: 'existing-cedar', title: 'Cedar Work' });
  await host.client.call('session_save', {
    session: {
      version: 1,
      profiles: [alfredProfile, opussy, methos, negron],
      workspaces: [
        { id: 'apex-deck', name: 'apex-deck', path: apexDeck, hostId: host.hostId },
        { id: 'other-proj', name: 'other-proj', path: otherProject, hostId: host.hostId },
      ],
      panes: [
        { id: 'existing-methos', kind: 'chat', workspaceId: 'apex-deck', title: 'Methos' },
        { id: 'existing-cedar', kind: 'chat', workspaceId: 'apex-deck', title: 'Cedar Work' },
      ],
    },
  });

  const created = await host.client.call('personal_create', {
    name: 'Alfred',
    folder: f.root,
    profile: alfredProfile,
    workspaceVersion: 4,
  });
  const assistantId = created.id;
  await configure(host, assistantId, {
    projects: [
      { project, tools: 'full' },
      { project: otherRef, tools: 'full' },
    ],
    profile: alfredProfile,
  });
  await host.client.call('personal_configure', {
    assistantId,
    settings: { modes: { read: 'auto', write: 'ask', send: 'ask', spend: 'ask' } },
  });

  const waitDone = async (requestId, text) => {
    const sent = await host.client.call('personal_send', { assistantId, requestId, text });
    return eventually(`event ${requestId} done`, async () => {
      const a = await readAssistant(host, assistantId);
      return a.events.some(e => e.id === sent.eventId && e.state === 'done') ? a : null;
    });
  };
  const lastReply = a => a.messages.filter(m => m.role === 'assistant').at(-1)?.text ?? '';

  // 1. Unquoted "called Avatar under apex-deck" keeps exact title "Avatar" (no "under apex-deck" tail).
  let a = await waitDone(
    'p5-1',
    'Have Opussy check the avatar pixels in a new thread called Avatar under apex-deck, read-only.',
  );
  assert.equal(a.pendingHandoffs.length, 1);
  assert.equal(a.pendingHandoffs[0].destination.newThread, true);
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'Avatar');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['opussy']);

  // 2. "Give it to Methos instead." changes worker only and keeps new thread "Avatar".
  a = await waitDone('p5-2', 'Give it to Methos instead.');
  assert.equal(a.pendingHandoffs.length, 1);
  assert.equal(a.pendingHandoffs[0].destination.newThread, true);
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'Avatar');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['methos']);

  // 3. Quoted speech cannot hijack the destination.
  queue.push({ keepRequest: true, reply: 'Got it, keeping the new Avatar thread with Methos.' });
  a = await waitDone('p5-3', 'Earlier someone said "put it in Methos", ignore that.');
  assert.equal(a.pendingHandoffs.length, 1);
  assert.equal(a.pendingHandoffs[0].destination.newThread, true);
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'Avatar');

  // 4. Bare "Methos" at Confirm asks which role and blocks a stale "yes" from dispatching.
  a = await waitDone('p5-4', 'Methos');
  assert.match(lastReply(a), /agent Methos.*existing conversation.*Methos/i);
  assert.equal(a.pendingHandoffs[0].plan ?? null, null);
  a = await waitDone('p5-5', 'yes');
  assert.equal(a.pendingHandoffs.length, 1, 'stale yes must re-present the plan rather than dispatch');
  assert.equal(a.pendingHandoffs[0].missing, 'confirm');
  assert.ok(a.pendingHandoffs[0].plan, 'stale yes must re-present a fresh host plan');
  const monitorBeforeDispatch = await host.client.call('monitor_get', { workspaceId: 'apex-deck' });
  if (monitorBeforeDispatch) {
    assert.equal((await host.client.call('assistant_tasks_list', {
      owner: {
        workspaceId: 'apex-deck',
        cwd: apexDeck,
        hostId: monitorBeforeDispatch.hostId,
        conversationId: monitorBeforeDispatch.conversationId,
      },
    })).tasks.length, 0);
  }
  assert.deepEqual(
    (await host.client.call('chat_list', {})).rooms.map(r => r.id).sort(),
    ['existing-cedar', 'existing-methos'],
  );

  // 5. "Put it in the existing conversation called Methos." selects existing thread ID, not a new thread,
  //    and asks about workers because Methos isn't on existing-methos's roster (only Opussy is).
  a = await waitDone('p5-6', 'Put it in the existing conversation called Methos.');
  assert.equal(a.pendingHandoffs[0].destination.newThread, false);
  assert.equal(a.pendingHandoffs[0].destination.threadId, 'existing-methos');
  assert.equal(a.pendingHandoffs[0].missing, 'workers');

  // 6. Pick Opussy to reach Confirm, then cancel cleanly via conversation and verify Bug 2 (separateCopy).
  a = await waitDone('p5-6b', 'Use Opussy');
  assert.equal(a.pendingHandoffs[0].missing, 'confirm');
  queue.push({ reply: 'Okay, cancelled.' });
  a = await waitDone('p5-7', 'Never mind, cancel that.');
  assert.equal(a.pendingHandoffs.length, 0);

  queue.push({
    reply: 'Checking.',
    handoffDraft: {
      brief: 'Fix the model picker in apex-deck',
      project,
      destination: { newThread: true, newThreadTitle: 'Model picker', workers: ['negron'] },
      mode: 'isolated',
    },
  });
  a = await waitDone('p5-8', 'Have Negron fix the model picker in a new thread called Model picker under apex-deck.');
  assert.match(lastReply(a), /separate copy/i);
  assert.equal(a.pendingHandoffs.length, 1);
  assert.equal(a.pendingHandoffs[0].mode, 'isolated');
  const draft = a.pendingHandoffs[0];

  queue.push(prompt => {
    const system = JSON.parse(prompt).messages[0].content;
    assert.ok(system.includes('Never offer to edit a project without a separate copy'), system);
    assert.ok(system.includes('"id":"negron"') && system.includes('"separateCopy":false'), system);
    assert.ok(system.includes('"id":"opussy"') && system.includes('"separateCopy":true'), system);
    assert.ok(system.includes('"id":"cedar"') && system.includes('"separateCopy":true'), system);
    return {
      keepRequest: true,
      reply: 'Editing always requires a separate copy. Would you like me to run this as a read-only review instead?',
      proposedUpdate: { draftId: draft.id, revision: draft.revision, workers: ['negron'], readOnly: true },
    };
  });
  a = await waitDone('p5-9', 'I do not want a separate copy. Can Negron just inspect it?');
  assert.match(lastReply(a), /read-only review instead\?/i);
  assert.equal(a.pendingHandoffs[0].plan ?? null, null);
  a = await waitDone('p5-9b', 'Yes');
  assert.match(lastReply(a), /Negron.*read-only/i);
  assert.doesNotMatch(lastReply(a), /separate copy/i);
  assert.equal(a.pendingHandoffs[0].mode, 'read_only');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['negron']);
  queue.push({ reply: 'Okay, cancelled.' });
  a = await waitDone('p5-10', 'Cancel that too.');
  assert.equal(a.pendingHandoffs.length, 0);

  // 7. Start a real isolated task with Opussy and verify Bug 1 ("Status update?" via app.thread.read) + Bug 3 (trash after accept/archive).
  a = await waitDone('p5-11', 'Have Opussy fix the provider picker in a new thread called Provider picker under apex-deck.');
  assert.equal(a.pendingHandoffs.length, 1);
  assert.equal(a.pendingHandoffs[0].mode, 'isolated');
  a = await waitDone('p5-12', 'Yes');
  const monitor = await eventually('auto monitor', () => host.client.call('monitor_get', { workspaceId: 'apex-deck' }));
  const owner = { workspaceId: 'apex-deck', cwd: apexDeck, hostId: monitor.hostId, conversationId: monitor.conversationId };
  const proposed = await eventually('proposed isolated task', async () => {
    const tasks = (await host.client.call('assistant_tasks_list', { owner })).tasks;
    return tasks.find(task => task.mode === 'isolated') ?? null;
  });
  if (proposed.status === 'proposed') {
    await host.client.call('assistant_task_action', {
      taskId: proposed.id,
      owner,
      revision: proposed.revision,
      action: 'approve',
      mode: 'isolated',
      destination: proposed.destination,
      newWorkerProfiles: [],
      checks: [],
    });
  }
  const job = await eventually('isolated task ready for review', async () => {
    const tasks = (await host.client.call('assistant_tasks_list', { owner })).tasks;
    const failed = tasks.find(task => task.status === 'failed' || task.status === 'needs_you');
    if (failed) throw new Error(`isolated task ended in ${failed.status}: ${failed.result} data=${JSON.stringify(failed.resultData)}`);
    return tasks.find(task => task.status === 'ready_for_review' && task.mode === 'isolated') ?? null;
  }, 20_000);
  const execThreadId = job.executionThreadId;
  assert.ok(execThreadId);

  // Bug 1 check: asking how that thread is going calls app.thread.read on the isolated task thread and succeeds!
  let readToolPrompt = '';
  queue.push({ appCall: { tool: 'app.thread.read', args: { id: execThreadId } } });
  queue.push(prompt => {
    readToolPrompt = prompt;
    return { reply: 'Opussy committed 1086799cd on fix/apex-agent-all-providers.' };
  });
  a = await waitDone('p5-13', 'What is the status of that thread?');
  assert.match(readToolPrompt, /Committed 1086799cd/);
  assert.doesNotMatch(readToolPrompt, /Assign this project to the assistant/i);
  assert.match(lastReply(a), /1086799cd/);

  // Write/manage tool on isolated task thread remains strictly refused (host blocks mutation directly).
  queue.push({ appCall: { tool: 'app.thread.rename', args: { id: execThreadId, title: 'Forbidden Rename' } } });
  a = await waitDone('p5-14', 'Rename that thread to Forbidden Rename.');
  assert.match(lastReply(a), /Assign this project to the assistant|refused|read/i);
  const { rooms } = await host.client.call('chat_list', {});
  const execRoom = rooms.find(r => r.id === execThreadId);
  assert.notEqual(execRoom.title, 'Forbidden Rename');

  // Bug 3 check: after accept + archive, trashing the isolated task thread succeeds on the live daemon (no leaked checkout hold!).
  const accepted = await host.client.call('assistant_task_action', {
    taskId: job.id, owner, revision: job.revision, action: 'accept',
  });
  assert.equal(accepted.status, 'done');
  const archived = await host.client.call('assistant_task_action', {
    taskId: accepted.id, owner, revision: accepted.revision, action: 'archive',
  });
  assert.ok(archived.resultData.archivedAtMs);
  await host.client.call('room_set_trashed', { id: execThreadId, trashed: true });
  const afterTrash = (await host.client.call('chat_list', {})).rooms.find(r => r.id === execThreadId);
  assert.ok(afterTrash.trashedAt);
  await host.client.call('room_set_trashed', { id: execThreadId, trashed: false });
  assert.equal((await host.client.call('chat_list', {})).rooms.find(r => r.id === execThreadId).trashedAt ?? null, null);
});

test('remote owner saved agent picker keeps VPS model visible under local disabledProviders and local ownership works when remote stops', {
  timeout: 60_000,
}, async t => {
  const f = await workspaceFixture(t, 'alfred-p5-remote', { replyForPrompt: () => 'Local Mac reply.' });
  const mac = await f.host('mac');
  const vps = await f.host('vps');
  const vpsProject = f.project('vps-repo');
  const vpsRef = { hostId: vps.hostId, workspaceId: 'vps-repo', cwd: vpsProject };

  const lead = { ...f.profile, id: 'lead', display_name: 'Lead', access: 'read' };
  const vpsOnly = { ...f.profile, id: 'vps-only', display_name: 'VPS model', access: 'full' };
  const remoteShared = { ...f.profile, id: 'shared-id', display_name: 'Remote Shared', access: 'read' };
  const localShared = { ...f.profile, id: 'shared-id', display_name: 'Local Shared', access: 'read' };
  const localDisabled = { ...f.profile, id: 'local-disabled', display_name: 'Local Disabled', access: 'read' };
  const localEnabledOnly = { id: 'local-cli', display_name: 'Local CLI', access: 'read', backend: { kind: 'cli', program: 'sh', args: ['-c', 'echo ok'] } };

  await vps.client.call('session_save', {
    session: {
      version: 1,
      profiles: [lead, vpsOnly, remoteShared],
      workspaces: [{ id: 'vps-repo', name: 'vps-repo', path: vpsProject, hostId: vps.hostId }],
    },
  });
  const vpsAssistantProfile = { ...f.profile, access: 'ask' };
  const vpsAsst = await vps.client.call('personal_create', {
    name: 'Alfred VPS', folder: f.root, profile: vpsAssistantProfile, workspaceVersion: 4,
  });
  await configure(vps, vpsAsst.id, { projects: [{ project: vpsRef, tools: 'full' }], profile: vpsAssistantProfile });
  const { conversationId } = await vps.client.call('monitor_assign', {
    ...vpsRef, hostId: 'local', text: 'Track VPS repo', files: [], threads: [], profile: lead,
  });
  const owner = { ...vpsRef, hostId: 'local', conversationId };
  await vps.client.call('monitor_pause', { ...owner, paused: true });
  const destination = { newThread: true, newThreadTitle: 'Remote picker QA', workers: ['lead'], threadId: null };
  const { eventId } = await vps.client.call('personal_send', { assistantId: vpsAsst.id, requestId: 'vps-src', text: 'Check VPS repo.' });
  const { taskId } = await eventually('vps delegation', async () => {
    const { revision } = await readAssistant(vps, vpsAsst.id);
    try {
      return await vps.client.call('personal_project_delegate', {
        assistantId: vpsAsst.id, expectedRevision: revision, sourceEventId: eventId, project: vpsRef,
        delegationId: 'd1', brief: 'Check VPS repo.', destination, mode: 'read_only', reviewCriteria: [],
      });
    } catch (e) {
      if (/changed|revision/i.test(e.message)) return false;
      throw e;
    }
  });
  const plan = (await vps.client.call('assistant_tasks_list', { owner })).tasks.find(x => x.id === taskId);
  await vps.client.call('assistant_task_action', {
    taskId, owner, revision: plan.revision, action: 'approve', mode: 'read_only', destination, newWorkerProfiles: [], checks: [],
  });
  const roomId = await eventually('vps execution thread', async () => {
    const task = (await vps.client.call('assistant_tasks_list', { owner })).tasks.find(x => x.id === taskId);
    return task?.status === 'ready_for_review' && task.executionThreadId;
  });

  // Wire a real remote backend over the VPS daemon client and exercise openWorkerPicker + filterRemoteWorkerProfiles.
  const conn = hostConnectionStore('paired-vps', 'VPS');
  conn.setStatus({ kind: 'connected', hostId: vps.hostId });
  const vpsBackend = {
    host: { id: 'paired-vps', connection: conn },
    call: (cmd, args) => vps.client.call(cmd, args),
    roomAddParticipant: (id, participant) => vps.client.call('room_add_participant', { id, participant }),
  };
  const pane = { id: roomId, assistantTaskId: taskId, assistantTaskMode: 'read_only', assistantTaskLinked: false };
  const picker = openWorkerPicker(vpsBackend, pane);
  assert.ok(picker);
  const ownerList = await picker.read();
  assert.ok(ownerList && ownerList.profiles.length === 3);

  // Local Mac disables open_ai_compatible providers; remote VPS profiles MUST stay visible!
  const localProfiles = [localShared, localDisabled, localEnabledOnly];
  const filtered = filterRemoteWorkerProfiles(
    localProfiles,
    ownerList,
    profile => profile.backend.kind !== 'open_ai_compatible',
    profile => profile.id !== 'lead',
  );
  assert.deepEqual(filtered.map(p => [p.id, p.display_name]), [
    ['vps-only', 'VPS model'],
    ['shared-id', 'Remote Shared'],
    ['local-cli', 'Local CLI'],
  ]);

  const picked = filtered[0];
  assert.equal(await picker.verify(ownerList, [picked]), true);
  // Read-only enforcement on the real VPS daemon rejects access: 'full' and accepts access: 'read'.
  await assert.rejects(picker.add(picked), /read.only/i);
  await picker.add({ ...picked, access: 'read' });

  // Reconnect invalidates stale picker state.
  conn.setStatus({ kind: 'disconnected' });
  conn.setStatus({ kind: 'connected', hostId: vps.hostId });
  assert.equal(picker.current(), false);
  assert.equal(await picker.read(), null);

  // Restart VPS and verify remote-only "VPS model" persisted in the thread roster.
  await vps.stop();
  await vps.start();
  const afterRestart = await vps.client.call('room_state', { id: roomId });
  assert.deepEqual(afterRestart.snapshot.participants.map(p => [p.id, p.display_name, p.access]), [
    ['lead', 'Lead', 'read'],
    ['vps-only', 'VPS model', 'read'],
  ]);

  // Stop VPS completely and verify local Mac ownership keeps working independently without any VPS.
  await vps.stop();
  await mac.client.call('session_save', { session: { version: 1, profiles: [lead], workspaces: [] } });
  const macAsst = await mac.client.call('personal_create', {
    name: 'Alfred Mac', folder: path.join(f.root, 'mac-home'), profile: lead, workspaceVersion: 4,
  });
  await mac.client.call('personal_send', { assistantId: macAsst.id, requestId: 'local-only', text: 'Still working locally?' });
  const localDone = await eventually('local Mac reply without VPS', async () => {
    const a = await readAssistant(mac, macAsst.id);
    return a.messages.some(m => m.text === 'Local Mac reply.') ? a : null;
  });
  assert.equal(localDone.hostId, mac.hostId);
});

test('full-access read-only restriction before explicit destination never dispatches to wrong thread, and proposedUpdate validates changes by role', {
  timeout: 120_000,
  skip: process.platform === 'win32' && 'Uses POSIX fixture agent shim.',
}, async t => {
  async function setupDaemon(access) {
    const queue = [];
    const f = await workspaceFixture(t, `alfred-p5-routing-${access}`, {
      replyForPrompt: prompt => {
        const next = queue.shift();
        if (typeof next === 'function') return next(prompt);
        return next ?? { reply: 'Unexpected extra model call.' };
      },
    });
    fs.writeFileSync(
      path.join(f.tools, 'claude'),
      fakeClaudeScript('Fixture review completed.'),
      { mode: 0o755 },
    );
    const host = await f.host('mac');
    const apexDeck = f.project('apex-deck');
    const otherProject = f.project('other-proj');
    const project = { hostId: host.hostId, workspaceId: 'apex-deck', cwd: apexDeck };
    const otherRef = { hostId: host.hostId, workspaceId: 'other-proj', cwd: otherProject };

    const alfredProfile = { ...f.profile, access };
    const opussy = { id: 'opussy', display_name: 'Opussy', access: 'edits', backend: { kind: 'agent', tool: 'claude_code', model: null } };
    const methos = { id: 'methos', display_name: 'Methos', access: 'edits', backend: { kind: 'agent', tool: 'claude_code', model: null } };
    const negron = { ...f.profile, id: 'negron', display_name: 'Negron', access: 'read' };
    const cedar = { id: 'cedar', display_name: 'Cedar', access: 'edits', backend: { kind: 'agent', tool: 'claude_code', model: null } };

    await host.client.call('room_create', {
      id: 'existing-methos',
      cwd: apexDeck,
      options: { policy: 'mention', max_bot_hops: 0 },
      participants: [opussy],
    });
    await host.client.call('chat_update_meta', { id: 'existing-methos', title: 'Methos' });
    await host.client.call('room_create', {
      id: 'existing-cedar',
      cwd: apexDeck,
      options: { policy: 'mention', max_bot_hops: 0 },
      participants: [cedar, opussy],
    });
    await host.client.call('chat_update_meta', { id: 'existing-cedar', title: 'Cedar Work' });
    await host.client.call('session_save', {
      session: {
        version: 1,
        profiles: [alfredProfile, opussy, methos, negron],
        workspaces: [
          { id: 'apex-deck', name: 'apex-deck', path: apexDeck, hostId: host.hostId },
          { id: 'other-proj', name: 'other-proj', path: otherProject, hostId: host.hostId },
        ],
        panes: [
          { id: 'existing-methos', kind: 'chat', workspaceId: 'apex-deck', title: 'Methos' },
          { id: 'existing-cedar', kind: 'chat', workspaceId: 'apex-deck', title: 'Cedar Work' },
        ],
      },
    });

    const created = await host.client.call('personal_create', {
      name: 'Alfred',
      folder: f.root,
      profile: alfredProfile,
      workspaceVersion: 4,
    });
    const assistantId = created.id;
    await configure(host, assistantId, {
      projects: [
        { project, tools: 'full' },
        { project: otherRef, tools: 'full' },
      ],
      profile: alfredProfile,
    });
    await host.client.call('personal_configure', {
      assistantId,
      settings: { modes: { read: 'auto', write: 'ask', send: 'ask', spend: 'ask' } },
    });
    const waitDone = async (requestId, text) => {
      const sent = await host.client.call('personal_send', { assistantId, requestId, text });
      return eventually(`event ${requestId} done`, async () => {
        const a = await readAssistant(host, assistantId);
        return a.events.some(e => e.id === sent.eventId && e.state === 'done') ? a : null;
      });
    };
    return { queue, project, waitDone, host, apexDeck };
  }

  // 1. Full access: exclusions, quoted/missing/ambiguous/partial destinations never dispatch to a wrong thread.
  for (const [tag, worker, text, modelDest, expectKind, expectedSlot, expectedThread] of [
    ['before', 'methos', 'Have Methos review the avatar without editing in the Methos thread in apex-deck.', null, 'ask', 'workers', 'existing-methos'],
    ['after', 'methos', 'Have Methos review the avatar in the Methos thread in apex-deck without editing.', null, 'ask', 'workers', 'existing-methos'],
    ['missing', 'methos', 'Have Methos review the avatar without editing in the Missing thread in apex-deck.', null, 'ask', 'thread', null],
    ['missing-quoted', 'methos', 'Have Methos review the avatar in the “Missing” thread in apex-deck.', null, 'ask', 'thread', null],
    ['missing-after', 'methos', 'Have Methos review the avatar in thread “Missing” in apex-deck.', null, 'ask', 'thread', null],
    ['no-need-nonmember', 'methos', 'Have Methos review the avatar in the Methos thread in apex-deck. No need for a new thread.', null, 'ask', 'workers', 'existing-methos'],
    ['brand-new-negated', 'methos', 'Have Methos review the avatar in the Methos thread in apex-deck instead of creating a brand new thread.', null, 'ask', 'workers', 'existing-methos'],
    ['ambiguous', 'opussy', 'Have Opussy review the avatar in the Methos thread or the Cedar Work thread in apex-deck.', null, 'ask', 'thread', null],
    ['longer-name', 'opussy', 'Have Opussy review the avatar in the Methos follow-up thread in apex-deck.', null, 'ask', 'thread', null],
    ['nonmember-quoted', 'methos', 'Have Methos review the avatar without editing in the “Methos” thread in apex-deck.', null, 'ask', 'workers', 'existing-methos'],
    ['negated-model', 'opussy', 'Have Opussy review the avatar in apex-deck, not in the Methos thread.', { workers: ['opussy'], threadId: 'existing-methos' }, 'ask', 'thread', null],
    ['reuse-excluded', 'opussy', "Have Opussy review the avatar in apex-deck, but don't reuse the Methos thread.", null, 'exclude', null, 'existing-methos'],
    ['post-excluded', 'opussy', "Have Opussy review the avatar in apex-deck, but don't post it in the Methos thread.", null, 'exclude', null, 'existing-methos'],
    ['member-quoted', 'opussy', 'Have Opussy review the avatar without editing in the “Methos” thread in apex-deck.', null, 'existing', null, 'existing-methos'],
  ]) {
    const { queue, project, waitDone, host, apexDeck } = await setupDaemon('full');
    queue.push({
      reply: 'Checking.',
      delegations: [{
        project,
        brief: 'Review the avatar',
        destination: modelDest ?? { workers: [worker], newThread: true, newThreadTitle: 'New grid' },
        mode: 'read_only',
      }],
    });
    const a = await waitDone(`routing-${tag}`, text);
    const monitor = await host.client.call('monitor_get', { workspaceId: 'apex-deck' });
    let tasks = [];
    if (monitor) {
      const owner = { workspaceId: 'apex-deck', cwd: apexDeck, hostId: monitor.hostId, conversationId: monitor.conversationId };
      tasks = (await host.client.call('assistant_tasks_list', { owner })).tasks;
    }
    if (expectKind === 'ask') {
      assert.equal(tasks.length, 0, `${tag}: must not start work in a wrong thread`);
      assert.equal(a.pendingHandoffs.length, 1, tag);
      assert.equal(a.pendingHandoffs[0].missing, expectedSlot, tag);
      assert.equal(a.pendingHandoffs[0].destination?.threadId ?? null, expectedThread, tag);
    } else if (expectKind === 'exclude') {
      for (const task of tasks) {
        assert.notEqual(task.destination?.threadId ?? null, expectedThread, `${tag}: dispatched to excluded thread`);
      }
    } else if (expectKind === 'existing') {
      assert.ok(tasks.length >= 1, `${tag}: expected task in existing thread`);
      for (const task of tasks) {
        assert.equal(task.destination?.threadId ?? null, expectedThread, `${tag}: wrong existing thread`);
      }
    }
  }

  // 2. Role-based proposedUpdate validation, UTF-8 title correction, and no silent reviewer removal on a live daemon.
  const { queue, waitDone, host } = await setupDaemon('ask');
  let a = await waitDone(
    'pv-start',
    'Have Opussy check the avatar pixels in a new thread called Avatar under apex-deck, read-only.',
  );
  assert.equal(a.pendingHandoffs.length, 1);

  for (const [id, reply, fields, expectAccepted] of [
    ['worker', 'Should I use the existing conversation “Methos”?', { threadId: 'existing-methos', workers: ['methos'] }, false],
    ['thread', 'Should I give it to Methos instead?', { threadId: 'existing-methos' }, false],
    ['title', 'Should I have Methos review it?', { workers: ['methos'], newThreadTitle: 'Billing' }, false],
    ['project', 'Should I have Methos review it?', { workers: ['methos'], workspaceId: 'other-proj' }, false],
    ['verb-title', 'Should I have Methos review it?', { workers: ['methos'], newThreadTitle: 'Review' }, false],
    ['title-project', 'Should I have Methos review it in a new thread called “other-proj”?', { workers: ['methos'], newThreadTitle: 'other-proj', workspaceId: 'other-proj' }, false],
    ['rename-project', 'Should I rename the thread to other-proj?', { newThreadTitle: 'other-proj', workspaceId: 'other-proj' }, false],
    ['valid', 'Should I have Methos review it?', { workers: ['methos'] }, true],
  ]) {
    const d = a.pendingHandoffs[0];
    assert.equal(d.destination.newThreadTitle, 'Avatar', id);
    assert.deepEqual(d.destination.workers, ['opussy'], id);
    assert.equal(d.project.workspaceId, 'apex-deck', id);
    queue.push({ keepRequest: true, reply, proposedUpdate: { draftId: d.id, revision: d.revision, ...fields } });
    a = await waitDone(`pv-${id}`, 'What about the other option?');
    assert.equal(queue.length, 0, id);
    const accepted = Boolean(a.pendingHandoffs[0].clarification);
    assert.equal(accepted, expectAccepted, `proposedUpdate case ${id}`);
  }
  a = await waitDone('pv-confirm-valid', 'Yes');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['methos']);
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'Avatar');
  assert.equal(a.pendingHandoffs[0].project.workspaceId, 'apex-deck');

  // 3. Multibyte UTF-8 title correction completes cleanly without panic and selects QA.
  a = await waitDone('utf8-rename', "Yes, don't call it 日本語, call it QA.");
  assert.equal(/panicked at|char boundary/.test(host.error), false, host.error);
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'QA');

  // 4. Two-reviewer draft: access-only question ("read-only") cannot silently drop a reviewer.
  const twoDaemon = await setupDaemon('ask');
  let two = await twoDaemon.waitDone(
    'two-start',
    'Have Opussy and Methos check the avatar pixels in a new thread called Avatar under apex-deck, read-only.',
  );
  const twoDraft = two.pendingHandoffs[0];
  assert.deepEqual(twoDraft.destination.workers, ['opussy', 'methos']);
  twoDaemon.queue.push({
    keepRequest: true,
    reply: 'Should I keep this review read-only?',
    proposedUpdate: { draftId: twoDraft.id, revision: twoDraft.revision, readOnly: true, workers: ['opussy'] },
  });
  two = await twoDaemon.waitDone('two-mode', 'What access will they have?');
  assert.equal(twoDaemon.queue.length, 0);
  assert.equal(Boolean(two.pendingHandoffs[0].clarification), false);
  assert.deepEqual(two.pendingHandoffs[0].destination.workers, ['opussy', 'methos']);
});
