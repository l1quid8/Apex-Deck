import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import { mountWorktree } from '../src/worktreeMount.ts';
import * as roomRecovery from '../src/roomRecovery.ts';

// Choosing the worktree a new thread starts in, on the phone: what the opening screen offers, and what the
// first Send asks the machine for.
const { draftWorktrees, samePath, worktreeName } = await import(new URL('../src/phone/worktrees.ts', import.meta.url).href);

const ROOT = '/Users/you/apex-deck', TREES = '/Users/you/apex-deck-worktrees';
const tree = (over = {}) => ({ path: `${TREES}/feat-x`, head: 'abcdef1234', branch: 'feat/x', main: false, locked: false, prunable: false, changes: 0, task: false, copy: null, ...over });
const main = tree({ path: ROOT, branch: 'main', main: true });

test('the picker is available to add the first linked worktree and defaults to the project folder', () => {
  assert.equal(draftWorktrees([main], ROOT, undefined).label, 'main');
  assert.equal(draftWorktrees([], ROOT, undefined).label, null, 'the list has not arrived');
  const both = draftWorktrees([main, tree()], ROOT, undefined);
  assert.equal(both.label, 'main');
  assert.equal(both.current, ROOT);
  const picked = draftWorktrees([main, tree()], `${ROOT}/`, `${TREES}/feat-x`);
  assert.deepEqual([picked.label, picked.current], ['feat/x', `${TREES}/feat-x`]);
});

test('only folders a thread can work in are offered: no agent copies, assistant tasks or missing folders', () => {
  const copy = tree({ path: '/copies/a', branch: null, copy: { bot: 'Jigga', thread: 't1', threadTitle: 'x', state: 'working', reason: null } });
  const items = [main, tree(), copy, tree({ path: '/task', task: true }), tree({ path: '/gone', prunable: true }), tree({ path: '/locked', branch: 'fix/locked', locked: true })];
  assert.deepEqual(draftWorktrees(items, ROOT, undefined).choices.map((item) => item.path), [ROOT, `${TREES}/feat-x`, '/locked']);
});

test('a chosen worktree that has since gone keeps its name, so another can be chosen', () => {
  const gone = draftWorktrees([main], ROOT, `${TREES}/feat-x`);
  assert.equal(gone.label, 'feat-x');
  assert.deepEqual(gone.choices, [main]);
});

test('a project in a subfolder of its repository keeps starting there', () => {
  assert.equal(draftWorktrees([main, tree()], `${ROOT}/crates`, undefined).label, null);
});

test('a worktree is named by its branch, or by its folder when it has none', () => {
  assert.equal(worktreeName(tree()), 'feat/x');
  assert.equal(worktreeName(tree({ branch: null })), 'feat-x');
});

// ---- The first Send ----

const { transform } = createRequire(import.meta.url)('sucrase');
const source = fs.readFileSync(new URL('../src/phone/PhoneApp.tsx', import.meta.url), 'utf8');
const start = source.indexOf('      if (viewingPending && pending) {', source.indexOf('  async function send()'));
const end = source.indexOf('      } else if (pane && ', start);
assert.ok(start >= 0 && end > start);
const code = transform(source.slice(start, end) + '\n}', { transforms: ['typescript'] }).code;
const create = new Function('env', `with(env){return (async()=>{${code}})()}`);

/** A machine that keeps rooms as apex-host does: a room opens where it was saved, only a mount moves it, and a deleted id never opens again. */
function machine(kind) {
  const rooms = {}, asked = [], deleted = new Set();
  const box = { rooms, asked, refuse: null };
  const snapshot = () => ({ participants: [{ id: 'opussy' }], transcript: [] });
  const open = (id, cwd) => {
    if (deleted.has(id)) throw new Error('This thread was permanently deleted. Create a new thread instead.');
    rooms[id] ??= { cwd, projectCwd: cwd }; return snapshot();
  };
  const backend = {
    async call(cmd, args) {
      asked.push([cmd, args.cwd ?? null]);
      if (cmd === 'room_create') return open(args.id, args.cwd);
      if (cmd === 'room_mount') { if (box.refuse) throw new Error(box.refuse); rooms[args.id].cwd = args.cwd; return { cwd: args.cwd }; }
      assert.equal(cmd, 'chat_update_meta');
    },
    async roomCreate(id, _agents, _options, cwd) { asked.push(['reopen', cwd]); return open(id, cwd); },
    async roomState(id) { if (!rooms[id]) throw new Error(`no group chat with id ${id}`); return { cwd: rooms[id].cwd, snapshot: snapshot() }; },
    async roomSetPlan() { asked.push(['plan', null]); },
    async roomDelete(id) { asked.push(['delete', null]); delete rooms[id]; deleted.add(id); },
  };
  return Object.assign(box, { host: { backend, supports: (cap) => kind === 'server' && cap === 'work_profile_ids_v1', machine: { id: kind, name: kind } } });
}

