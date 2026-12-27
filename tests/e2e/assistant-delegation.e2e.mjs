import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import { DaemonClient } from '../../src/daemon/client.ts';
import { socketLink } from './link.mjs';
import { workspaceFixture, eventually, readAssistant, ref, configure } from './workspace-fixture.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const bin = process.env.APEX_DAEMON_BIN ?? path.join(repo, 'target/debug/apex-daemon');
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const readClaudePrompt = `while :; do
  IFS= read -r prompt || exit 23
  response=$(printf '%s' "$prompt" | '${process.execPath}' -e '
    const frame = JSON.parse(require("node:fs").readFileSync(0, "utf8"));
    if (frame.type === "user") process.exit(0);
    if (frame.type !== "control_request" || frame.request.subtype !== "mcp_set_servers") process.exit(23);
    const added = Object.keys(frame.request.servers);
    console.log(JSON.stringify({ type: "control_response", response: {
      subtype: "success", request_id: frame.request_id, response: { added, errors: {} }
    } }));
  ') || exit 23
  [ -n "$response" ] || break
  printf '%s\\n' "$response"
done`;

async function until(label, read, timeout = 20_000) {
  const deadline = Date.now() + timeout;
  do { const value = await read(); if (value) return value; await sleep(25); } while (Date.now() < deadline);
  throw new Error(`Timed out: ${label}`);
}
async function serve(data, env = {}) {
  fs.rmSync(path.join(data, 'daemon.json'), { force: true });
  const child = spawn(bin, ['serve', '--exit-on-stdin-close', '--data-dir', data], { stdio: ['pipe', 'ignore', 'pipe'], env: { ...process.env, ...env } });
  let error = ''; child.stderr.on('data', chunk => { error += chunk; });
  await until('daemon startup', () => {
    if (child.exitCode !== null) throw new Error(error);
    return fs.existsSync(path.join(data, 'daemon.json'));
  });
  return { stop: async () => {
    if (child.exitCode !== null) return;
    const finished = new Promise(resolve => child.once('exit', resolve));
    child.stdin.end(); await finished;
  } };
}
const options = { policy: 'mention', max_bot_hops: 0 };
const worker = (id, script) => ({ id, display_name: id, access: 'edits', backend: { kind: 'cli', program: 'sh', args: ['-c', script] } });

