// DaemonClient against the real apex-daemon: a chat, a dropped connection
// mid-turn that resumes with nothing missed or doubled, and a restarted
// daemon that asks for a resync.
import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import http from 'node:http';
import { fileURLToPath } from 'node:url';
import { DaemonClient } from '../../src/daemon/client.ts';
import { resolveDraftRoster, workDraftRoster, draftAgents } from '../../src/phone/agentEdit.ts';
import { parseChatProfiles } from '../../src/chatCatalog.ts';
import { socketLink } from './link.mjs';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const BIN = process.env.APEX_DAEMON_BIN ?? path.join(repo, 'target/debug/apex-daemon');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function until(what, test, ms = 20_000) {
  const start = Date.now();
  for (;;) {
    const value = await test();
    if (value) return value;
    if (Date.now() - start > ms) throw new Error(`timed out waiting for ${what}`);
    await sleep(25);
  }
}

/** `serve --exit-on-stdin-close` on `data`; ready once daemon.json exists. */
async function serve(data, env = process.env) {
  fs.rmSync(path.join(data, 'daemon.json'), { force: true });
  const child = spawn(BIN, ['serve', '--exit-on-stdin-close', '--data-dir', data], { stdio: ['pipe', 'ignore', 'pipe'], env });
  let stderr = '';
  child.stderr.on('data', (d) => { stderr += d; });
  let exited = null;
  child.on('exit', (code) => { exited = code; });
  await until('daemon.json', () => {
    if (exited !== null) throw new Error(`the daemon exited (${exited}):\n${stderr}`);
    return fs.existsSync(path.join(data, 'daemon.json'));
  });
  return {
    child,
    stop: () => new Promise((resolve) => { child.once('exit', resolve); child.stdin.end(); }),
  };
}

const options = { policy: 'mention', max_bot_hops: 3 };
const shell = (id, script) => ({ id, display_name: id, backend: { kind: 'cli', program: 'sh', args: ['-c', script] } });
const added = (p) => p.event.type === 'message_added' ? p.event.message : null;

test('a client chats, resumes after a drop mid-turn, and is told to resync after a restart', { timeout: 60_000 }, async (t) => {
  const data = fs.mkdtempSync('/tmp/ade-');
  let daemon = await serve(data);
  let link = null;
  const client = new DaemonClient(async () => (link = await socketLink(path.join(data, 'daemon.sock'))), { delay: () => 100 });
  t.after(async () => { client.close(); await daemon.stop(); fs.rmSync(data, { recursive: true, force: true }); });
  const statuses = [];
  client.onStatus((s) => statuses.push(s.kind));
  const messages = [];
  client.on('room-event', (p) => { const m = added(p); if (m) messages.push(m.text); });
  const started = [];
  client.on('room-event', (p) => { if (p.event.type === 'turn_started') started.push(p.event.id); });

  const welcome = await client.start();
  assert.equal(welcome.protocol, 1);
  assert.ok(welcome.capabilities.includes('assistant_delegation'), 'the current host enables its assistant commands');
  assert.ok(welcome.capabilities.includes('assistant_isolation'), 'the current host enables isolated worktree tasks');
  assert.ok(welcome.capabilities.includes('monitor_profile_update'));
  assert.equal(welcome.resumed, false);

  const room = await client.call('room_create', {
    id: 't1', options, cwd: null,
    participants: [shell('bot', 'echo hello from bot'), shell('slow', 'sleep 1; echo slow reply')],
  });
  assert.deepEqual(room.transcript, []);
  await client.call('room_post', { id: 't1', text: '@bot hi' });
  assert.deepEqual(messages, ['@bot hi', 'hello from bot']);

  // Drop the connection while slow works; its reply lands while we're away.
  const posted = client.call('room_post', { id: 't1', text: '@slow go' }).then(() => 'answered', (e) => e.message);
  await until('slow to start', () => started.includes('slow'));
  link.socket.destroy();
  assert.equal(await posted, 'The connection to the host was lost, so this may not have finished.');
  await until('the reconnect', () => statuses.at(-1) === 'connected' && statuses.includes('reconnecting'));
  await until('the reply', () => messages.includes('slow reply'));
  await sleep(1500);
  assert.deepEqual(messages, ['@bot hi', 'hello from bot', '@slow go', 'slow reply']);
  assert.ok(!statuses.includes('resync'));

  // A new boot can't resume: the window has to reload.
  await daemon.stop();
  daemon = await serve(data);
  await until('the resync', () => statuses.at(-1) === 'resync');
});

