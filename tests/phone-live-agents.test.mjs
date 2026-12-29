import test from 'node:test';
import assert from 'node:assert/strict';
import { LiveAgents, loadSheetTemplates, cacheLayout, layoutOnly, watchAgents, threadAgentOptions } from '../src/phone/liveAgents.ts';

const session = (id, profileRevision = 1) => ({
  version: 1, workspaces: [{ id: 'work' }], panes: [{ id: 'thread' }],
  profiles: id ? [{ id }] : [], profileRevision, profileSavedBy: 'desktop:1',
});
function connect(load, changed = () => {}) {
  let emit;
  const host = { machine: { id: 'local' }, backend: {
    sessionLoad: load,
    onSessionChanged: async cb => { emit = cb; return () => {}; },
  }};
  const roster = new LiveAgents(host, changed);
  roster.start();
  return { roster, host, emit };
}

test('offline migration keeps projects and threads but drops the roster and author', () => {
  const original = session('private-agent');
  const storage = new Map();
  cacheLayout({ setItem: storage.set.bind(storage) }, 'session', original);
  const cached = JSON.parse(storage.get('session'));
  assert.deepEqual(cached, { version: 1, workspaces: original.workspaces, panes: original.panes, profiles: [] });
  assert.deepEqual(layoutOnly(original), cached);
  assert.equal(original.profiles[0].id, 'private-agent');
});

test('profile events beat delayed reads, including deletion and stale revisions', async () => {
  const pending = Promise.withResolvers();
  const { roster, emit } = connect(() => pending.promise);
  emit(session('new', 2));
  pending.resolve(session('old'));
  await pending.promise;
  assert.deepEqual(roster.profiles, [{ id: 'new' }]);
  emit(session(null, 3));
  emit(session('stale', 2));
  assert.deepEqual(roster.profiles, []);
});

test('thread Agents reports the owner’s load, retry, empty and already-present states separately', async () => {
  const first = Promise.withResolvers(), next = Promise.withResolvers();
  let reads = 0;
  const updates = [];
  const { roster, host, emit } = connect(() => ++reads === 1 ? first.promise : next.promise,
    () => updates.push(threadAgentOptions(roster, []).status));
  host.machine.name = 'Studio VPS';
  const choices = (members = []) => threadAgentOptions(roster, members);
  assert.match(choices().status, /Loading.*Studio VPS/);
  first.reject(new Error('private transport details'));
  await Promise.resolve();
  const { retry, status } = choices();
  assert.match(status, /Couldn’t load.*Studio VPS/);
  assert.doesNotMatch(status, /private/);
  const finished = retry();
  retry();
  assert.equal(reads, 2);
  assert.match(choices().status, /Loading/);
  next.resolve(session('Ash'));
  await finished;
  assert.deepEqual(updates, [status, 'Loading agents from Studio VPS…', '']);
  assert.deepEqual(choices().available, [{ id: 'Ash' }]);
  assert.match(choices([{ id: 'Ash' }]).status, /Studio VPS.*already here/);
  emit(session(null, 2));
  assert.match(choices().status, /No saved agents.*Studio VPS.*More → Agents/);
  assert.deepEqual(choices().available, []);
});

test('a successful older or unversioned read keeps the newer connected roster, including on Retry', async () => {
  let reply = session('latest', 2);
  const { roster } = connect(async () => reply);
  await Promise.resolve();
  const choices = () => threadAgentOptions(roster, []);
  for (reply of [session('old', 1), { profiles: [{ id: 'unversioned' }] }]) {
    await roster.refresh();
    assert.equal(choices().status, '');
    assert.deepEqual(choices().available, [{ id: 'latest' }]);
  }
  reply = undefined;
  await roster.refresh();
  assert.deepEqual(choices().available, []);
  reply = session('stale', 1);
  await choices().retry();
  assert.equal(choices().status, '');
  assert.deepEqual(choices().available, [{ id: 'latest' }]);
});