test('two assistant owners coordinate three canonical isolated projects with reviewed memory and independent controls across restart', { timeout: 90_000 }, async t => {
  const f = await workspaceFixture(t, 'adw-work', { replyForPrompt: prompt => {
    // Consolidation must answer from the saved worker outcome, not echo the
    // delegation brief. Ordinary request turns retain the fixture's reply.
    const result = prompt.match(/Project \d+ reviewed observation/);
    return result?.[0];
  } });
  // This scenario exercises explicit human approvals; saved Full queues directly.
  const assistantProfile = { ...f.profile, access: 'ask' };
  fs.writeFileSync(path.join(f.tools, 'claude'), `#!/bin/sh
case "$*" in
  *--help*) echo 'The workspace trust dialog is skipped when stdout is not a TTY.'; exit 0;;
  *--version*) echo '0.0.0 (Claude Code fixture)'; exit 0;;
esac
case "$*" in *bypassPermissions*) exit 22;; esac
${readClaudePrompt}
case "$prompt" in *TASK_0*) task=0;; *TASK_1*) task=1;; *TASK_2*) task=2;; *) echo unknown-assignment >&2; exit 23;; esac
printf '%s' "$prompt" > '${f.root}/prompt-'"$task"
echo '{"type":"system","subtype":"init"}'
printf '{"type":"control_request","request_id":"write-result","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"%s/result.txt","content":"result"}}}\\n' "$PWD"
IFS= read -r answer
case "$answer" in *'"behavior":"allow"'*) ;; *) exit 24;; esac
echo run >> '${f.root}/runs-'"$task"
while [ ! -f '${f.root}/release-'"$task" ]; do sleep 0.05; done
printf 'project %s result\\n' "$task" > result.txt
printf '{"type":"result","subtype":"success","is_error":false,"result":"Project %s reviewed observation","usage":{"input_tokens":10,"output_tokens":4}}\\n' "$task"
cat >/dev/null
`, { mode: 0o755 });
  const hosts = [await f.host('alpha'), await f.host('beta')];
  const projects = Array.from({ length: 3 }, (_, i) => ({ host: hosts[i === 0 ? 0 : 1], cwd: f.project(`project-${i}`), workspaceId: `project-${i}`, index: i }));
  for (const host of hosts) {
    const owned = projects.filter(project => project.host === host);
    await host.client.call('session_save', { session: { version: 1, profiles: [f.profile], workspaces: owned.map(p => ({ id: p.workspaceId, hostId: host.hostId, path: p.cwd })) } });
    let assistant = await host.client.call('personal_create', { name: host === hosts[0] ? 'Alpha' : 'Beta', folder: f.root, profile: assistantProfile, workspaceVersion: 4, look: { seed: `stable-${host.hostId}`, color: '#336699' } });
    assert.equal(assistant.id, 'asst-1');
    assistant = await configure(host, assistant.id, { projects: owned.map(p => ({ project: { hostId: host.hostId, workspaceId: p.workspaceId, cwd: p.cwd }, tools: 'full' })), profile: assistantProfile });
    await host.client.call('personal_memory_add', { assistantId: assistant.id, expectedRevision: assistant.revision, text: `PRIVATE_${assistant.name}_ONLY` });
    host.assistant = await readAssistant(host);
  }
  assert.notDeepEqual(ref(hosts[0].assistant), ref(hosts[1].assistant));
  for (const p of projects) {
    p.project = { hostId: p.host.hostId, workspaceId: p.workspaceId, cwd: p.cwd };
    p.assistant = ref(p.host.assistant);
    p.destination = { threadId: `worker-room-${p.index}`, workers: ['registered-worker'], newThread: false };
    await p.host.client.call('room_create', { id: p.destination.threadId, cwd: p.cwd, options, participants: [{ id: 'registered-worker', display_name: 'Registered fixture worker', access: 'ask', backend: { kind: 'agent', tool: 'claude_code', model: null } }] });
    const monitorCwd = p.index === 0 && p.cwd.startsWith('/private/tmp/') ? p.cwd.replace('/private/tmp/', '/tmp/') : p.cwd;
    const monitor = await p.host.client.call('monitor_assign', { ...p.project, cwd: monitorCwd, hostId: 'local', text: `Track TASK_${p.index}`, files: [], threads: [], profile: f.profile });
    p.owner = { workspaceId: p.workspaceId, cwd: monitorCwd, hostId: 'local', conversationId: monitor.conversationId };
    await p.host.client.call('monitor_pause', { ...p.owner, paused: true });
    p.note = await p.host.client.call('project_memory_save', { assistant: p.assistant, project: p.project, text: `PROJECT_${p.index}_ONLY`, kind: 'fact' });
    const source = await p.host.client.call('personal_send', { assistantId: 'asst-1', requestId: `human-${p.index}`, text: `Implement TASK_${p.index} in ${p.workspaceId}.` });
    p.input = { assistantId: 'asst-1', project: p.project, sourceEventId: source.eventId, delegationId: `delegation-${p.index}`, brief: `Implement TASK_${p.index}. Use PROJECT_${p.index}_ONLY.`, destination: p.destination, mode: 'isolated', reviewCriteria: [] };
    p.receipt = await eventually('revision-bound proposal', async () => {
      try { return await p.host.client.call('personal_project_delegate', { ...p.input, expectedRevision: (await readAssistant(p.host)).revision }); }
      catch (error) { if (/changed|revision/i.test(error.message)) return false; throw error; }
    });
    p.read = async () => (await p.host.client.call('assistant_tasks_list', { owner: p.owner, includeDiffs: true })).tasks.find(task => task.id === p.receipt.taskId);
    p.action = async (action, extra = {}) => { const task = await p.read(); return p.host.client.call('assistant_task_action', { taskId: task.id, revision: task.revision, owner: p.owner, action, ...extra }); };
    assert.equal(p.receipt.status, 'proposed'); assert.deepEqual((await p.read()).lineage.assistant, p.assistant);
    await p.action('approve', { mode: 'isolated', destination: p.destination, newWorkerProfiles: [], checks: [] });
  }
  const waiting = await Promise.all(projects.map(p => eventually(`project ${p.index} human approval`, async () => { const task = await p.read(); return task.status === 'needs_you' && task.resultData.pendingApprovals?.length ? task : false; })));
  assert.equal(new Set(waiting.map(task => task.resultData.executionPath)).size, 3);
  for (const p of projects) {
    const catalog = await p.host.client.call('chat_list', {});
    const task = waiting.find(t => t.workspaceId === p.workspaceId && t.owner.cwd === p.owner.cwd);
    const child = catalog.rooms.find(r => r.id === task.executionThreadId);
    assert.equal(child.assistantTaskHidden, true, 'the private fork stays out of the normal thread list');
    assert.equal(child.cwd, task.resultData.executionPath);
    assert.equal(child.projectCwd, fs.realpathSync(p.cwd));
    assert.ok(!catalog.projects.some(row => row.path === child.cwd));
    const prompt = fs.readFileSync(path.join(f.root, `prompt-${p.index}`), 'utf8');
    assert.match(prompt, new RegExp(`PROJECT_${p.index}_ONLY`));
    assert.doesNotMatch(prompt, /PRIVATE_Alpha_ONLY|PRIVATE_Beta_ONLY/);
    for (const other of projects.filter(other => other !== p)) assert.doesNotMatch(prompt, new RegExp(`PROJECT_${other.index}_ONLY`));
    assert.equal(fs.existsSync(path.join(p.cwd, 'result.txt')), false);
  }
  await assert.rejects(hosts[0].client.call('project_memory_list', { assistant: ref(hosts[0].assistant), project: projects[1].project }), /authority|host|assign/i);
  // Keep one unapproved proposal durable while active tasks and another host progress.
  const p0 = projects[0];
  const pendingInput = { ...p0.input, delegationId: 'pending-after-restart', expectedRevision: (await readAssistant(p0.host)).revision };
  const pending = await p0.host.client.call('personal_project_delegate', pendingInput);
  await p0.action('pause');
  await hosts[0].client.call('personal_pause', { assistantId: 'asst-1', requestId: 'owner-pause', paused: true });
  const heldProposal = (await p0.host.client.call('assistant_tasks_list', { owner: p0.owner })).tasks.find(task => task.id === pending.taskId);
  await assert.rejects(p0.host.client.call('assistant_task_action', { taskId: heldProposal.id, owner: p0.owner, revision: heldProposal.revision, action: 'approve', mode: 'isolated', destination: p0.destination }), /paused/i);
  for (const p of projects.slice(1)) {
    const task = await p.read(), approval = task.resultData.pendingApprovals[0];
    await p.host.client.call('room_decide', { id: task.executionThreadId, request: approval.request, approve: true, always: false });
    fs.writeFileSync(path.join(f.root, `release-${p.index}`), 'go');
  }
  await hosts[0].client.call('personal_pause', { assistantId: 'asst-1', requestId: 'owner-resume', paused: false });
  assert.equal((await p0.read()).pauseReason, 'manual', 'assistant Resume must preserve a manual task pause');
  await p0.action('cancel');
  const cancelled = await p0.read();
  assert.equal(cancelled.status, 'cancelled'); assert.equal(cancelled.attempts.length, 1);
  for (const p of projects.slice(1)) {
    p.ready = await eventually(`project ${p.index} result while Alpha paused/cancelled`, async () => { const task = await p.read(); return task.status === 'ready_for_review' ? task : false; });
    assert.equal(p.ready.attempts.length, 1); assert.equal(fs.readFileSync(path.join(f.root, `runs-${p.index}`), 'utf8'), 'run\n');
  }
  const p = projects[1], task = p.ready, attempt = task.attempts[0];
  const stageInput = { assistant: p.assistant, project: p.project, taskId: task.id, attempt: attempt.number, runId: attempt.runId, expectedTaskRevision: task.revision, text: 'Project 1 reviewed observation', kind: 'fact' };
  const scratch = await p.host.client.call('project_memory_stage', stageInput);
  const promotion = { ...stageInput, scratchId: scratch.id, promotionId: 'reviewed-promotion' }; delete promotion.text; delete promotion.kind;
  await assert.rejects(p.host.client.call('project_memory_promote', { ...promotion, expectedTaskRevision: task.revision - 1 }), /changed|review|revision/i);
  assert.equal((await p.host.client.call('project_memory_list', { assistant: p.assistant, project: p.project })).notes.length, 1, 'scratch/finished work do not silently promote memory');
  const receipt = await p.host.client.call('project_memory_promote', promotion);
  const replay = await p.host.client.call('project_memory_promote', { ...promotion, promotionId: 'fresh-delivery-id' });
  assert.deepEqual(replay, receipt);
  let notes = (await p.host.client.call('project_memory_list', { assistant: p.assistant, project: p.project })).notes;
  assert.equal(notes.length, 2); const promoted = notes.find(note => note.id === receipt.noteId); assert.equal(promoted.version, 1);
  const corrected = await p.host.client.call('project_memory_save', { assistant: p.assistant, project: p.project, id: promoted.id, expectedVersion: promoted.version, text: 'Corrected project observation', kind: 'fact' });
  await assert.rejects(p.host.client.call('project_memory_save', { assistant: p.assistant, project: p.project, id: promoted.id, expectedVersion: promoted.version, text: 'Stale correction', kind: 'fact' }), /stale|changed|version/i);
  await p.host.client.call('project_memory_forget', { assistant: p.assistant, project: p.project, id: corrected.id, expectedVersion: corrected.version });
  notes = (await p.host.client.call('project_memory_list', { assistant: p.assistant, project: p.project })).notes;
  assert.equal(notes.some(note => /observation|Stale correction/.test(note.text)), false);
  for (const host of hosts) {
    host.beforeRestart = await readAssistant(host);
    await host.stop(); await host.start(); await host.connect();
    const restored = await readAssistant(host);
    assert.deepEqual(ref(restored), ref(host.beforeRestart)); assert.deepEqual(restored.look, host.beforeRestart.look); assert.deepEqual(restored.profile, host.beforeRestart.profile);
  }
  const pendingRestored = (await p0.host.client.call('assistant_tasks_list', { owner: p0.owner })).tasks.find(task => task.id === pending.taskId);
  assert.equal(pendingRestored.status, 'proposed'); assert.equal(pendingRestored.attempts.length, 0);
  assert.equal((await p0.read()).attempts.length, 1); assert.equal(fs.existsSync(path.join(f.root, 'runs-0')), false, 'cancelled approval never executes after restart');
  await configure(p0.host, 'asst-1', { settings: { privacy: { localOnly: true, allowedEndpoints: [] } } });
  await assert.rejects(p0.action('retry'), /local.only|nothing was sent|endpoint/i);
  assert.equal((await p0.read()).status, 'cancelled', 'denied destination cannot clear cancellation or create another attempt');
  await configure(p0.host, 'asst-1', { settings: { privacy: { localOnly: false, allowedEndpoints: [] } } });
  await p0.action('retry');
  const retryWaiting = await eventually('explicit new retry attempt approval', async () => { const task = await p0.read(); return task.attempts.length === 2 && task.resultData.pendingApprovals?.length ? task : false; });
  assert.notEqual(retryWaiting.attempts[0].runId, retryWaiting.attempts[1].runId);
  assert.deepEqual(retryWaiting.attempts[0], cancelled.attempts[0]);
  await p0.host.client.call('room_decide', { id: retryWaiting.executionThreadId, request: retryWaiting.resultData.pendingApprovals[0].request, approve: true, always: false });
  fs.writeFileSync(path.join(f.root, 'release-0'), 'go');
  await eventually('retry result', async () => (await p0.read()).status === 'ready_for_review');
  for (const p of projects) {
    const ready = await p.read();
    assert.equal(ready.status, 'ready_for_review'); assert.match(ready.resultData.reviewDiff, /result.txt/);
    const replay = await p.host.client.call('personal_project_delegate', { ...p.input, expectedRevision: 1 });
    assert.equal(replay.taskId, ready.id); assert.equal((await p.read()).attempts.length, p.index ? 1 : 2);
    assert.equal(fs.readFileSync(path.join(f.root, `runs-${p.index}`), 'utf8'), 'run\n');
    const expectedResults = p.index ? 1 : 2;
    const belongsToAttempt = message => message.kind === 'result' && message.eventId === p.input.sourceEventId && message.taskId === ready.id;
    const assistant = await eventually('attributable once-only result', async () => { const a = await readAssistant(p.host); return a.messages.filter(belongsToAttempt).length === expectedResults ? a : false; });
    const resultMessages = assistant.messages.filter(belongsToAttempt);
    assert.equal(resultMessages.length, expectedResults, 'each finished attempt delivers once to original assistant/event');
    assert.ok(resultMessages.some(message => message.text.includes(`Project ${p.index} reviewed observation`)), 'the owner receives the saved worker outcome');
    // Task and event IDs are host-local. Unique briefs detect foreign content
    // even when the other daemon has the same local task/event identifiers.
    assert.equal(assistant.messages.some(message => message.kind === 'result' && projects.filter(other => other.host !== p.host).some(other => message.text.includes(`Project ${other.index} reviewed observation`))), false);
  }
});