test('VPS first send uses its saved credential with the Mac offline and its roster cached', { timeout: 30000 }, async t => {
  const data = fs.mkdtempSync('/tmp/ade-vps-');
  const daemon = await serve(data, { ...process.env, DECK_TEST_PROFILE_KEY: 'fixture-token' });
  const phone = new DaemonClient(() => socketLink(path.join(data, 'daemon.sock')));
  const authenticatedTitles = [], authenticatedReplies = [];
  const provider = http.createServer(async (req, res) => {
    if (req.headers.authorization !== 'Bearer fixture-token') {
      res.writeHead(401).end();
    } else if (req.method === 'POST') {
      let raw = '';
      for await (const chunk of req) raw += chunk;
      const body = JSON.parse(raw);
      const title = body.messages[0].content.startsWith('You write concise thread titles');
      (title ? authenticatedTitles : authenticatedReplies).push(body);
      const content = title ? 'Authenticated Thread Title' : 'Authenticated reply';
      res.writeHead(200, { 'Content-Type': 'text/event-stream' });
      res.end(`data: ${JSON.stringify({ choices: [{ delta: { content } }] })}\n\ndata: [DONE]\n\n`);
    } else {
      res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify({ data: [{ id: 'fixture' }] }));
    }
  });
  t.after(async () => {
    phone.close();
    provider.closeAllConnections();
    await new Promise(resolve => provider.close(resolve));
    await daemon.stop();
    fs.rmSync(data, { recursive: true, force: true });
  });
  await new Promise(resolve => provider.listen(0, '127.0.0.1', resolve));
  const welcome = await phone.start();
  assert.ok(welcome.capabilities.includes('work_profile_ids_v1'));
  const backend = { kind: 'open_ai_compatible', base_url: `http://127.0.0.1:${provider.address().port}/v1`, model: 'fixture', api_key_env: 'DECK_TEST_PROFILE_KEY' };
  fs.writeFileSync(path.join(data, 'saved-chats-v1', 'session.json'), JSON.stringify({ version: 1, profiles: [{ id: 'api', display_name: 'API', backend }] }));
  const { profiles } = await phone.call('chat_profiles');
  assert.equal(profiles[0].chatOk, true);
  assert.equal(profiles[0].profile.backend.api_key_env, null);
  const cachedMac = [{ id: 'api', display_name: 'Mac API', backend: { ...backend, api_key_env: 'MAC_ONLY_KEY' } }];
  const redacted = profiles.map(row => row.profile);
  assert.deepEqual(resolveDraftRoster('vps', cachedMac, null), { profileHostId: 'vps', profiles: [] });
  assert.deepEqual(resolveDraftRoster('vps', cachedMac, { hostId: 'another-vps', profiles: redacted }).profiles, []);
  const selected = draftAgents(resolveDraftRoster('vps', cachedMac, { hostId: 'vps', profiles: redacted }).profiles);
  assert.deepEqual(selected, redacted);
  const cwd = path.join(data, '..', path.basename(data) + '-project');
  fs.mkdirSync(cwd);
  t.after(() => fs.rmSync(cwd, { recursive: true, force: true }));
  const id = 'first-send';
  await assert.rejects(phone.call('room_create', { id, cwd, options, participants: { profiles: ['deleted'] } }), /no saved agent/);
  await phone.call('room_create', { id, cwd, options, participants: { profiles: selected.map(profile => profile.id) } });
  await phone.call('room_post', { id, text: '@api hello' });
  const { snapshot } = await phone.call('room_state', { id });
  assert.equal(snapshot.transcript.at(-1).text, 'Authenticated reply');
  const checkCalls = async (roomId, text, total) => {
    await until('the automatic title', async () =>
      (await phone.call('chat_list', {})).rooms.find(room => room.id === roomId)?.title === 'Authenticated Thread Title');
    assert.equal(authenticatedReplies.length, total);
    assert.equal(authenticatedReplies.at(-1).messages.at(-1).content, '[User]: ' + text);
    assert.equal(authenticatedTitles.length, total);
    const title = authenticatedTitles.at(-1);
    assert.equal(title.messages.length, 2);
    assert.equal(title.messages[0].role, 'system');
    assert.equal(title.messages[1].role, 'user');
    assert.equal(title.messages[1].content, `<message>\n${text}\n</message>`);
    assert.ok(!title.tools?.length);
  };
  await checkCalls(id, '@api hello', 1);
  const targeted = { id: 'targeted-chat', text: '@api targeted hello', targets: ['api'], client_message_id: 'typed-1', max_bot_hops: 0 };
  await phone.call('chat_create', { id: targeted.id, title: 'New chat', participants: [{ profile: 'api' }], options });
  await phone.call('room_post_to', targeted);
  await phone.call('room_post_to', targeted);
  await until('the targeted text reply after replay', async () =>
    (await phone.call('room_state', { id: targeted.id })).snapshot.transcript.at(-1)?.text === 'Authenticated reply');
  await checkCalls(targeted.id, targeted.text, 2);
});

