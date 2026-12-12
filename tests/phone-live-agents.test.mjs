import test from 'node:test';
import assert from 'node:assert/strict';
import { LiveAgents, loadSheetTemplates, cacheLayout, layoutOnly, watchAgents } from '../src/phone/liveAgents.ts';

const session = (id, profileRevision = 1) => ({
  version: 1, workspaces: [{ id: 'work' }], panes: [{ id: 'thread' }],
  profiles: id ? [{ id }] : [], profileRevision, profileSavedBy: 'desktop:1',
});
function connect(load) {
  let emit;
  const host = { machine: { id: 'local' }, backend: {
    sessionLoad: load,
    onSessionChanged: async cb => { emit = cb; return () => {}; },
  }};
  const roster = new LiveAgents(host, () => {});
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