test('delegation blocks forbidden worker endpoints at proposal and after privacy changes before approval', { timeout: 30_000 }, async t => {
  const f = await workspaceFixture(t, 'adw-policy'), host = await f.host('host'), cwd = f.project('project');
  const project = { hostId: host.hostId, workspaceId: 'project', cwd };
  await host.client.call('session_save', { session: { version: 1, workspaces: [{ id: 'project', path: cwd, hostId: host.hostId }] } });
  const assistant = await host.client.call('personal_create', { name: 'Private', folder: cwd, profile: f.profile });
  await configure(host, assistant.id, { projects: [{ project, tools: 'full' }], settings: { privacy: { localOnly: true, allowedEndpoints: [] } } });
  await host.client.call('room_create', { id: 'destination', cwd, options, participants: [{ id: 'worker', display_name: 'Worker', access: 'ask', backend: { kind: 'agent', tool: 'claude_code', model: null } }] });
  const monitor = await host.client.call('monitor_assign', { workspaceId: 'project', cwd, hostId: 'local', text: 'Track requested work', files: [], threads: [], profile: f.profile });
  const owner = { workspaceId: 'project', cwd, hostId: 'local', conversationId: monitor.conversationId };
  await host.client.call('monitor_pause', { ...owner, paused: true });
  const source = await host.client.call('personal_send', { assistantId: assistant.id, requestId: 'source', text: 'Inspect my confidential project.' });
  const input = { assistantId: assistant.id, project, sourceEventId: source.eventId, delegationId: 'forbidden', brief: 'Inspect confidential project notes', destination: { threadId: 'destination', workers: ['worker'], newThread: false }, mode: 'read_only', reviewCriteria: [] };
  const propose = async () => eventually('revision-bound policy proposal', async () => {
    try { return await host.client.call('personal_project_delegate', { ...input, expectedRevision: (await readAssistant(host)).revision }); }
    catch (error) { if (/changed|revision/i.test(error.message)) return false; throw error; }
  });
  await assert.rejects(propose(), /local.only|nothing was sent|endpoint/i);
  assert.equal((await host.client.call('assistant_tasks_list', { owner })).tasks.length, 0);
  await configure(host, assistant.id, { settings: { privacy: { localOnly: false, allowedEndpoints: [] } } });
  const receipt = await propose();
  await configure(host, assistant.id, { settings: { privacy: { localOnly: false, allowedEndpoints: ['127.0.0.1'] } } });
  const task = (await host.client.call('assistant_tasks_list', { owner })).tasks.find(task => task.id === receipt.taskId);
  await assert.rejects(host.client.call('assistant_task_action', { taskId: task.id, owner, revision: task.revision, action: 'approve', mode: 'read_only', destination: input.destination }), /allowed.*endpoint|nothing was sent/i);
  const held = (await host.client.call('assistant_tasks_list', { owner })).tasks.find(row => row.id === task.id);
  assert.equal(held.status, 'proposed'); assert.equal(held.attempts.length, 0); assert.equal(held.executionThreadId, null);
});

test('natural named-worker read-only tasks keep questions human-owned and persist spend pauses across restart', { timeout: 60_000 }, async t => {
  const base = fs.realpathSync(fs.mkdtempSync('/tmp/ade-v3-budget-'));
  const cwd = path.join(base, 'project'), data = path.join(base, 'data'), tools = path.join(base, 'tools');
  for (const directory of [cwd, data, tools]) fs.mkdirSync(directory);
  fs.writeFileSync(path.join(cwd, 'README.md'), 'Human project without Git.\n');
  fs.writeFileSync(path.join(tools, 'claude'), `#!/bin/sh
case "$*" in *'--disallowedTools Edit,Write,NotebookEdit,Bash'*) ;; *) echo 'missing enforced read-only flags' >&2; exit 9;; esac
${readClaudePrompt}
echo '{"type":"system","subtype":"init"}'
case "$prompt" in *'Resume the original task'*) ;; *)
echo '{"type":"control_request","request_id":"scope-question","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"header":"Scope","question":"Which chats should I review?","options":[{"label":"Open only","description":"Leave archived chats alone"},{"label":"All chats"}],"multiSelect":false},{"header":"Location","question":"Which project?","options":[{"label":"This project"},{"label":"All projects"}],"multiSelect":false}]}}}'
IFS= read -r answer
case "$answer" in *'Open only'*'This project'*) ;; *) echo 'missing complete human answers' >&2; exit 10;; esac
;; esac
echo '{"type":"result","subtype":"success","is_error":false,"result":"Reviewed the open chats. Two need follow-up; archived chats are unchanged.","total_cost_usd":0.12,"usage":{"input_tokens":10,"output_tokens":5}}'
cat >/dev/null
`, { mode: 0o755 });
  const reasoner = http.createServer(async (request, response) => {
    for await (const _chunk of request) { /* bounded fixture request */ }
    if (request.method !== 'POST') { response.end('{"data":[]}'); return; }
    const intent = { kind: 'handoff', message: 'Handing your review to Luna.', brief: 'Review the open chats and return findings.', threadId: 'invented', workers: ['invented'], reviewCriteria: [] };
    response.setHeader('Content-Type', 'text/event-stream');
    response.end(`data: ${JSON.stringify({ choices: [{ delta: { content: JSON.stringify(intent) } }] })}\n\ndata: [DONE]\n\n`);
  });
  await new Promise(resolve => reasoner.listen(0, '127.0.0.1', resolve));
  const env = { PATH: `${tools}:${process.env.PATH}`, SHELL: '/bin/false' };
  let daemon = await serve(data, env);
  const connect = () => new DaemonClient(() => socketLink(path.join(data, 'daemon.sock')));
  let desktop = connect(), phone = connect();
  t.after(async () => { desktop.close(); phone.close(); await daemon.stop(); await new Promise(resolve => reasoner.close(resolve)); fs.rmSync(base, { recursive: true, force: true }); });
  await Promise.all([desktop.start(), phone.start()]);
  const profile = { id: 'assistant', display_name: 'Assistant', access: 'read', backend: { kind: 'open_ai_compatible', base_url: `http://127.0.0.1:${reasoner.address().port}/v1`, model: 'fixture', api_key_env: null } };
  const monitor = await desktop.call('monitor_assign', { workspaceId: 'project', cwd, hostId: 'local', text: 'Help with my requested project work', files: [], threads: [], profile });
  const owner = { workspaceId: 'project', cwd, hostId: 'local', conversationId: monitor.conversationId };
  await desktop.call('monitor_pause', { ...owner, paused: true });
  const luna = { id: 'luna', display_name: 'Luna', access: 'full', backend: { kind: 'agent', tool: 'claude_code', model: null } };
  const input = { ...owner, requestId: 'v3-read-only', text: 'Ask Luna to review my unfinished chats', destination: null, newWorkerProfiles: [], workerProfiles: [luna], threadLabels: [], mode: 'read_only', checks: [], spendLimitMicros: 100_000 };
  const response = await desktop.call('assistant_message', input);
  const taskId = response.task.id;
  assert.deepEqual(response.task.workers, ['luna'], 'actual human name resolves the catalogue; model IDs do not');
  const list = async () => (await phone.call('assistant_tasks_list', { owner })).tasks.find(task => task.id === taskId);
  const question = await until('two human-owned worker questions', async () => { const task = await list(); return task.status === 'needs_you' && task.resultData.pendingQuestions?.[0]?.questions?.length === 2 ? task : null; });
  assert.equal(question.resultData.leaseHeld, false);
  const wait = question.resultData.pendingQuestions[0];
  await phone.call('room_answer', { id: question.executionThreadId, request: wait.request, answers: [['Open only'], ['This project']] });
  const paused = await until('settled spend pause', async () => { const task = await list(); return task.status === 'needs_you' && task.resultData.budgetPaused && task.attempts[0].finishedAtMs ? task : null; }).catch(async error => { error.message += `: ${JSON.stringify(await list())}`; throw error; });
  assert.equal(paused.usage.costMicros, 120_000);
  await assert.rejects(desktop.call('assistant_task_action', { taskId, owner, revision: paused.revision, action: 'resume_budget' }), /limit/i);
  const noted = await desktop.call('assistant_task_action', { taskId, owner, revision: paused.revision, action: 'note', text: 'Keep the archived chats untouched.' });
  assert.ok(noted.resultData.taskHistory.some(entry => entry.kind === 'note'));
  desktop.close(); phone.close(); await daemon.stop();
  daemon = await serve(data, env); desktop = connect(); phone = connect(); await Promise.all([desktop.start(), phone.start()]);
  const restored = await list();
  assert.equal(restored.status, 'needs_you'); assert.equal(restored.resultData.budgetPaused, true); assert.equal(restored.attempts.length, 1);
  const raised = await desktop.call('assistant_task_action', { taskId, owner, revision: restored.revision, action: 'set_budget', spendLimitMicros: 500_000 });
  await desktop.call('assistant_task_action', { taskId, owner, revision: raised.revision, action: 'resume_budget' });
  const ready = await until('resumed worker result', async () => { const task = await list(); return task.status === 'ready_for_review' ? task : null; });
  assert.equal(ready.attempts.length, 2); assert.equal(ready.usage.costMicros, 240_000);
  assert.match(ready.result, /Two need follow-up/); assert.equal(ready.originalRequest, input.text);
  const state = await desktop.call('room_state', { id: ready.executionThreadId });
  assert.equal(state.snapshot.participants[0].access, 'read');
  assert.ok(state.snapshot.transcript.some(message => message.text.includes('Additional human note') && message.text.includes('archived chats untouched')));
  await assert.rejects(desktop.call('room_update_participant', { id: ready.executionThreadId, participant: luna }), /read.only/i);
  const done = await desktop.call('assistant_task_action', { taskId, owner, revision: ready.revision, action: 'review' });
  assert.equal(done.status, 'done'); assert.equal(fs.readFileSync(path.join(cwd, 'README.md'), 'utf8'), 'Human project without Git.\n');
  assert.deepEqual(fs.readdirSync(cwd), ['README.md']);
});