test('a saved custom CLI appears in the VPS Work picker and answers the first message', async t => {
  const data = fs.mkdtempSync('/tmp/ade-work-cli-');
  const daemon = await serve(data);
  const phone = new DaemonClient(() => socketLink(path.join(data, 'daemon.sock')));
  t.after(async () => {
    phone.close();
    await daemon.stop();
    fs.rmSync(data, { recursive: true, force: true });
  });
  await phone.start();
  const cli = shell('custom', 'echo Custom CLI reply');
  fs.writeFileSync(path.join(data, 'saved-chats-v1', 'session.json'), JSON.stringify({ version: 1, profiles: [cli] }));
  const rows = parseChatProfiles(await phone.call('chat_profiles'));
  assert.equal(rows.find(row => row.profile.id === cli.id)?.ok, false);
  const roster = workDraftRoster('vps', rows);
  const selected = draftAgents(resolveDraftRoster('vps', [], roster).profiles);
  const ids = selected.map(profile => profile.id);
  assert.deepEqual(ids, [cli.id]);
  const id = 'cli-first-send';
  const cwd = fs.mkdtempSync('/tmp/ade-cli-project-');
  t.after(() => fs.rmSync(cwd, { recursive: true, force: true }));
  await phone.call('room_create', { id, cwd, options, participants: { profiles: ids } });
  await phone.call('room_post', { id, text: '@custom hello' });
  const { snapshot } = await phone.call('room_state', { id });
  assert.equal(snapshot.transcript.at(-1).text, 'Custom CLI reply');
});