function sending(box, kind, tree) {
  const env = {
    activeBox: { current: 'draft' }, lock: { reserve: () => true },
    openWorkspace: { id: 'ws', name: 'apex-deck', path: ROOT }, canStartOn: () => ({ ok: true }), viewingPending: true,
    pending: { id: 'draft', workspaceId: 'ws', tree }, pendingAgents: [{ id: 'opussy', backend: { kind: 'agent' } }], pendingRoomIds: { current: {} },
    pane: null, participants: [], transcriptLength: 0, serverCatalog: kind === 'server', profileHostId: kind === 'server' ? 'server' : null, host: box.host,
    async machineNewThread() { return {}; }, ...roomRecovery, mountWorktree, samePath, folderName: (path) => path.split('/').pop(), words: (error) => error.message,
    pendingDraftPlans: { draft: true }, async setPlanBeforeContinuation(id, on, set, save) { await set(id, on); await save(); },
    draft: { text: 'hello', files: [] }, drafts: { draft: { text: 'hello', files: [] } }, saved: { panes: [] }, reads: 0,
    worktreeState: { async load() { env.reads++; } },
    async saveSession(update) { env.saved = update(env.saved); },
    async refreshChats() { env.listed = Object.entries(box.rooms).map(([id, room]) => ({ id, kind: 'work', ...room })); return env.listed; },
    threadTitleFromMessage: (text) => text, toPerson: (config) => config, threadKey: (pane, host) => `${host}:${pane.id}`, movedRef: { current: {} }, shareDrafts: { move() {} },
    setDrafts: (update) => { env.drafts = update(env.drafts); }, tldrOf: () => false, setPending: (value) => { env.nextPending = value(env.pending); }, setPendingDraftPlans() {},
    setOpenHost() {}, setOpenId: (id) => { env.openId = id; }, setNotice() {}, setMenu() {},
  };
  return env;
}

test('the first Send opens the thread in its project, then mounts the worktree before anything else', async () => {
  for (const kind of ['mac', 'server']) {
    const box = machine(kind), env = sending(box, kind, `${TREES}/feat-x`);
    await create(env);
    const room = box.rooms[env.openId];
    assert.equal(room.cwd, `${TREES}/feat-x`, kind);
    // The machine files a thread under the folder it was opened in: the worktree must not become a project.
    assert.equal(room.projectCwd, ROOT, kind);
    const steps = box.asked.map(([cmd]) => cmd);
    assert.ok(steps.indexOf('room_mount') < steps.indexOf('plan'), `${kind}: plan mode is set on the thread that will run`);
    if (kind === 'mac') assert.equal(env.saved.panes[0].mount, `${TREES}/feat-x`, 'the Mac saves where it works');
    else assert.equal(env.listed[0].cwd, `${TREES}/feat-x`, 'the server lists it there from the start');
    assert.equal(env.nextPending, null);
  }
});

test('a new thread in the project folder starts as it always has, with no mount', async () => {
  for (const kind of ['mac', 'server']) {
    const box = machine(kind), env = sending(box, kind, undefined);
    await create(env);
    assert.equal(box.rooms[env.openId].cwd, ROOT);
    assert.ok(!box.asked.some(([cmd]) => cmd === 'room_mount'));
    if (kind === 'mac') assert.equal(env.saved.panes[0].mount, undefined);
  }
});