test('assistant delegates once, survives pane detach, holds review for phone acceptance, and restores receipts', { timeout: 60_000 }, async t => {
  const base = fs.realpathSync(fs.mkdtempSync('/tmp/ade-assistant-'));
  const cwd = path.join(base, 'project'), data = path.join(base, 'data');
  fs.mkdirSync(cwd); fs.mkdirSync(data);
  const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
  git('init', '-q'); git('config', 'user.name', 'Fixture'); git('config', 'user.email', 'fixture@example.invalid');
  fs.writeFileSync(path.join(cwd, 'README.md'), 'base\n'); git('add', '.'); git('commit', '-qm', 'base');
  let proposal = false, reasoningCalls = 0;
  const reasoner = http.createServer(async (request, response) => {
    for await (const _chunk of request) { /* consume the bounded fixture request */ }
    if (request.method !== 'POST') { response.setHeader('Content-Type', 'application/json'); response.end('{"data":[]}'); return; }
    reasoningCalls++;
    const intent = proposal ? { kind: 'proposal', message: 'I suggest a documentation task.', brief: 'Improve docs.' }
      : { kind: 'handoff', message: 'I will hand off your request.', brief: 'Create the requested result.', threadId: 'untrusted-model-id', workers: ['untrusted-model-worker'], reviewCriteria: [] };
    response.setHeader('Content-Type', 'text/event-stream');
    response.end(`data: ${JSON.stringify({ choices: [{ delta: { content: JSON.stringify(intent) } }] })}\n\ndata: [DONE]\n\n`);
  });
  await new Promise(resolve => reasoner.listen(0, '127.0.0.1', resolve));
  const profile = { id: 'assistant', display_name: 'Assistant', access: 'read', backend: { kind: 'open_ai_compatible', base_url: `http://127.0.0.1:${reasoner.address().port}/v1`, model: 'fixture', api_key_env: null } };
  let daemon = await serve(data);
  const connect = () => new DaemonClient(() => socketLink(path.join(data, 'daemon.sock')));
  let desktop = connect(), phone = connect();
  t.after(async () => { desktop.close(); phone.close(); await daemon.stop(); await new Promise(resolve => reasoner.close(resolve)); fs.rmSync(base, { recursive: true, force: true }); });
  await Promise.all([desktop.start(), phone.start()]);
  await desktop.call('room_create', { id: 'build-room', cwd, options, participants: [worker('worker', "sleep 0.5; printf 'requested result\\n' > result.txt; echo worker finished")] });
  const monitor = await desktop.call('monitor_assign', { workspaceId: 'project', cwd, hostId: 'local', text: 'Handle the project work I request', files: [], threads: [], profile });
  const owner = { workspaceId: 'project', cwd, hostId: 'local', conversationId: monitor.conversationId };
  await desktop.call('monitor_pause', { ...owner, paused: true });
  const events = [];
  phone.on('assistant-tasks-changed', event => events.push(event));
  const input = { ...owner, requestId: 'human-request-one', text: 'Please create the result in Build Room with @worker', destination: { threadId: 'build-room', workers: ['worker'], newThread: false }, newWorkerProfiles: [], threadLabels: [{ id: 'build-room', label: 'Build Room' }], mode: 'in_place', checks: [['sh', '-c', 'test -f result.txt']] };
  const response = await desktop.call('assistant_message', input);
  assert.equal(response.monitor.responsibility, monitor.responsibility, 'task conversation preserves periodic responsibility');
  assert.equal(response.task.originalRequest, input.text);
  assert.deepEqual(response.task.workers, ['worker'], 'model IDs confer no authority');
  const taskId = response.task.id;
  const list = async () => (await phone.call('assistant_tasks_list', { owner })).tasks.find(task => task.id === taskId);
  const running = await until('owned worker to start', async () => { const task = await list(); return task.status === 'running' && task.executionThreadId ? task : null; });
  await desktop.call('room_close', { id: running.executionThreadId });
  const ready = await until('detached worker result', async () => { const task = await list(); return task.status === 'ready_for_review' ? task : null; });
  assert.equal(ready.attempts.length, 1);
  assert.equal(ready.resultData.reviewDiff, undefined, 'phone task list leaves review diffs out');
  assert.equal(ready.resultData.diff, undefined, 'phone task list leaves review diffs out');
  const reviewed = (await desktop.call('assistant_tasks_list', { owner, includeDiffs: true })).tasks.find(task => task.id === taskId);
  assert.ok(reviewed.resultData.reviewDiff?.includes('result.txt'), JSON.stringify(reviewed.resultData));
  assert.equal(ready.resultData.leaseHeld, true);
  assert.ok(events.length, 'phone receives task events');
  const registry = await phone.call('assistant_tasks_list', { owner });
  assert.equal(registry.executions[0].pane.executionPath, cwd);
  // Ordinary chats deliberately run outside the task gate. Exercise that
  // concurrency without changing the checkout this task is awaiting review of.
  await desktop.call('room_create', { id: 'other-writer', cwd, options, participants: [worker('other', "test -f result.txt && echo observed")] });
  await desktop.call('room_post', { id: 'other-writer', text: '@other inspect' });
  const observed = await desktop.call('room_state', { id: 'other-writer' });
  assert.ok(observed.snapshot.transcript.some(message => message.text.trim() === 'observed'), 'ordinary chats run while task review remains pending');
  assert.equal((await list()).status, 'ready_for_review');
  assert.equal((await list()).resultData.leaseHeld, true);
  const staged = fs.readFileSync(path.join(cwd, '.git/index'));
  await assert.rejects(phone.call('assistant_task_action', { taskId, owner, revision: ready.revision - 1, action: 'accept' }), /stale|changed|revision/i);
  const done = await phone.call('assistant_task_action', { taskId, owner, revision: ready.revision, action: 'accept' });
  assert.equal(done.status, 'done');
  assert.equal(done.resultData.leaseHeld, false);
  assert.deepEqual(fs.readFileSync(path.join(cwd, '.git/index')), staged);
  await desktop.call('room_update_participant', { id: 'other-writer', participant: worker('other', "echo resumed > queued-writer.txt; echo resumed") });
  await desktop.call('room_post', { id: 'other-writer', text: '@other write' });
  assert.equal(fs.readFileSync(path.join(cwd, 'queued-writer.txt'), 'utf8').trim(), 'resumed');
  desktop.close(); phone.close(); await daemon.stop();
  daemon = await serve(data); desktop = connect(); phone = connect(); await Promise.all([desktop.start(), phone.start()]);
  const restored = await list();
  assert.equal(restored.status, 'done'); assert.equal(restored.attempts.length, 1);
  const callsBefore = reasoningCalls;
  const replay = await desktop.call('assistant_message', input);
  assert.equal(replay.task.id, taskId); assert.equal(replay.task.status, 'done');
  assert.equal(reasoningCalls, callsBefore, 'replay returns durable receipt without another reasoning/worker turn');
  proposal = true;
  const suggested = await desktop.call('assistant_message', { ...input, requestId: 'human-question-two', text: 'What should we improve next?', destination: null });
  assert.equal(suggested.task.status, 'proposed'); assert.equal(suggested.task.executionThreadId, null);
  await sleep(100);
  assert.equal((await phone.call('assistant_tasks_list', { owner })).tasks.find(task => task.id === suggested.task.id).attempts.length, 0, 'a proactive suggestion waits for human approval');
});