test('two devices receive model/reasoning edits without overwriting unrelated settings', { timeout: 30_000 }, async (t) => {
  const data = fs.mkdtempSync('/tmp/ade-settings-sync-');
  const daemon = await serve(data);
  const connect = () => new DaemonClient(() => socketLink(path.join(data, 'daemon.sock')));
  const phone = connect(); const desktop = connect();
  t.after(async () => { phone.close(); desktop.close(); await daemon.stop(); fs.rmSync(data, { recursive: true, force: true }); });
  await Promise.all([phone.start(), desktop.start()]);
  const events = [[], []];
  [phone, desktop].forEach((client, i) => client.on('room-event', p => { if (p.room === 'sync' && p.event.type === 'participant_changed') events[i].push(p.event.participant); }));
  const base = { id: 'null', display_name: 'Null', persona: '', access: 'ask', effort: 'high', backend: { kind: 'open_ai_compatible', base_url: 'http://127.0.0.1:1', model: 'old', api_key_env: null } };
  await phone.call('room_create', { id: 'sync', participants: [base], options, cwd: null });
  const first = await phone.call('room_update_participant', { id: 'sync', base, participant: { ...base, backend: { ...base.backend, model: 'new' } } });
  assert.equal(first.backend.model, 'new');
  // The desktop still has the opening config. Its reasoning edit must not undo the phone's model.
  const second = await desktop.call('room_update_participant', { id: 'sync', base, participant: { ...base, effort: 'low' } });
  assert.equal(second.backend.model, 'new');
  assert.equal(second.effort, 'low');
  await until('both clients to see both settings changes', () => events.every(list => list.length === 2));
  assert.deepEqual(events[0], events[1]);
  assert.deepEqual(events[0].at(-1), second);
  // Explicit Default remains a real edit; an untouched model remains intact.
  const third = await phone.call('room_update_participant', { id: 'sync', base: second, participant: { ...second, effort: null } });
  assert.equal(third.effort, null);
  assert.equal(third.backend.model, 'new');
  const state = await desktop.call('room_state', { id: 'sync' });
  assert.deepEqual(state.snapshot.participants[0], third);
});


test('a bot saved with the retired Auto setting keeps its level after a restart', { timeout: 30_000 }, async t => {
  const data = fs.mkdtempSync('/tmp/ade-auto-');
  let daemon = await serve(data);
  const connect = () => new DaemonClient(() => socketLink(path.join(data, 'daemon.sock')));
  let client = connect();
  t.after(async () => { client.close(); await daemon.stop(); fs.rmSync(data, { recursive: true, force: true }); });
  await client.start();
  const bot = { id: 'null', display_name: 'Null', backend: { kind: 'agent', tool: 'codex', model: null }, persona: '', access: 'read', effort: 'ultra', auto_effort: true };
  await client.call('room_create', { id: 'auto', participants: [bot], options, cwd: null });
  client.close(); await daemon.stop();
  daemon = await serve(data); client = connect(); await client.start();
  const state = await client.call('room_create', { id: 'auto', participants: [], options, cwd: null });
  assert.equal(state.participants[0].auto_effort, undefined);
  assert.equal(state.participants[0].effort, 'ultra');
});

test('phone roster edits reach an already open desktop room', { timeout: 30_000 }, async t => {
  const data = fs.mkdtempSync('/tmp/ade-roster-sync-');
  const daemon = await serve(data);
  const connect = () => new DaemonClient(() => socketLink(path.join(data, 'daemon.sock')));
  const phone = connect(); const desktop = connect();
  t.after(async () => { phone.close(); desktop.close(); await daemon.stop(); fs.rmSync(data, { recursive: true, force: true }); });
  await Promise.all([phone.start(), desktop.start()]);
  await desktop.call('room_create', { id: 'roster', participants: [], options, cwd: null });
  const events = [];
  desktop.on('room-event', p => { if (p.room === 'roster' && p.event.type === 'participants_changed') events.push({ ...p.event, recovery_seq: p.recovery_seq }); });
  await phone.call('room_add_participant', { id: 'roster', participant: shell('null', 'echo reply') });
  await until('desktop hears addition', () => events.length === 1);
  assert.deepEqual(events[0].participants.map(p => p.id), ['null']);
  await phone.call('room_remove_participant', { id: 'roster', participant: 'null' });
  await until('desktop hears removal', () => events.length === 2);
  assert.deepEqual(events[1].participants, []);
  assert.ok(events[1].recovery_seq > events[0].recovery_seq);
  const state = await desktop.call('room_state', { id: 'roster' });
  assert.deepEqual(state.snapshot.participants, []);
});

