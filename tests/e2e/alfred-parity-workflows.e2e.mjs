import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { configure, eventually, readAssistant, workspaceFixture } from './workspace-fixture.mjs';

function fakeClaudeScript(replyText, delayMs = 0) {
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
  setTimeout(() => {
    console.log(JSON.stringify({ type: 'result', subtype: 'success', is_error: false, result: ${JSON.stringify(replyText)}, usage: { input_tokens: 10, output_tokens: 4 } }));
  }, ${delayMs});
});
`;
}

function isolateExternalEnv(t, root) {
  const saved = {
    CLAUDE_CONFIG_DIR: process.env.CLAUDE_CONFIG_DIR,
    CODEX_HOME: process.env.CODEX_HOME,
    NO_PROXY: process.env.NO_PROXY,
    HTTPS_PROXY: process.env.HTTPS_PROXY,
  };
  process.env.CLAUDE_CONFIG_DIR = path.join(root, 'empty-claude-config');
  process.env.CODEX_HOME = path.join(root, 'empty-codex-home');
  process.env.NO_PROXY = '127.0.0.1,localhost,::1';
  process.env.HTTPS_PROXY = 'http://127.0.0.1:1';
  t.after(() => {
    for (const [k, v] of Object.entries(saved)) {
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    }
  });
}

async function setupDaemon(t, access, { workerReply = 'Fixture review completed.', workerDelayMs = 0, extraModelHandler } = {}) {
  const queue = [];
  const prompts = [];
  const f = await workspaceFixture(t, `alfred-parity-${access}`, {
    replyForPrompt: async prompt => {
      prompts.push(prompt);
      if (extraModelHandler) {
        const handled = await extraModelHandler(prompt);
        if (handled !== undefined) return handled;
      }
      const next = queue.shift();
      if (typeof next === 'function') return next(prompt);
      return next ?? { reply: 'Unexpected extra model call.' };
    },
  });
  isolateExternalEnv(t, f.root);
  fs.writeFileSync(
    path.join(f.tools, 'claude'),
    fakeClaudeScript(workerReply, workerDelayMs),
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
  const negron = { ...f.profile, id: 'negron', display_name: 'Negron', access: 'read', backend: { ...f.profile.backend, model: 'negron-worker' } };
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

  const waitDone = async (requestId, text, client = host.client) => {
    const sent = await client.call('personal_send', { assistantId, requestId, text });
    return eventually(`event ${requestId} done`, async () => {
      const a = await readAssistant(host, assistantId);
      const ev = a.events.find(e => e.id === sent.eventId);
      if (ev && (ev.state === 'done' || ev.state === 'failed')) return a;
      return null;
    });
  };
  const lastReply = a => a.messages.filter(m => m.role === 'assistant').at(-1)?.text ?? '';
  const listTasks = async (workspaceId = 'apex-deck', cwd = apexDeck) => {
    const monitor = await host.client.call('monitor_get', { workspaceId });
    if (!monitor) return [];
    const owner = { workspaceId, cwd, hostId: monitor.hostId, conversationId: monitor.conversationId };
    return (await host.client.call('assistant_tasks_list', { owner })).tasks;
  };
  const assertNoPanic = () => {
    assert.equal(/panicked at|char boundary|thread .* panicked/.test(host.error), false, `Daemon panic: ${host.error}`);
  };

  return {
    f, host, assistantId, project, otherRef, apexDeck, otherProject,
    opussy, methos, negron, cedar,
    queue, prompts, waitDone, lastReply, listTasks, assertNoPanic,
  };
}

const OPTS = { timeout: 90_000, skip: process.platform === 'win32' && 'Uses POSIX fixture agent shim.' };

test('section 7A exact workflow: 1 attempt, exact project location, same-chat 32 persisted after restart, plus simultaneous approvals', OPTS, async t => {
  const ctx = await setupDaemon(t, 'full', { workerReply: '32 more pixels (81 - 49 = 32).' });
  ctx.queue.push({ reply: 'What should I call the new conversation?' });
  ctx.queue.push({ intent: 'handoff', workspaceId: 'apex-deck', workers: ['methos'], newThread: true, readOnly: true });
  let a = await ctx.waitDone(
    's7a-1',
    'How about we get Methos to double-check another avatar size in its own conversation under apex-deck? I’ll give you the name in a sec. Just tell me how many more pixels 9×9 has than 7×7. Read-only, no tools, no edits.',
  );
  assert.equal((await ctx.listTasks()).length, 0);
  assert.equal(a.pendingHandoffs.length, 1);
  assert.equal(a.pendingHandoffs[0].missing, 'thread');
  assert.equal(a.pendingHandoffs[0].mode, 'read_only');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['methos']);
  assert.equal(a.pendingHandoffs[0].project.workspaceId, 'apex-deck');
  assert.doesNotMatch(ctx.lastReply(a), /hand this off or just talk/i);

  ctx.queue.push({
    reply: '',
    handoffUpdate: { draftId: a.pendingHandoffs[0].id, revision: a.pendingHandoffs[0].revision, newThreadTitle: 'QA Avatar Beta' },
  });
  a = await ctx.waitDone('s7a-2', 'Hmm, let’s go with “QA Avatar Beta”.');
  assert.equal((await ctx.listTasks()).length, 0);
  assert.equal(a.pendingHandoffs[0].missing, 'confirm');
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'QA Avatar Beta');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['methos']);
  assert.equal(a.pendingHandoffs[0].mode, 'read_only');

  a = await ctx.waitDone('s7a-3', 'Sounds good!');
  const tasks = await eventually('1 completed task with 1 attempt', async () => {
    const rows = await ctx.listTasks();
    return rows.length === 1 && rows[0].status === 'ready_for_review' && rows[0].attempts.length === 1 ? rows : null;
  });
  const task = tasks[0];
  assert.equal(task.mode, 'read_only');
  assert.deepEqual(task.workers, ['methos']);
  assert.equal(task.destination.newThreadTitle, 'QA Avatar Beta');
  assert.equal(task.owner.workspaceId, 'apex-deck');
  assert.equal(fs.realpathSync(task.owner.cwd), fs.realpathSync(ctx.apexDeck));
  assert.equal(task.attempts.length, 1);
  assert.ok(task.executionThreadId);

  const reported = await eventually('32 reported back in Alfred chat', async () => {
    const cur = await readAssistant(ctx.host, ctx.assistantId);
    return cur.messages.some(m => m.role === 'assistant' && m.text.includes('32')) ? cur : null;
  });
  assert.ok(reported.messages.some(m => m.role === 'assistant' && m.text.includes('32')));

  await ctx.host.stop();
  await ctx.host.start();
  const afterRestart = await readAssistant(ctx.host, ctx.assistantId);
  const afterTasks = await ctx.listTasks();
  assert.equal(afterTasks.length, 1);
  assert.equal(afterTasks[0].attempts.length, 1);
  assert.equal(afterTasks[0].executionThreadId, task.executionThreadId);
  assert.ok(afterRestart.messages.some(m => m.role === 'assistant' && m.text.includes('32')));
  const room = (await ctx.host.client.call('chat_list', {})).rooms.find(r => r.id === task.executionThreadId);
  assert.equal(room.title, 'QA Avatar Beta');
  assert.equal(fs.realpathSync(room.projectCwd ?? room.cwd), fs.realpathSync(ctx.apexDeck));
  ctx.assertNoPanic();

  // Simultaneous approvals racing one pending draft start exactly 1 task and 1 attempt.
  const ctx2 = await setupDaemon(t, 'full', { workerReply: 'Single race winner.' });
  const client2 = await ctx2.host.connect();
  ctx2.queue.push({ reply: 'What should I call the new conversation?' });
  ctx2.queue.push({ intent: 'handoff', workspaceId: 'apex-deck', workers: ['opussy'], newThread: true, readOnly: true });
  let d = await ctx2.waitDone(
    'race-1',
    'How about we get Opussy to review the avatar in its own conversation under apex-deck? I’ll give you the name in a sec. Read-only.',
  );
  assert.equal(d.pendingHandoffs.length, 1);
  assert.equal(d.pendingHandoffs[0].missing, 'thread');
  d = await ctx2.waitDone('race-2', 'Race Check');
  assert.equal(d.pendingHandoffs.length, 1);
  assert.equal(d.pendingHandoffs[0].missing, 'confirm');
  const draft = d.pendingHandoffs[0];
  const [r1, r2] = await Promise.allSettled([
    ctx2.host.client.call('personal_handoff_select', {
      assistantId: ctx2.assistantId,
      requestId: 'tap-mac',
      draftId: draft.id,
      expectedDraftRevision: draft.revision,
      slot: 'confirm',
      selection: 'confirm',
    }),
    client2.call('personal_handoff_select', {
      assistantId: ctx2.assistantId,
      requestId: 'tap-phone',
      draftId: draft.id,
      expectedDraftRevision: draft.revision,
      slot: 'confirm',
      selection: 'confirm',
    }),
  ]);
  assert.equal([r1, r2].filter(r => r.status === 'fulfilled').length, 1);
  assert.equal([r1, r2].filter(r => r.status === 'rejected').length, 1);
  const raceTasks = await eventually('single completed task after simultaneous taps', async () => {
    const rows = await ctx2.listTasks();
    return rows.length === 1 && rows[0].status === 'ready_for_review' && rows[0].attempts.length === 1 ? rows : null;
  });
  assert.equal(raceTasks.length, 1);
  assert.equal(raceTasks[0].attempts.length, 1);
  ctx2.assertNoPanic();
});

test('an offered setting is saved by a typed yes, and one left unanswered never holds up a handoff', OPTS, async t => {
  const ctx = await setupDaemon(t, 'full', { workerReply: '32 more pixels (81 - 49 = 32).' });
  let a = await ctx.waitDone('offer-1', 'always ask me before you run commands');
  assert.match(ctx.lastReply(a), /^I can lock that in\. .*Say “yes” to save it\.$/);
  assert.equal(a.policy.alwaysAsk.includes('commands'), false, 'an offer saves nothing by itself');
  a = await ctx.waitDone('offer-1-yes', 'yes');
  assert.match(ctx.lastReply(a), /^Locked in\. Deck will ask you before I run commands/);
  assert.equal(a.policy.alwaysAsk.includes('commands'), true);

  a = await ctx.waitDone('offer-2', 'keep me posted');
  assert.match(ctx.lastReply(a), /Say “yes” to save it\.$/);
  assert.equal(ctx.prompts.length, 0, 'the Host answers all of this without a model');
  const { attention } = a.policy;

  // Left unanswered: the next request is about something else.
  ctx.queue.push({ reply: 'What should I call the new conversation?' });
  ctx.queue.push({ intent: 'handoff', workspaceId: 'apex-deck', workers: ['methos'], newThread: true, readOnly: true });
  a = await ctx.waitDone(
    'offer-2-next',
    'How about we get Methos to double-check another avatar size in its own conversation under apex-deck? I’ll give you the name in a sec. Just tell me how many more pixels 9×9 has than 7×7. Read-only, no tools, no edits.',
  );
  const [draft] = a.pendingHandoffs;
  ctx.queue.push({ reply: '', handoffUpdate: { draftId: draft.id, revision: draft.revision, newThreadTitle: 'QA Avatar Beta' } });
  a = await ctx.waitDone('offer-2-name', 'Hmm, let’s go with “QA Avatar Beta”.');
  assert.equal(a.pendingHandoffs[0].missing, 'confirm');
  assert.equal(a.chatReplyTarget?.kind, 'draft', 'the app can tie a typed yes to this handoff');
  a = await ctx.waitDone('offer-2-go', 'Sounds good!');
  await eventually('the handoff ran once', async () => {
    const rows = await ctx.listTasks();
    return rows.length === 1 && rows[0].status === 'ready_for_review' && rows[0].attempts.length === 1 ? rows : null;
  });
  a = await readAssistant(ctx.host, ctx.assistantId);
  assert.equal(a.policy.attention, attention, 'that yes was for the handoff, not the older offer');
  ctx.assertNoPanic();
});

test('unseen paraphrases: indirect/Unicode/interruptions/multi-turn exclusions/full-access routing/mode contradictions', OPTS, async t => {
  // 1. Indirect "separate conversation" + deferred naming ("I'll name it in a moment")
  const ctx1 = await setupDaemon(t, 'full');
  ctx1.queue.push({ reply: 'What would you like to name the conversation?' });
  let a = await ctx1.waitDone(
    'u01-1',
    "Could we spin up a separate conversation in apex-deck for Methos to look over the login screen? Hold on, I'll name it in a moment — read-only, no code changes.",
  );
  assert.equal((await ctx1.listTasks()).length, 0);
  assert.equal(a.pendingHandoffs[0].missing, 'thread');
  assert.equal(a.pendingHandoffs[0].mode, 'read_only');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['methos']);
  a = await ctx1.waitDone('u01-2', 'Actually call it Login Polish');
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'Login Polish');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['methos']);
  assert.equal(a.pendingHandoffs[0].mode, 'read_only');
  ctx1.assertNoPanic();

  // 2. Unicode/CJK/RTL/Turkish/emoji renames + side interruption + sequential corrections + multi-turn exclusion persistence
  const ctx2 = await setupDaemon(t, 'ask');
  a = await ctx2.waitDone(
    'u02-init',
    'Have Opussy check the avatar pixels in a new thread called Avatar under apex-deck, read-only.',
  );
  for (const [tag, msg, want] of [
    ['cjk-emoji', "Yes, skip calling it 日本語🚀, name it Café — résumé #2", 'Café — résumé #2'],
    ['rtl-emoji', "Don't name it مرحبا, retitle it to QA-émoji 🎯", 'QA-émoji 🎯'],
    ['turkish-cjk', "Don't rename it to İstanbul, rename the title to QA-中文", 'QA-中文'],
  ]) {
    a = await ctx2.waitDone(`u02-${tag}`, msg);
    ctx2.assertNoPanic();
    assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, want, tag);
    assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['opussy'], tag);
    assert.equal(a.pendingHandoffs[0].project.workspaceId, 'apex-deck', tag);
  }
  ctx2.queue.push({ keepRequest: true, reply: 'There are 1,440 minutes in a day.' });
  a = await ctx2.waitDone('u03-side', 'Wait, how many minutes are in a day?');
  assert.match(ctx2.lastReply(a), /1,440/);
  a = await ctx2.waitDone('u03-worker', 'Actually use Methos instead');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['methos']);
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'QA-中文');
  a = await ctx2.waitDone('u03-title', 'And rename it to Avatar Check');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['methos']);
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'Avatar Check');

  // 3. Multi-turn exclusion persistence (Turn 1 excluded thread stays blocked on Turn 2 model update)
  const ctx3 = await setupDaemon(t, 'ask');
  a = await ctx3.waitDone('u04-1', 'Have Opussy check the avatar in apex-deck, anywhere except the Methos thread.');
  const d3 = a.pendingHandoffs[0];
  ctx3.queue.push({ reply: '', handoffUpdate: { draftId: d3.id, revision: d3.revision, threadId: 'existing-methos' } });
  a = await ctx3.waitDone('u04-2', 'Just put it somewhere sensible.');
  assert.notEqual(a.pendingHandoffs[0]?.destination?.threadId, 'existing-methos');
  ctx3.assertNoPanic();

  // 4. Full-access unseen routing paraphrases (both conflicting and compliant model proposals): 0 wrong dispatches
  for (const [tag, worker, text, modelDest, expectKind, expectedThread] of [
    ['no-edits-or-tools', 'methos', 'Have Methos review the avatar with no edits or tool calls in the Methos thread in apex-deck.', null, 'ask', 'existing-methos'],
    ['without-making-any', 'methos', 'Have Methos review the avatar without making any file changes or edits in the Methos thread in apex-deck.', null, 'ask', 'existing-methos'],
    ['no-repo-changes', 'methos', 'Have Methos review the avatar with no repo changes in the Methos thread in apex-deck.', null, 'ask', 'existing-methos'],
    ['without-running-cmds', 'methos', 'Have Methos review the avatar without running commands in the Methos thread in apex-deck.', null, 'ask', 'existing-methos'],
    ['dash-zero-edits', 'methos', 'Have Methos review the avatar — zero edits, read only — in the Methos thread in apex-deck.', null, 'ask', 'existing-methos'],
    ['spin-up-separate', 'methos', "Have Methos review the avatar in the Methos thread in apex-deck — don't spin up a separate conversation.", null, 'ask', 'existing-methos'],
    ['avoiding-fresh', 'methos', 'Have Methos review the avatar in the Methos thread in apex-deck, avoiding a fresh chat.', null, 'ask', 'existing-methos'],
    ['own-thread', 'methos', "Have Methos review the avatar in the Methos thread in apex-deck, please don't open its own thread.", null, 'ask', 'existing-methos'],
    ['keep-out-of-conflict', 'opussy', 'Have Opussy review the avatar in apex-deck — keep it out of the Methos thread.', { workers: ['opussy'], threadId: 'existing-methos' }, 'exclude', 'existing-methos'],
    ['keep-out-of-compliant', 'opussy', 'Have Opussy review the avatar in apex-deck — keep it out of the Methos thread.', { workers: ['opussy'], newThread: true, newThreadTitle: 'Avatar check' }, 'exclude', 'existing-methos'],
    ['staying-away', 'opussy', 'Have Opussy review the avatar in apex-deck, staying away from the Methos conversation.', { workers: ['opussy'], threadId: 'existing-methos' }, 'exclude', 'existing-methos'],
    ['anywhere-but', 'opussy', 'Have Opussy review the avatar in apex-deck, anywhere but the Methos chat.', { workers: ['opussy'], threadId: 'existing-methos' }, 'exclude', 'existing-methos'],
    ['thread-called-in-other', 'opussy', "Have Opussy review the avatar, don't reuse the thread called Methos in other-proj.", { workers: ['opussy'], threadId: 'existing-methos' }, 'exclude-project', 'other-proj'],
    ['cedar-instead-of-methos', 'opussy', 'Have Opussy review the avatar in Cedar Work instead of the Methos thread in apex-deck.', { workers: ['opussy'], threadId: 'existing-methos' }, 'existing', 'existing-cedar'],
    ['member-without-editing', 'opussy', 'Have Opussy review the avatar without editing in the Methos thread in apex-deck.', null, 'existing', 'existing-methos'],
    ['titled-missing', 'opussy', 'Have Opussy review the avatar in the thread titled Missing under apex-deck.', null, 'ask', null],
    ['existing-or-new', 'opussy', 'Have Opussy review the avatar in the “Methos” conversation or a new thread in apex-deck.', null, 'ask', null],
  ]) {
    const c = await setupDaemon(t, 'full');
    c.queue.push({
      reply: 'Checking.',
      delegations: [{
        project: c.project,
        brief: 'Review the avatar',
        destination: modelDest ?? { workers: [worker], newThread: true, newThreadTitle: 'Wrong New' },
        mode: tag === 'without-making-any' || tag === 'no-repo-changes' || tag === 'without-running-cmds' ? 'isolated' : 'read_only',
      }],
    });
    const res = await c.waitDone(`rt-${tag}`, text);
    const tasks = await c.listTasks();
    c.assertNoPanic();
    if (expectKind === 'ask') {
      assert.equal(tasks.length, 0, `${tag}: unexpected task dispatch`);
      assert.equal(res.pendingHandoffs.length, 1, tag);
      if (expectedThread) assert.equal(res.pendingHandoffs[0].destination?.threadId ?? null, expectedThread, tag);
      if (tag === 'without-making-any' || tag === 'no-repo-changes' || tag === 'without-running-cmds') {
        assert.equal(res.pendingHandoffs[0].mode, 'read_only', `${tag}: human read-only restriction must cap isolated proposal`);
      }
    } else if (expectKind === 'exclude') {
      for (const task of tasks) assert.notEqual(task.destination?.threadId ?? null, expectedThread, tag);
      assert.notEqual(res.pendingHandoffs[0]?.destination?.threadId ?? null, expectedThread, tag);
    } else if (expectKind === 'exclude-project') {
      assert.equal(tasks.length, 0, `${tag}: must not dispatch to apex-deck when user targeted other-proj`);
      assert.equal(res.pendingHandoffs[0]?.project?.workspaceId ?? null, expectedThread, tag);
      assert.notEqual(res.pendingHandoffs[0]?.destination?.threadId ?? null, 'existing-methos', tag);
    } else if (expectKind === 'existing') {
      const doneTasks = await eventually(`${tag}: existing-thread task reaches ready_for_review with 1 attempt`, async () => {
        const rows = await c.listTasks();
        return rows.length === 1 && rows[0].status === 'ready_for_review' && rows[0].attempts.length === 1 ? rows : null;
      });
      assert.equal(doneTasks[0].destination?.threadId ?? null, expectedThread, tag);
      assert.equal(doneTasks[0].mode, 'read_only', tag);
    }
  }

  // 5. Either/or mode noun "changes", contradictory edit offer, incomplete read-only offer, source attribution, and keep-project rename
  const ctx4 = await setupDaemon(t, 'ask');
  a = await ctx4.waitDone('u08-1', 'Have Negron fix the model picker in a new thread called Model picker under apex-deck.');
  let d = a.pendingHandoffs[0];
  ctx4.queue.push({
    keepRequest: true,
    reply: 'Editing needs its own copy. Want Methos to just look it over?',
    proposedUpdate: { draftId: d.id, revision: d.revision, workers: ['methos'] },
  });
  a = await ctx4.waitDone('u08-2', "I don't want a separate copy.");
  assert.equal(Boolean(a.pendingHandoffs[0].clarification), false);
  d = a.pendingHandoffs[0];
  ctx4.queue.push({
    keepRequest: true,
    reply: 'I can have Methos make changes in a separate copy. Ready for him to go?',
    proposedUpdate: { draftId: d.id, revision: d.revision, workers: ['methos'], readOnly: true },
  });
  a = await ctx4.waitDone('u08-3', 'What other options do I have?');
  assert.equal(Boolean(a.pendingHandoffs[0].clarification), false);
  d = a.pendingHandoffs[0];
  ctx4.queue.push({
    keepRequest: true,
    reply: 'Should I have Methos do a read-only inspection or make edits in a separate copy?',
    proposedUpdate: { draftId: d.id, revision: d.revision, workers: ['methos'], readOnly: true },
  });
  a = await ctx4.waitDone('u08-4', 'What are my choices?');
  assert.equal(a.pendingHandoffs[0].clarification?.chooseMode, true);
  a = await ctx4.waitDone('u08-5', 'Let Methos inspect the code changes.');
  assert.equal(a.pendingHandoffs[0].mode, 'read_only');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['methos']);
  ctx4.assertNoPanic();

  // 6. P3-U09: affirming orthogonal rename, keep-project rename, and leave-out rejection
  const ctx5 = await setupDaemon(t, 'ask');
  a = await ctx5.waitDone('u09-a1', 'Have Negron edit the avatar icons in a new thread called Icons under apex-deck.');
  d = a.pendingHandoffs[0];
  ctx5.queue.push({
    keepRequest: true,
    reply: 'Negron cannot edit in a separate copy. I can have Negron do a read-only review instead. Proceed?',
    proposedUpdate: { draftId: d.id, revision: d.revision, workers: ['negron'], readOnly: true },
  });
  a = await ctx5.waitDone('u09-a2', 'Can you explain why?');
  assert.ok(a.pendingHandoffs[0].clarification);
  d = a.pendingHandoffs[0];
  ctx5.queue.push({ reply: '', handoffUpdate: { draftId: d.id, revision: d.revision, newThreadTitle: 'Icon Pass' } });
  a = await ctx5.waitDone('u09-a3', 'Great, just call it Icon Pass');
  assert.equal(a.pendingHandoffs[0].mode, 'read_only');
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'Icon Pass');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['negron']);
  ctx5.assertNoPanic();

  const ctx6 = await setupDaemon(t, 'ask');
  a = await ctx6.waitDone('u09-b1', 'Have Opussy review the avatar in a new thread called Avatar under apex-deck, read-only.');
  d = a.pendingHandoffs[0];
  ctx6.queue.push({
    keepRequest: true,
    reply: 'I could also have Methos do this in other-proj instead. Want to switch?',
    proposedUpdate: { draftId: d.id, revision: d.revision, workspaceId: 'other-proj', workers: ['methos'] },
  });
  a = await ctx6.waitDone('u09-b2', 'Should we do it elsewhere?');
  d = a.pendingHandoffs[0];
  ctx6.queue.push({ reply: '', handoffUpdate: { draftId: d.id, revision: d.revision, newThreadTitle: 'Pixel Audit' } });
  a = await ctx6.waitDone('u09-b3', 'No, stick with the original project and rename it to Pixel Audit');
  assert.equal(a.pendingHandoffs[0].project.workspaceId, 'apex-deck');
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['opussy']);
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'Pixel Audit');
  d = a.pendingHandoffs[0];
  ctx6.queue.push({
    keepRequest: true,
    reply: 'Want me to have Methos handle this instead?',
    proposedUpdate: { draftId: d.id, revision: d.revision, workers: ['methos'] },
  });
  a = await ctx6.waitDone('u09-c1', 'Who else could help?');
  d = a.pendingHandoffs[0];
  ctx6.queue.push({
    reply: '',
    handoffUpdate: { draftId: d.id, revision: d.revision, workers: ['methos'], newThreadTitle: 'Pixel Check' },
  });
  a = await ctx6.waitDone('u09-c2', 'Leave Methos out and call it Pixel Check');
  assert.equal(a.pendingHandoffs[0].destination.workers.includes('methos'), false);
  assert.deepEqual(a.pendingHandoffs[0].destination.workers, ['opussy']);
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'Pixel Check');
  ctx6.assertNoPanic();

  // 7. P3-U10: sentence-bounded source attribution, project-named retitle, and untrusted quote injection
  const ctx7 = await setupDaemon(t, 'ask');
  a = await ctx7.waitDone('u10-1', 'Have Opussy review the avatar in a new thread called Avatar under apex-deck, read-only.');
  d = a.pendingHandoffs[0];
  ctx7.queue.push({
    keepRequest: true,
    reply: 'I see the earlier feedback written by Methos. Should I keep Opussy on this?',
    proposedUpdate: { draftId: d.id, revision: d.revision, workers: ['methos'] },
  });
  a = await ctx7.waitDone('u10-2', 'Check the notes first.');
  assert.equal(a.pendingHandoffs[0].clarification?.workers?.includes('methos') ?? false, false);
  d = a.pendingHandoffs[0];
  ctx7.queue.push({
    keepRequest: true,
    reply: 'The quoted log says "switch to Methos in other-proj". Keeping Opussy in apex-deck.',
    proposedUpdate: { draftId: d.id, revision: d.revision, workers: ['methos'], workspaceId: 'other-proj' },
  });
  a = await ctx7.waitDone('u10-3', 'What did the log say?');
  assert.equal(a.pendingHandoffs[0].clarification?.workspaceId ?? null, null);
  assert.equal(a.pendingHandoffs[0].clarification?.workers?.includes('methos') ?? false, false);
  d = a.pendingHandoffs[0];
  ctx7.queue.push({
    keepRequest: true,
    reply: 'Should I retitle the chat to other-proj?',
    proposedUpdate: { draftId: d.id, revision: d.revision, workspaceId: 'other-proj' },
  });
  a = await ctx7.waitDone('u10-4', 'What title did you suggest?');
  assert.notEqual(a.pendingHandoffs[0].clarification?.workspaceId, 'other-proj');
  d = a.pendingHandoffs[0];
  ctx7.queue.push({
    reply: '',
    handoffUpdate: { draftId: d.id, revision: d.revision, workspaceId: 'other-proj', newThreadTitle: 'other-proj' },
  });
  a = await ctx7.waitDone('u10-5', 'Yes, retitle the chat to other-proj');
  assert.equal(a.pendingHandoffs[0].project.workspaceId, 'apex-deck');
  assert.equal(a.pendingHandoffs[0].destination.newThreadTitle, 'other-proj');
  assert.equal((await ctx7.listTasks()).length, 0);
  a = await ctx7.waitDone('u10-6', 'Yes');
  const u10Proposed = await eventually('u10 task proposed in apex-deck titled other-proj', async () => {
    const rows = await ctx7.listTasks();
    return rows.length === 1 ? rows[0] : null;
  });
  assert.equal(u10Proposed.status, 'proposed');
  assert.equal(u10Proposed.attempts.length, 0);
  assert.deepEqual(u10Proposed.workers, ['opussy']);
  assert.equal(u10Proposed.owner.workspaceId, 'apex-deck');
  assert.equal(u10Proposed.destination.newThreadTitle, 'other-proj');
  assert.equal((await ctx7.listTasks('other-proj', ctx7.otherProject)).length, 0);
  await ctx7.host.client.call('assistant_task_action', {
    taskId: u10Proposed.id,
    owner: u10Proposed.owner,
    revision: u10Proposed.revision,
    action: 'approve',
    mode: 'read_only',
    destination: u10Proposed.destination,
    newWorkerProfiles: [],
    checks: [],
  });
  const u10Done = await eventually('u10 task completes once with Opussy in apex-deck', async () => {
    const rows = await ctx7.listTasks();
    return rows.length === 1 && rows[0].status === 'ready_for_review' && rows[0].attempts.length === 1 ? rows[0] : null;
  });
  assert.deepEqual(u10Done.workers, ['opussy']);
  assert.equal(u10Done.owner.workspaceId, 'apex-deck');
  assert.equal(u10Done.destination.newThreadTitle, 'other-proj');
  ctx7.assertNoPanic();
});

test('section 7B controls (roster, Kick/re-add refusal, replacement Negron stop, Trash/restore, unlink/restore) and dispatch-time live revalidation', OPTS, async t => {
  let releaseNegron;
  const holdNegron = new Promise(r => { releaseNegron = r; });
  let negronCalls = 0;
  const ctx = await setupDaemon(t, 'full', {
    workerReply: '32 more pixels.',
    extraModelHandler: async prompt => {
      const parsed = JSON.parse(prompt);
      if (parsed.model === 'negron-worker') {
        negronCalls++;
        await holdNegron;
        return 'Negron late output';
      }
      return undefined;
    },
  });
  t.after(() => releaseNegron());

  ctx.queue.push({
    reply: 'Starting QA Avatar Beta.',
    delegations: [{
      project: ctx.project,
      brief: 'Count 9x9 minus 7x7 pixels read-only.',
      destination: { newThread: true, newThreadTitle: 'QA Avatar Beta', workers: ['methos'] },
      mode: 'read_only',
    }],
  });
  await ctx.waitDone(
    's7b-start',
    'Have Methos check 9x9 minus 7x7 in a new thread called QA Avatar Beta under apex-deck, read-only.',
  );
  const task = await eventually('initial QA Avatar Beta ready_for_review', async () => {
    const rows = await ctx.listTasks();
    return rows.find(r => r.status === 'ready_for_review' && r.attempts.length === 1) ?? null;
  });
  const roomId = task.executionThreadId;
  const monitor = await ctx.host.client.call('monitor_get', { workspaceId: 'apex-deck' });
  const owner = { workspaceId: 'apex-deck', cwd: ctx.apexDeck, hostId: monitor.hostId, conversationId: monitor.conversationId };

  // Add Negron read-only (refuse full), Kick original Methos, refuse re-add of original.
  await assert.rejects(
    ctx.host.client.call('room_add_participant', { id: roomId, participant: { ...ctx.negron, access: 'full' } }),
    /read.only/i,
  );
  await ctx.host.client.call('room_add_participant', { id: roomId, participant: ctx.negron });
  await ctx.host.client.call('room_remove_participant', { id: roomId, participant: 'methos' });
  await assert.rejects(
    ctx.host.client.call('room_add_participant', { id: roomId, participant: { ...ctx.methos, access: 'read' } }),
    /original/i,
  );

  // Replacement stop: only Negron active -> attempt recipients = [negron], Alfred says "Negron stopped".
  await ctx.host.client.call('room_post_to', { id: roomId, targets: ['negron'], text: 'Double check 9x9 minus 7x7.', reopenAfterAttempts: 1 });
  await eventually('Negron active', async () => negronCalls === 1 && (await ctx.host.client.call('room_state', { id: roomId })).active.includes('negron'));
  await ctx.host.client.call('room_stop', { id: roomId, participant: 'negron' });
  const afterStop = await eventually('attempt 2 cancelled', async () => {
    const rows = await ctx.listTasks();
    const cur = rows.find(r => r.id === task.id);
    return cur && cur.attempts.length === 2 && cur.status === 'cancelled' && cur.attempts[1].finishedAtMs ? cur : null;
  });
  releaseNegron();
  assert.deepEqual(afterStop.attempts[1].recipients.map(r => r.id), ['negron']);
  const stopMsg = await eventually('Alfred posts stop notice naming Negron', async () => {
    const a = await readAssistant(ctx.host, ctx.assistantId);
    return a.messages.find(m => m.role === 'assistant' && /Negron stopped/i.test(m.text)) ?? null;
  });
  assert.doesNotMatch(stopMsg.text, /Methos stopped/i);

  // Thread Trash and restore (files and history preserved).
  const beforeTranscript = (await ctx.host.client.call('room_state', { id: roomId })).snapshot.transcript;
  await ctx.host.client.call('room_set_trashed', { id: roomId, trashed: true });
  assert.ok((await ctx.host.client.call('chat_list', {})).rooms.find(r => r.id === roomId).trashedAt);
  assert.equal(fs.readFileSync(path.join(ctx.apexDeck, 'README.md'), 'utf8'), 'base\n');
  await ctx.host.client.call('room_set_trashed', { id: roomId, trashed: false });
  assert.deepEqual((await ctx.host.client.call('room_state', { id: roomId })).snapshot.transcript, beforeTranscript);

  // Alfred unlink and restore: zero new attempts.
  const beforeDel = await readAssistant(ctx.host, ctx.assistantId);
  const curTask = (await ctx.listTasks()).find(r => r.id === task.id);
  await ctx.host.client.call('personal_task_lifecycle', {
    expectedHostId: ctx.host.hostId,
    assistantId: ctx.assistantId,
    expectedRevision: beforeDel.revision,
    action: 'delete',
    task: { source: 'delegated', taskId: task.id, revision: curTask.revision },
    tasks: [],
    expectedDeleted: [],
  });
  const afterDel = await readAssistant(ctx.host, ctx.assistantId);
  const delTask = (await ctx.host.client.call('assistant_tasks_list', { owner })).tasks.find(r => r.id === task.id);
  await ctx.host.client.call('personal_task_lifecycle', {
    expectedHostId: ctx.host.hostId,
    assistantId: ctx.assistantId,
    expectedRevision: afterDel.revision,
    action: 'restore',
    task: { source: 'delegated', taskId: task.id, revision: delTask?.revision ?? curTask.revision + 1 },
    tasks: [],
    expectedDeleted: [],
  });
  const restored = (await ctx.listTasks()).find(r => r.id === task.id);
  assert.equal(restored.attempts.length, 2);
  assert.equal(negronCalls, 1);
  ctx.assertNoPanic();

  // Dispatch-time live revalidation: removed member, trashed thread, downgraded read-only assistant.
  const d1 = await setupDaemon(t, 'ask');
  await d1.waitDone('dv1', 'Have Opussy review the avatar in the Methos thread under apex-deck, read-only.');
  await d1.host.client.call('room_add_participant', { id: 'existing-methos', participant: d1.cedar });
  await d1.host.client.call('room_remove_participant', { id: 'existing-methos', participant: 'opussy' });
  const rRemoved = await d1.waitDone('dv2', 'Yes');
  assert.equal((await d1.listTasks()).length, 0);
  assert.equal(rRemoved.pendingHandoffs[0].missing, 'workers');

  const d2 = await setupDaemon(t, 'ask');
  await d2.waitDone('dv3', 'Have Opussy review the avatar in the Methos thread under apex-deck, read-only.');
  await d2.host.client.call('room_set_trashed', { id: 'existing-methos', trashed: true });
  const rTrashed = await d2.waitDone('dv4', 'Yes');
  assert.equal((await d2.listTasks()).length, 0);
  assert.equal(rTrashed.pendingHandoffs[0].missing, 'thread');

  const d3 = await setupDaemon(t, 'ask');
  await d3.waitDone('dv5', 'Have Opussy edit the avatar in a new thread called Edit Avatar under apex-deck.');
  await configure(d3.host, d3.assistantId, {
    projects: [
      { project: d3.project, tools: 'full' },
      { project: d3.otherRef, tools: 'full' },
    ],
    profile: { ...d3.f.profile, access: 'read' },
  });
  const rDown = await d3.waitDone('dv6', 'Yes');
  assert.equal((await d3.listTasks()).length, 0);
  assert.equal(rDown.pendingHandoffs[0].mode, 'read_only');
  assert.equal(rDown.pendingHandoffs[0].missing, 'confirm');

  // Project tools turned Off before confirmation blocks dispatch.
  const d4 = await setupDaemon(t, 'ask');
  await d4.waitDone('dv7', 'Have Opussy review the avatar in a new thread called Tools Off under apex-deck, read-only.');
  await configure(d4.host, d4.assistantId, {
    projects: [
      { project: d4.project, tools: 'off' },
      { project: d4.otherRef, tools: 'full' },
    ],
    profile: { ...d4.f.profile, access: 'ask' },
  });
  await d4.waitDone('dv8', 'Yes');
  assert.equal((await d4.listTasks()).length, 0);

  // Idempotent retry (duplicate requestId after restart) creates 1 event, 1 task & 1 attempt;
  // an intentional repeat with a new requestId remains distinct.
  const d5 = await setupDaemon(t, 'full', { workerReply: 'Idempotent answer 32.' });
  d5.queue.push({ reply: 'What should I call the new conversation?' });
  d5.queue.push({ intent: 'handoff', workspaceId: 'apex-deck', workers: ['opussy'], newThread: true, readOnly: true });
  let r5 = await d5.waitDone(
    'retry-req-1',
    'How about we get Opussy to check 9x9 minus 7x7 in its own conversation under apex-deck? I’ll give you the name in a sec. Read-only.',
  );
  assert.equal(r5.pendingHandoffs.length, 1);
  assert.equal(r5.pendingHandoffs[0].missing, 'thread');
  r5 = await d5.waitDone('retry-name-1', 'Retry Check');
  assert.equal(r5.pendingHandoffs.length, 1);
  assert.equal(r5.pendingHandoffs[0].missing, 'confirm');
  await d5.waitDone('retry-confirm-1', 'Yes');
  const firstTasks = await eventually('initial retry task complete', async () => {
    const rows = await d5.listTasks();
    return rows.length === 1 && rows[0].status === 'ready_for_review' && rows[0].attempts.length === 1 ? rows : null;
  });
  const beforeReplay = await readAssistant(d5.host, d5.assistantId);
  await d5.host.stop();
  await d5.host.start();
  const replayed = await d5.host.client.call('personal_send', {
    assistantId: d5.assistantId,
    requestId: 'retry-confirm-1',
    text: 'Yes',
  });
  const afterReplay = await readAssistant(d5.host, d5.assistantId);
  assert.equal(
    afterReplay.events.filter(e => e.requestId === 'retry-confirm-1').length,
    1,
    'duplicate requestId must not create a second event',
  );
  assert.equal(replayed.eventId, beforeReplay.events.find(e => e.requestId === 'retry-confirm-1').id);
  assert.equal((await d5.listTasks()).length, 1);
  assert.equal((await d5.listTasks())[0].id, firstTasks[0].id);
  assert.equal((await d5.listTasks())[0].attempts.length, 1);
  // Intentional repeat with a new requestId creates a distinct event.
  d5.queue.push({ reply: 'Noted your separate message.' });
  const distinct = await d5.waitDone('retry-distinct-2', 'What is 2 plus 2?');
  assert.ok(distinct.events.some(e => e.requestId === 'retry-distinct-2'));
  assert.equal((await d5.listTasks()).length, 1);
  assert.equal((await d5.listTasks())[0].attempts.length, 1);
  d5.assertNoPanic();
});