test('two isolated workers keep approvals human-owned and integrate sequentially without changing staging', { timeout: 60_000 }, async t => {
  const base = fs.realpathSync(fs.mkdtempSync('/tmp/ade-isolated-'));
  const cwd = path.join(base, 'project'), data = path.join(base, 'data'), tools = path.join(base, 'tools');
  for (const directory of [cwd, data, tools]) fs.mkdirSync(directory);
  const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
  git('init', '-q'); git('config', 'user.name', 'Fixture'); git('config', 'user.email', 'fixture@example.invalid');
  fs.writeFileSync(path.join(cwd, 'README.md'), 'base\n'); git('add', '.'); git('commit', '-qm', 'base');
  // A deterministic provider executable exercises the ordinary two-way
  // Claude adapter, its selected cwd and approval protocol without paid calls.
  fs.writeFileSync(path.join(tools, 'claude'), `#!/bin/sh
case "$*" in *--help*) echo 'The workspace trust dialog is skipped when stdout is not a TTY.'; exit 0;; esac
case "$*" in *bypassPermissions*) echo 'approval policy was broadened' >&2; exit 2;; esac
${readClaudePrompt}
case "$prompt" in *'task two'*) file=task-two.txt;; *) file=task-one.txt;; esac
echo '{"type":"system","subtype":"init"}'
printf '{"type":"control_request","request_id":"write-file","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"%s/%s","content":"worker result"}}}\\n' "$PWD" "$file"
IFS= read -r answer
case "$answer" in *'"behavior":"allow"'*) printf 'worker result\\n' > "$file";; *) exit 3;; esac
echo '{"type":"result","subtype":"success","is_error":false,"result":"Requested file created","usage":{"input_tokens":10,"output_tokens":4}}'
cat >/dev/null
`, { mode: 0o755 });
  const reasoner = http.createServer(async (request, response) => {
    for await (const _chunk of request) { /* consume fixture */ }
    if (request.method !== 'POST') { response.end('{"data":[]}'); return; }
    const intent = { kind: 'handoff', message: 'Delegating your request.', brief: 'Create the requested task file.', threadId: 'model-id', workers: ['model-worker'], reviewCriteria: [] };
    response.setHeader('Content-Type', 'text/event-stream');
    response.end(`data: ${JSON.stringify({ choices: [{ delta: { content: JSON.stringify(intent) } }] })}\n\ndata: [DONE]\n\n`);
  });
  await new Promise(resolve => reasoner.listen(0, '127.0.0.1', resolve));
  let daemon, desktop, phone;
  t.after(async () => { desktop?.close(); phone?.close(); await daemon?.stop(); await new Promise(resolve => reasoner.close(resolve)); fs.rmSync(base, { recursive: true, force: true }); });
  // Disable the login-shell PATH override for this daemon only, so the fake
  // provider is guaranteed to be the executable under test.
  daemon = await serve(data, { PATH: `${tools}:${process.env.PATH}`, SHELL: '/bin/false' });
  desktop = new DaemonClient(() => socketLink(path.join(data, 'daemon.sock')));
  phone = new DaemonClient(() => socketLink(path.join(data, 'daemon.sock')));
  await Promise.all([desktop.start(), phone.start()]);
  const profile = { id: 'assistant', display_name: 'Assistant', access: 'read', backend: { kind: 'open_ai_compatible', base_url: `http://127.0.0.1:${reasoner.address().port}/v1`, model: 'fixture', api_key_env: null } };
  const monitor = await desktop.call('monitor_assign', { workspaceId: 'project', cwd, hostId: 'local', text: 'Handle requested project work', files: [], threads: [], profile });
  const owner = { workspaceId: 'project', cwd, hostId: 'local', conversationId: monitor.conversationId };
  await desktop.call('monitor_pause', { ...owner, paused: true });
  const worker = { id: 'claude', display_name: 'Claude fixture', access: 'ask', backend: { kind: 'agent', tool: 'claude_code', model: null } };
  const request = (word, filename) => ({ ...owner, requestId: `isolated-${word}`, text: `Please create the file for task ${word}`, destination: { threadId: null, newThread: true, newThreadTitle: `Plan v2.0 and task ${word}`, workers: ['claude'] }, newWorkerProfiles: [worker], threadLabels: [], mode: 'isolated', checks: [['sh', '-c', `test -f ${filename}`]] });
  const [first, second] = await Promise.all([
    desktop.call('assistant_message', request('one', 'task-one.txt')),
    desktop.call('assistant_message', request('two', 'task-two.txt')),
  ]);
  const list = async () => (await phone.call('assistant_tasks_list', { owner })).tasks;
  const waiting = await until('both isolated workers awaiting human approval', async () => {
    const tasks = await list();
    return tasks.length === 2 && tasks.every(task => task.status === 'needs_you' && task.resultData.pendingApprovals?.length) ? tasks : null;
  }).catch(async error => { error.message += `: ${JSON.stringify(await list())}`; throw error; });
  assert.notEqual(waiting[0].resultData.executionPath, waiting[1].resultData.executionPath);
  const catalog = await phone.call('chat_list', {});
  const projects = await desktop.call('project_list', {});
  const { executions } = await desktop.call('assistant_tasks_list', { owner });
  for (const task of waiting) {
    const initial = task.id === first.task.id ? first : second;
    const title = task.id === first.task.id ? 'Plan v2.0 and task one' : 'Plan v2.0 and task two';
    assert.equal(initial.pane.title, title);
    const room = catalog.rooms.find(r => r.id === task.executionThreadId);
    assert.equal(room.title, title);
    assert.equal(room.titleExplicit, true);
    assert.equal(room.assistantTaskHidden, undefined);
    assert.equal(room.assistantTaskId, task.id);
    assert.equal(room.assistantTaskMode, 'isolated');
    assert.equal(room.assistantTaskStatus, 'needs_you');
    assert.deepEqual(room.assistantTaskWorkers, ['claude']);
    assert.equal(room.cwd, task.resultData.executionPath);
    assert.equal(room.projectCwd, cwd);
    assert.equal(room.folderName, path.basename(cwd));
    assert.ok(catalog.projects.some(p => p.path === cwd));
    assert.ok(!projects.projects.some(p => p.path === room.cwd));
    const pane = executions.find(e => e.threadId === room.id).pane;
    assert.equal(pane.executionPath, room.cwd);
    assert.equal(pane.workspaceId, owner.workspaceId);
    assert.equal(pane.title, title);
    assert.equal(task.mode, 'isolated'); assert.equal(task.resultData.leaseHeld, false);
    assert.notEqual(task.resultData.executionPath, cwd);
    assert.equal(fs.existsSync(path.join(cwd, 'task-one.txt')), false);
    assert.equal(fs.existsSync(path.join(cwd, 'task-two.txt')), false);
    const pending = task.resultData.pendingApprovals[0];
    await phone.call('room_decide', { id: task.executionThreadId, request: pending.request, approve: true, always: false });
  }
  const ready = await until('both isolated results ready', async () => { const tasks = await list(); return tasks.every(task => task.status === 'ready_for_review') ? tasks : null; });
  assert.ok(ready.every(task => task.resultData.reviewDiff === undefined && task.resultData.diff === undefined), 'phone task list leaves review diffs out');
  const reviewed = (await desktop.call('assistant_tasks_list', { owner, includeDiffs: true })).tasks;
  assert.ok(reviewed.length === 2 && reviewed.every(task => task.resultData.reviewDiff.includes('task-')));
  fs.writeFileSync(path.join(cwd, 'human.txt'), 'staged human edit\n'); git('add', 'human.txt');
  const index = fs.readFileSync(path.join(cwd, '.git/index'));
  for (const id of [first.task.id, second.task.id]) {
    const task = (await list()).find(task => task.id === id);
    const done = await phone.call('assistant_task_action', { taskId: id, owner, revision: task.revision, action: 'accept' });
    assert.equal(done.status, 'done'); assert.equal(done.resultData.checkResults[0].success, true);
    assert.deepEqual(fs.readFileSync(path.join(cwd, '.git/index')), index);
    fs.writeFileSync(path.join(cwd, 'between.txt'), 'human edit between accepts\n');
  }
  assert.equal(fs.readFileSync(path.join(cwd, 'task-one.txt'), 'utf8'), 'worker result\n');
  assert.equal(fs.readFileSync(path.join(cwd, 'task-two.txt'), 'utf8'), 'worker result\n');
  assert.equal(fs.readFileSync(path.join(cwd, 'between.txt'), 'utf8'), 'human edit between accepts\n');
  const done = (await list()).find(task => task.id === first.task.id);
  const archived = await phone.call('assistant_task_action', { taskId: done.id, owner, revision: done.revision, action: 'archive' });
  assert.equal(archived.status, 'done'); assert.ok(archived.resultData.archivedAtMs);
  assert.equal(fs.existsSync(done.resultData.executionPath), false);
  assert.equal(git('cat-file', '-t', done.resultData.resultCommit).trim(), 'commit');
  await assert.rejects(phone.call('assistant_task_action', { taskId: done.id, owner, revision: archived.revision, action: 'retry' }), /archiv/i);
});