test('a renamed bot answers to its new name only, and a clashing or letterless name is refused', { timeout: 30_000 }, async t => {
  const data = fs.mkdtempSync('/tmp/ade-rename-');
  const daemon = await serve(data);
  const client = new DaemonClient(() => socketLink(path.join(data, 'daemon.sock')));
  t.after(async () => { client.close(); await daemon.stop(); fs.rmSync(data, { recursive: true, force: true }); });
  await client.start();
  const replies = [];
  client.on('room-event', p => { const m = added(p); if (p.room === 'rename' && m?.speaker.kind === 'bot') replies.push(m.text); });
  // The bot replies with the first line of what it is given: who it is told it is.
  const jigga = { ...shell('jigga', 'head -n 1'), display_name: 'Jigga' };
  const nul = { ...shell('null', 'echo ok'), display_name: 'Null' };
  // Null first: a message naming nobody goes to the first bot, so only a real match reaches Atlas.
  await client.call('room_create', { id: 'rename', participants: [nul, jigga], options, cwd: null });
  const atlas = await client.call('room_update_participant', { id: 'rename', base: jigga, participant: { ...jigga, display_name: 'Atlas' } });
  assert.equal(atlas.id, 'jigga', 'the id it is saved under never changes');
  assert.deepEqual(await client.call('room_targets', { id: 'rename', text: '@atlas who are you?' }), ['jigga']);
  assert.deepEqual(await client.call('room_targets', { id: 'rename', text: '@jigga still there?' }), ['null'], 'its old name is gone, so the message names nobody');
  await client.call('room_post', { id: 'rename', text: '@atlas who are you?' });
  assert.match(replies.at(-1), /^You are Atlas \(@atlas\)/, 'its instructions use the new name');
  await assert.rejects(client.call('room_add_participant', { id: 'rename', participant: { ...shell('atlas', 'echo hi'), display_name: 'Atlas' } }), /Atlas in this chat already answers to @atlas/);
  await assert.rejects(client.call('room_update_participant', { id: 'rename', base: atlas, participant: { ...atlas, display_name: 'null' } }), /Null in this chat already answers to @null/);
  await assert.rejects(client.call('room_update_participant', { id: 'rename', base: atlas, participant: { ...atlas, display_name: '-_-' } }), /A name needs a letter or a number/);
  await client.call('room_add_participant', { id: 'rename', participant: { ...shell('jigga-2', 'echo hi'), display_name: 'Jigga' } });
  assert.deepEqual(await client.call('room_targets', { id: 'rename', text: '@jigga hi' }), ['jigga-2'], 'a bot called that now gets it');
});

test('a bot can be renamed while it is replying', { timeout: 30_000 }, async t => {
  const data = fs.mkdtempSync('/tmp/ade-rename-busy-');
  const daemon = await serve(data);
  const client = new DaemonClient(() => socketLink(path.join(data, 'daemon.sock')));
  t.after(async () => { client.close(); await daemon.stop(); fs.rmSync(data, { recursive: true, force: true }); });
  await client.start();
  const started = [];
  client.on('room-event', p => { if (p.room === 'busy' && p.event.type === 'turn_started') started.push(p.event.id); });
  const slow = { ...shell('slow', 'sleep 1; echo done'), display_name: 'Slow' };
  await client.call('room_create', { id: 'busy', participants: [slow], options, cwd: null });
  const posted = client.call('room_post', { id: 'busy', text: '@slow go' });
  await until('slow to start', () => started.includes('slow'));
  const renamed = await client.call('room_update_participant', { id: 'busy', base: slow, participant: { ...slow, display_name: 'Turtle' } });
  assert.equal(renamed.display_name, 'Turtle');
  await posted;
  assert.deepEqual(await client.call('room_targets', { id: 'busy', text: '@turtle next' }), ['slow']);
});