test('thread Agents hides add choices after a failed reload and never retries a replaced owner', async () => {
  let reads = 0;
  const { roster } = connect(async () => {
    if (++reads === 1) return session('old', 2);
    throw new Error('offline');
  });
  await Promise.resolve();
  await roster.refresh();
  const choices = () => threadAgentOptions(roster, []);
  assert.deepEqual(choices().available, []);
  const { retry } = choices();
  roster.close();
  const current = connect(async () => session('current'));
  await retry();
  assert.equal(reads, 2);
  assert.match(choices().status, /Reconnect/);
  assert.equal(threadAgentOptions(undefined, []).retry, undefined);
  assert.deepEqual(threadAgentOptions(current.roster, []).available, [{ id: 'current' }]);
});

test('same ID reconnect cannot revive a disconnected host through events, loads or queued writes', async () => {
  const pending = Promise.withResolvers();
  const old = connect(() => pending.promise);
  old.roster.close();
  const current = connect(async () => session('second'));
  pending.resolve(session('first'));
  await pending.promise;
  old.emit(session('ghost', 5));
  await assert.rejects(old.roster.save(() => [], 'phone:1'), /Reconnect/);
  assert.deepEqual(old.roster.profiles, []);
  assert.deepEqual(current.roster.profiles, [{ id: 'second' }]);
  current.roster.close();
  assert.deepEqual(current.roster.profiles, []);
});

test('save uses only the owning machine and detects a silently rejected edit', async () => {
  let stored = session('first');
  const a = connect(async () => stored);
  const b = connect(async () => session('second'));
  a.host.backend.sessionSave = async value => { stored = { ...value, profileRevision: 2, profileSavedBy: value.savedBy }; };
  await a.roster.save(() => [{ id: 'edited' }], 'phone:1');
  assert.deepEqual(a.roster.profiles, [{ id: 'edited' }]);
  assert.deepEqual(b.roster.profiles, [{ id: 'second' }]);
  a.host.backend.sessionSave = async () => { stored = session('desktop', 3); };
  await assert.rejects(a.roster.save(() => [], 'phone:2'), /changed/);
  assert.deepEqual(a.roster.profiles, [{ id: 'desktop' }]);
});

test('every connection fetches once, including a reconnect in the same render cycle', async () => {
  let kind = 'connecting', update, reads = 0;
  const host = {
    connection: {
      get: () => ({ status: { kind } }),
      subscribe(cb) { update = cb; return () => { update = null; }; },
    },
    backend: { sessionLoad: async () => session('agent-' + ++reads) },
  };
  const current = new Map();
  const stop = watchAgents(host, current, () => {});
  assert.equal(reads, 0);
  kind = 'connected';
  update();
  update();
  await Promise.resolve();
  const first = current.get(host);
  assert.deepEqual(first.profiles, [{ id: 'agent-1' }]);
  kind = 'resync';
  update();
  assert.deepEqual(first.profiles, []);
  assert.equal(current.size, 0);
  kind = 'connected';
  update();
  assert.deepEqual(current.get(host).profiles, []);
  await Promise.resolve();
  assert.deepEqual(current.get(host).profiles, [{ id: 'agent-2' }]);
  stop();
  assert.equal(current.size, 0);
  assert.equal(update, null);
});

test('switching New Agent sheets ignores late templates and errors from a still-connected Mac', async () => {
  const a = { active: true, host: { machine: { id: 'A' } } };
  const b = { active: true, host: { machine: { id: 'B' } } };
  for (const outcome of ['resolve', 'reject']) {
    const pending = Promise.withResolvers();
    const results = [];
    const open = owner => loadSheetTemplates(owner,
      id => id === 'A' ? pending.promise : Promise.resolve(['B']),
      rows => results.push(rows), error => results.push(error));
    const closeA = open(a);
    closeA();
    const closeB = open(b);
    await Promise.resolve();
    pending[outcome](['A']);
    await Promise.resolve();
    assert.deepEqual(results, [['B']]);
    closeB();
  }
});