test('a refused worktree sends nothing, leaves no empty thread and keeps the draft', async () => {
  const box = machine('mac'), env = sending(box, 'mac', `${TREES}/feat-x`);
  box.refuse = 'That worktree folder is missing.';
  await assert.rejects(create(env), /Couldn’t start in feat-x: That worktree folder is missing\. Your draft is still here\./);
  assert.deepEqual(box.rooms, {});
  assert.deepEqual(env.saved.panes, []);
  assert.equal(env.drafts.draft.text, 'hello');
  assert.equal(env.nextPending, undefined);
  assert.equal(env.reads, 1, 'the list is read again, so the missing worktree drops out of it');
  // Another choice then starts afresh.
  box.refuse = null; env.pane = null; env.pending = { ...env.pending, tree: undefined };
  await create(env);
  assert.equal(Object.values(box.rooms).length, 1);
  assert.equal(box.rooms[env.openId].cwd, ROOT);
});

test('when the link drops during the mount, the next Send works in the folder then chosen, not the earlier one', async () => {
  const box = machine('mac'), env = sending(box, 'mac', `${TREES}/feat-x`);
  const { call, roomDelete } = box.host.backend;
  // The machine mounts it, but the answer never arrives and neither does the request to take it back.
  box.host.backend.call = async (cmd, args) => { const answer = await call(cmd, args); if (cmd === 'room_mount') throw new Error('Connection lost.'); return answer; };
  box.host.backend.roomDelete = async () => { throw new Error('Connection lost.'); };
  await assert.rejects(create(env), /Connection lost/);
  Object.assign(box.host.backend, { call, roomDelete });
  env.pane = null; env.pending = { ...env.pending, tree: undefined };
  await create(env);
  assert.equal(Object.values(box.rooms).length, 1, 'the same thread is used');
  assert.equal(box.rooms[env.openId].cwd, ROOT);
  assert.equal(env.saved.panes[0].mount, undefined);
});

test('when the empty thread was removed but the answer was lost, the next Send starts a new one', async () => {
  for (const kind of ['mac', 'server']) for (const next of [`${TREES}/feat-x`, undefined]) {
    const box = machine(kind), env = sending(box, kind, `${TREES}/feat-x`);
    const { roomDelete } = box.host.backend;
    box.refuse = 'That worktree folder is missing.';
    box.host.backend.roomDelete = async (id) => { await roomDelete(id); throw new Error('Connection lost.'); };
    await assert.rejects(create(env), /That worktree folder is missing/);
    assert.deepEqual(box.rooms, {});
    const removed = env.pendingRoomIds.current.draft.id;
    box.refuse = null; env.pane = null; env.pending = { ...env.pending, tree: next };
    await create(env);
    assert.notEqual(env.openId, removed, `${kind}: a deleted id never opens again`);
    assert.deepEqual(Object.keys(box.rooms), [env.openId]);
    assert.equal(box.rooms[env.openId].cwd, next ?? ROOT);
    assert.equal(env.nextPending, null);
  }
});

test('any other refusal to open the thread is shown, and is not tried again', async () => {
  const box = machine('server'), env = sending(box, 'server', undefined);
  const { call } = box.host.backend;
  let opens = 0;
  box.host.backend.call = async (cmd, args) => { if (cmd === 'room_create') { opens++; throw new Error('Connection lost.'); } return call(cmd, args); };
  await assert.rejects(create(env), /Connection lost/);
  await assert.rejects(create(env), /Connection lost/);
  assert.equal(opens, 2, 'one try for each Send');
});

test('first send reserves the room before publication and leaves a different thread open', async () => {
  const box = machine('mac'), env = sending(box, 'mac', undefined);
  let reserved;
  env.lock.reserve = key => { reserved = key; return true; };
  env.saveSession = async update => {
    env.saved = update(env.saved);
    assert.equal(reserved, 'mac:' + env.saved.panes[0].id);
    env.activeBox.current = 'mac:another';
  };
  await create(env);
  assert.equal(env.openId, undefined);
  assert.equal(env.drafts[reserved].text, 'hello');
  assert.equal(env.nextPending, null);
});