for (const hostCount of [1, 2]) {
  test(`cross-project proposals route on ${hostCount} isolated daemon host(s), recover receipts, and execute once`, { timeout: 90_000 }, async t => {
    const base = fs.realpathSync(fs.mkdtempSync('/tmp/ade-handoff-'));
    const hosts = [], projects = [];
    const tools = path.join(base, 'tools'); fs.mkdirSync(tools);
    fs.writeFileSync(path.join(tools, 'claude'), `#!/bin/sh
case "$*" in
  *--help*) echo 'The workspace trust dialog is skipped when stdout is not a TTY.'; exit 0;;
  *--version*) echo '0.0.0 (Claude Code fixture)'; exit 0;;
esac
${readClaudePrompt}
case "$prompt" in *'project 0'*) number=0;; *'project 1'*) number=1;; *) echo unknown-assignment >&2; exit 23;; esac
echo run >> '${base}/executions-'"$number"
echo '{"type":"system","subtype":"init"}'
sleep 0.3
printf 'project %s result\\n' "$number" > result.txt
echo '{"type":"result","subtype":"success","is_error":false,"result":"Project-local requested file created","usage":{"input_tokens":10,"output_tokens":4}}'
cat >/dev/null
`, { mode: 0o755 });
    const env = { PATH: `${tools}:${process.env.PATH}`, SHELL: '/bin/false' };
    let candidateAssignments = [];
    const reasoner = http.createServer(async (request, response) => {
      for await (const _chunk of request) { /* deterministic local model */ }
      if (request.method !== 'POST') { response.end('{"data":[]}'); return; }
      response.setHeader('Content-Type', 'text/event-stream');
      response.end(`data: ${JSON.stringify({ choices: [{ delta: { content: JSON.stringify({ message: 'Two scoped proposals await approval.', citations: [], assignments: candidateAssignments }) } }] })}\n\ndata: [DONE]\n\n`);
    });
    await new Promise(resolve => reasoner.listen(0, '127.0.0.1', resolve));
    t.after(async () => {
      for (const host of hosts) { host.client?.close(); await host.daemon?.stop(); }
      await new Promise(resolve => reasoner.close(resolve)); fs.rmSync(base, { recursive: true, force: true });
    });
    const profile = { id: 'assistant', display_name: 'Assistant', access: 'read', backend: { kind: 'open_ai_compatible', base_url: `http://127.0.0.1:${reasoner.address().port}/v1`, model: 'fixture', api_key_env: null } };
    for (let i = 0; i < hostCount; i++) {
      const data = path.join(base, `data-${i}`); fs.mkdirSync(data);
      const host = { data, daemon: await serve(data, env) }; hosts.push(host);
      host.connect = async () => { host.client = new DaemonClient(() => socketLink(path.join(data, 'daemon.sock'))); await host.client.start(); };
      await host.connect();
    }
    for (let i = 0; i < 2; i++) {
      const host = hosts[i % hostCount], cwd = path.join(base, `project-${i}`), counter = path.join(base, `executions-${i}`);
      fs.mkdirSync(cwd);
      const git = (...args) => execFileSync('git', args, { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
      git('init', '-q'); git('config', 'user.name', 'Fixture'); git('config', 'user.email', 'fixture@example.invalid');
      fs.writeFileSync(path.join(cwd, 'README.md'), 'base\n'); git('add', '.'); git('commit', '-qm', 'base');
      const workspaceId = `project-${i}`, threadId = `room-${i}`, workerId = `worker-${i}`;
      await host.client.call('room_create', { id: threadId, cwd, options, participants: [{ id: workerId, display_name: workerId, access: 'ask', backend: { kind: 'agent', tool: 'claude_code', model: null } }] });
      const assigned = await host.client.call('monitor_assign', { workspaceId, cwd, hostId: 'local', text: 'Track requested work', files: [], threads: [], profile });
      const owner = { workspaceId, cwd, hostId: 'local', conversationId: assigned.conversationId };
      await host.client.call('monitor_pause', { ...owner, paused: true });
      const monitor = await host.client.call('monitor_get', { workspaceId });
      const assignment = { owner, revision: monitor.revision, brief: `Create project ${i} result`, destination: { threadId, workers: [workerId], newThread: false }, mode: 'isolated', reviewCriteria: [] };
      projects.push({ host, cwd, counter, owner, assignment });
    }
    candidateAssignments = projects.map(project => project.assignment);
    const originalRequest = 'Ask worker-0 to update project-0 and worker-1 to update project-1.';
    const overview = await hosts[0].client.call('assistant_overview', { owner: projects[0].owner, text: originalRequest, history: [], projects: projects.map(project => ({ ...project.owner, revision: project.assignment.revision, availability: 'online', routingThreads: [{ id: project.assignment.destination.threadId, workers: [{ id: project.assignment.destination.workers[0], display_name: project.assignment.destination.workers[0] }] }] })) });
    assert.deepEqual(overview.assignments, candidateAssignments);
    for (let i = 0; i < projects.length; i++) {
      const project = projects[i];
      project.input = { ...overview.assignments[i], requestId: `child-${i}`, batchId: 'two-project-batch', originalRequest };
      if (i === 1) {
        // Drop the real daemon socket after it has persisted the proposal but
        // before DaemonClient receives its receipt. This is an uncertain write.
        let lostReplyId;
        const uncertain = new DaemonClient(async () => {
          const link = await socketLink(path.join(project.host.data, 'daemon.sock'));
          return { ...link,
            send(line) { const message = JSON.parse(line); if (message.cmd === 'assistant_handoff_prepare') lostReplyId = message.id; link.send(line); },
            onLine(callback) { link.onLine(line => { if (lostReplyId !== undefined && JSON.parse(line).id === lostReplyId) { link.close(); return; } callback(line); }); },
          };
        });
        await uncertain.start();
        try { await assert.rejects(uncertain.call('assistant_handoff_prepare', project.input), /lost|connection/i); }
        finally { uncertain.close(); }
      }
      project.task = (await project.host.client.call('assistant_handoff_prepare', project.input)).task;
      assert.equal(project.task.status, 'proposed'); assert.equal(project.task.attempts.length, 0); assert.equal(project.task.originalRequest, originalRequest);
      assert.equal(project.task.mode, 'isolated'); assert.equal(fs.existsSync(project.counter), false);
      const replay = await project.host.client.call('assistant_handoff_prepare', project.input);
      assert.equal(replay.task.id, project.task.id);
      for (const changed of [{ brief: 'Changed scope' }, { mode: 'read_only' }, { owner: projects[1 - i].owner }]) {
        await assert.rejects(project.host.client.call('assistant_handoff_prepare', { ...project.input, ...changed }), /different|changed|scope|payload|request|assignment/i);
      }
      await assert.rejects(project.host.client.call('assistant_handoff_prepare', { ...project.input, requestId: `stale-${i}`, revision: project.input.revision - 1 }), /stale|revision/i);
      await assert.rejects(project.host.client.call('assistant_handoff_prepare', { ...project.input, requestId: `unknown-${i}`, destination: { ...project.input.destination, workers: ['unknown'] } }), /unknown|worker/i);
      if (hostCount === 1) await assert.rejects(project.host.client.call('assistant_handoff_prepare', { ...project.input, requestId: `wrong-project-${i}`, destination: projects[1 - i].input?.destination ?? projects[1 - i].assignment.destination }), /outside|project/i);
    }
    // Persisted child receipts are recovered independently after a disconnected
    // destination. The coordinator's already prepared child is never recreated.
    const recoveredHost = hosts[hostCount - 1]; recoveredHost.client.close(); await recoveredHost.daemon.stop();
    recoveredHost.daemon = await serve(recoveredHost.data, env); await recoveredHost.connect();
    for (const project of projects) {
      const replay = await project.host.client.call('assistant_handoff_prepare', project.input);
      assert.equal(replay.task.id, project.task.id); assert.equal(replay.task.attempts.length, 0);
      if (hostCount === 2) {
        const otherHost = hosts.find(host => host !== project.host);
        await assert.rejects(otherHost.client.call('assistant_handoff_prepare', project.input), /unavailable|assignment|project/i);
      }
      const listed = await project.host.client.call('assistant_tasks_list', { owner: project.owner });
      assert.equal(listed.tasks.length, 1);
      await project.host.client.call('assistant_task_action', { taskId: replay.task.id, owner: project.owner, revision: replay.task.revision, action: 'approve', mode: 'isolated', destination: project.input.destination });
    }
    for (const project of projects) {
      const read = async () => (await project.host.client.call('assistant_tasks_list', { owner: project.owner, includeDiffs: true })).tasks.find(task => task.id === project.task.id);
      const ready = await until('project-local isolated result', async () => { const task = await read(); return task.status === 'ready_for_review' ? task : null; }).catch(async error => { error.message += `: ${JSON.stringify(await read())}`; throw error; });
      assert.equal(ready.attempts.length, 1); assert.notEqual(ready.resultData.executionPath, project.cwd);
      assert.equal(fs.existsSync(path.join(project.cwd, 'result.txt')), false); assert.match(ready.resultData.reviewDiff, /result.txt/);
      const recovered = await project.host.client.call('assistant_handoff_prepare', project.input);
      assert.equal(recovered.task.id, ready.id); assert.equal(recovered.task.attempts.length, 1);
      await assert.rejects(project.host.client.call('assistant_task_action', { taskId: ready.id, owner: project.owner, revision: ready.revision - 1, action: 'accept' }), /stale|changed|revision/i);
      const done = await project.host.client.call('assistant_task_action', { taskId: ready.id, owner: project.owner, revision: ready.revision, action: 'accept' });
      assert.equal(done.status, 'done'); assert.equal(fs.readFileSync(project.counter, 'utf8'), 'run\n');
      assert.equal(fs.readFileSync(path.join(project.cwd, 'result.txt'), 'utf8'), `project ${projects.indexOf(project)} result\n`);
    }
  });
}

// Uses the real daemon and disposable CLI/model endpoints. Crash boundary
// coverage lives in host regressions; this verifies the actual IPC/control path.
test('round 1 conversational handoff new thread, paused answers, Stop and cold replay', { timeout: 90_000 }, async t => {
  if (!fs.existsSync(bin)) { t.skip(`fixture daemon missing at ${bin}`); return; }
  const f=await workspaceFixture(t,'ade-round1');
  const h=await f.host('host');
  const cwd=f.project('project');
  const marker=path.join(f.root,'continued');
  const runLog=path.join(f.root,'runs');
  const startupProof=path.join(f.root,'announcement-checked');
  const personalFile=path.join(h.data,'saved-chats-v1','personal-assistants.json.protected-fixture');
  const proofScript=path.join(f.root,'verify-announcement.cjs');
  const brief='Inspect the project and ask before continuing.';
  fs.writeFileSync(proofScript,`
    const fs=require('node:fs');
    const prompt=JSON.parse(fs.readFileSync(0,'utf8'));
    if(prompt.type!=='user'||!prompt.message.content.includes(${JSON.stringify(brief)}))process.exit(30);
    const saved=JSON.parse(fs.readFileSync(${JSON.stringify(personalFile)},'utf8'));
    const announcements=saved.assistants.flatMap(a=>{
      const source=a.events.find(e=>e.requestId==='round1-source');
      return source ? Object.values(a.announcementReceipts??{}).filter(r=>
        r.taskId && a.messages.some(m=>m.role==='assistant' && m.eventId===source.id &&
          m.taskId===r.taskId && m.id===r.messageId && m.text.trim())) : [];
    });
    if(announcements.length!==1)process.exit(31);
    fs.appendFileSync(${JSON.stringify(startupProof)},announcements[0].taskId+'\\n');
  `);
  fs.writeFileSync(path.join(f.tools,'claude'),`#!/bin/sh
case "$*" in
 *--help*) echo 'The workspace trust dialog is skipped when stdout is not a TTY.'; exit 0;;
 *--version*) echo '0.0.0 (Claude Code fixture)'; exit 0;;
esac
echo run >> '${runLog}'
${readClaudePrompt}
printf '%s' "$prompt" | '${process.execPath}' '${proofScript}' || exit 31
echo '{"type":"system","subtype":"init"}'
echo '{"type":"control_request","request_id":"keep-going","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"header":"Continue","question":"Should I keep going?","options":[{"label":"Keep going"},{"label":"Stop here"}],"multiSelect":false}]}}}'
IFS= read -r answer
case "$answer" in *'Keep going'*) echo continued >> '${marker}';; *) exit 32;; esac
while :; do sleep 0.05; done
`,{mode:0o755});
  const project={hostId:h.hostId,workspaceId:'project',cwd};
  let calls=0;
  const reasoner=http.createServer(async(req,res)=>{
    for await (const chunk of req) {void chunk;}
    if(req.method!=='POST'){res.end('{"data":[{"id":"fixture-text","object":"model"}]}');return;}
    calls++;
    const reply=calls===1?{reply:"Handing this to Hyke. I'll keep an eye on it.",delegations:[{project,brief,destination:{threadId:null,workers:['Hyke'],newThread:true,newThreadTitle:'Round one'},mode:'read_only',reviewCriteria:[]}]}:{reply:'Hyke is waiting for your answer.'};
    res.setHeader('Content-Type','text/event-stream');
    res.end(`data: ${JSON.stringify({choices:[{delta:{content:JSON.stringify(reply)}}],usage:{prompt_tokens:1,completion_tokens:1}})}\n\ndata: [DONE]\n\n`);
  });
  await new Promise(r=>reasoner.listen(0,'127.0.0.1',r));
  t.after(()=>new Promise(r=>reasoner.close(r)));
  const profile={...f.profile,backend:{...f.profile.backend,base_url:`http://127.0.0.1:${reasoner.address().port}/v1`}};
  const hyke={id:'Hyke',display_name:'Hyke',access:'ask',backend:{kind:'agent',tool:'claude_code',model:null}};
  await h.client.call('session_save',{session:{version:1,profiles:[profile,hyke],workspaces:[{id:'project',hostId:h.hostId,path:cwd}]}});
  let assistant=await h.client.call('personal_create',{name:'Alfred',folder:f.root,profile,workspaceVersion:4});
  assistant=await configure(h,assistant.id,{projects:[{project,tools:'full'}],profile});
  const source=await h.client.call('personal_send',{assistantId:assistant.id,requestId:'round1-source',text:'Please inspect the project with Hyke in a new thread named Round one.'});
  const monitor=await until('auto monitor',()=>h.client.call('monitor_get',{workspaceId:'project'}));
  const owner={workspaceId:'project',cwd,hostId:monitor.hostId,conversationId:monitor.conversationId};
  const read=async()=>{
    const jobs=(await h.client.call('assistant_tasks_list',{owner})).tasks.filter(job=>job.lineage?.sourceEventId===source.eventId);
    assert.ok(jobs.length<=1,'one task per delegated source');
    return jobs[0];
  };
  const waiting=await until('real worker waiting',async()=>{const job=await read();return job?.status==='needs_you'&&job.resultData?.pendingQuestions?.length?job:null;});
  const assertThread = async job => {
    const { rooms } = await h.client.call('chat_list', {});
    const room = rooms.find(r => r.id === job.executionThreadId);
    assert.equal(room.title, 'Round one');
    assert.equal(room.assistantTaskHidden, undefined);
    assert.equal(room.assistantTaskId, job.id);
    assert.equal(room.assistantTaskStatus, job.status);
    assert.equal(room.assistantTaskMode, 'read_only');
    assert.equal(room.cwd, cwd);
    assert.equal(room.projectCwd, fs.realpathSync(cwd));
    const { executions } = await h.client.call('assistant_tasks_list', { owner });
    assert.equal(executions.find(e => e.taskId === job.id).pane.title, room.title);
  };
  await assertThread(waiting);
  assert.deepEqual(waiting.workers,['Hyke']);
  assert.equal(fs.readFileSync(startupProof,'utf8'),waiting.id+'\n','worker saw its durable announcement before starting');
  assert.equal(fs.readFileSync(runLog,'utf8'),'run\n');
  assert.ok(waiting.announcementGate.releasedAtMs);
  const publicAssistant=await readAssistant(h);
  assert.ok(!JSON.stringify(publicAssistant).includes('savedReply'),'IPC omits the private prepared reply');
  for(const [i,text] of ['No, wait for me','What did step 12 do?','hmm'].entries()){
    await h.client.call('personal_send',{assistantId:assistant.id,requestId:`unclear-${i}`,text});
    await until('unclear message settled',async()=>{const a=await readAssistant(h);return a.events.some(e=>e.requestId===`unclear-${i}`&&e.state==='done');});
    assert.equal((await read()).status,'needs_you',text);
    assert.equal(fs.existsSync(marker),false,text);
  }
  const offer = await h.client.call('personal_send',{assistantId:assistant.id,requestId:'plain-yes',text:'keep going'});
  const pending = await until('keep going asks which worker to continue',async()=>{
    const a = await readAssistant(h);
    return a.events.some(e=>e.id===offer.eventId && e.state==='done') ? a : null;
  });
  assert.equal(fs.existsSync(marker),false);
  assert.equal((await read()).status,'needs_you');
  const ask = pending.handoffControlConfirmations.find(c=>c.eventId===offer.eventId);
  assert.equal(ask.questionText,'Should I keep going?');
  assert.equal(ask.binding.taskId,waiting.id);
  assert.equal(ask.action,'continue');
  assert.equal(pending.messages.at(-1).text,'Keep Hyke going in “Round one”?');
  const confirmation = {assistantId:assistant.id,expectedHostId:h.hostId,requestId:'confirm-worker',text:'continue this worker',
    expectedAfterEvent:pending.counters.event,expectedAfterMessage:pending.counters.message,target:{kind:'handoff',eventId:ask.eventId}};
  await assert.rejects(h.client.call('personal_chat_reply_checked',{...confirmation,expectedAfterMessage:pending.counters.message-1}));
  assert.equal(fs.existsSync(marker),false);
  const accepted = await h.client.call('personal_chat_reply_checked',confirmation);
  await until('checked confirmation reaches worker',()=>fs.existsSync(marker));
  const again = await h.client.call('personal_chat_reply_checked',confirmation);
  assert.equal(again.eventId,accepted.eventId);
  assert.equal(again.duplicate,true);
  assert.equal(fs.readFileSync(marker,'utf8'),'continued\n');
  const stop = await h.client.call('personal_send',{assistantId:assistant.id,requestId:'ask-stop-worker',text:'stop'});
  const stopping = await until('Alfred asks before stopping a worker',async()=>{
    const a = await readAssistant(h);
    return a.events.some(e=>e.id===stop.eventId && e.state==='done') ? a : null;
  });
  assert.match(stopping.messages.at(-1).text,/Stop .*\?/i);
  assert.ok(!(await read()).attempts.at(-1).finishedAtMs);
  await h.client.call('personal_chat_reply_checked',{assistantId:assistant.id,expectedHostId:h.hostId,requestId:'confirm-stop',
    text:'yes',expectedAfterEvent:stopping.counters.event,expectedAfterMessage:stopping.counters.message,
    target:{kind:'handoff',eventId:stop.eventId}});
  const settled=await until('worker stop settles',async()=>{const job=await read();return job.status==='cancelled'&&job.attempts.at(-1).finishedAtMs?job:null;});
  assert.equal(settled.attempts.length,1);
  await h.client.call('personal_pause',{assistantId:assistant.id,requestId:'pause-before-restart',paused:true});
  await h.stop(); await h.start();
  const restored=await read();
  assert.equal(restored.status,'cancelled');assert.equal(restored.id,settled.id);
  await assertThread(restored);
  assert.equal(restored.executionThreadId,settled.executionThreadId);assert.equal(restored.attempts.length,1);
  assert.equal(fs.readFileSync(runLog,'utf8'),'run\n','cold relaunch never reruns the worker');
  const replay=await h.client.call('personal_send',{assistantId:assistant.id,requestId:'round1-source',text:'Please inspect the project with Hyke in a new thread named Round one.'});
  assert.equal(replay.eventId,source.eventId);
  assert.equal((await read()).id,settled.id);
  assert.equal(fs.readFileSync(runLog,'utf8'),'run\n','replay never reruns the worker');
});
