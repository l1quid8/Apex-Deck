import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { desktopActionLimits } from '../src/alfred/desktopActions.ts';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import { transform } from 'sucrase';
import { PersonalAssistantsCollection } from '../src/usePersonalAssistants.ts';
import { reviewAgain } from '../src/assistantConversation.ts';

async function load(path, deps = {}, createElement = () => null) {
  const source = await fs.readFile(new URL(path, import.meta.url), 'utf8');
  const { code } = transform(source, { transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'classic', production: true });
  const exports = {};
  new Function('require', 'exports', 'React', code)(name => deps[name] ?? {}, exports, { createElement, Fragment: React.Fragment });
  return exports;
}
const react = { createContext: () => ({}), useEffect: () => {}, useSyncExternalStore: (_, get) => get() };
const { overlay, inverse, rebase, DEFAULT_POLICY } = await load('../src/alfred/useAlfred.tsx', { react });
const { HomeStore, homeStore, ago, DONE_MS, STUCK_MS, POLL_MS } = await load('../src/alfred/home/homeData.ts', { react, '../useAlfred.tsx': {} });

const tick = () => new Promise(resolve => setImmediate(resolve));
const defer = () => { let resolve, reject; const promise = new Promise((a, b) => { resolve = a; reject = b; }); return { promise, resolve, reject }; };
const approval = (id = 'n1', request = 'req-1') => ({ id, threadId: 't1', threadTitle: 'Pricing', projectName: 'web', why: '', since: 1, from: 'thread', need: { kind: 'approval', request, participant: 'c', who: 'Coder', title: 'Publish', detail: '', risky: false } });
const question = (questions = [{ question: 'Which?', options: [] }]) => ({ id: 'q1', threadId: 't2', threadTitle: 'Pricing', projectName: 'web', why: '', since: 1, from: 'thread', need: { kind: 'question', request: 'req-2', participant: 'r', who: 'Reviewer', title: 'Which?', payload: { questions } } });
const own = { id: 'own', threadId: null, threadTitle: 'Max', projectName: '', why: '', since: 1, from: 'alfred', decisionId: 'd1', paramsHash: 'h1', title: 'Rename', detail: '' };
const home = (needs = [], at = 1) => ({ at, needs, finished: [], running: [], watches: [], actions: [] });
const words = said => ({ name: 'Max', machineName: 'This Mac', say: (text, extra) => said.push([text, extra?.problem ?? false]) });
const ids = store => store.get().home.needs.map(need => need.id);

test('a change still on its way is laid over the record, and its inverse puts back only what it replaced', () => {
  const record = { name: 'Max', quietHours: { start: '22:00', end: '07:00' }, profile: { model: 'a', access: 'ask' }, policy: { ...DEFAULT_POLICY, preferences: [{ id: 'p1', text: 'Emailing Sam', createdAt: 5 }] } };
  const change = { settings: { name: 'Ada', quietHours: null, policy: { preferences: ['Emailing Sam', 'Deploying'], attention: 'posted' } }, profile: { access: 'full' } };
  const next = overlay(record, change);
  assert.equal(next.name, 'Ada');
  assert.equal(next.quietHours, undefined);
  assert.deepEqual(next.profile, { model: 'a', access: 'full' });
  assert.equal(next.policy.attention, 'posted');
  assert.deepEqual(next.policy.preferences.map(p => [p.id, p.text]), [['p1', 'Emailing Sam'], ['new-1', 'Deploying']]);
  assert.deepEqual(next.policy.alwaysAsk, record.policy.alwaysAsk);
  assert.equal(record.name, 'Max');
  const undo = inverse(record, change);
  assert.deepEqual(undo, { settings: { name: 'Max', quietHours: { start: '22:00', end: '07:00' }, policy: { preferences: ['Emailing Sam'], attention: 'needed' } }, profile: { access: 'ask' } });
  const back = overlay(next, undo);
  assert.deepEqual([back.name, back.quietHours, back.profile, back.policy.attention, back.policy.preferences.map(p => p.text)], ['Max', record.quietHours, record.profile, 'needed', ['Emailing Sam']]);
});

test('undoing the first quiet hours and the first policy save restores none and the default', () => {
  const record = { name: 'Max', profile: null };
  assert.deepEqual(inverse(record, { settings: { quietHours: { start: '1', end: '2' }, policy: { alwaysAsk: [] } } }), { settings: { quietHours: null, policy: { alwaysAsk: ['send', 'delete'] } } });
});

/** Just enough React to drive the provider: each `view()` is one render, and hands back what it provides. */
async function provider() {
  const slots = [];
  let at = 0;
  const slot = make => { const i = at++; if (!(i in slots)) slots[i] = make(); return slots[i]; };
  const memo = (make, deps) => {
    const ref = slot(() => ({}));
    if (!ref.deps || deps.some((value,i) => !Object.is(value, ref.deps[i]))) {
      ref.value = make();
      ref.deps = deps;
    }
    return ref.value;
  };
  const hooks = {
    createContext: () => ({ Provider: 'provider' }),
    useRef: value => slot(() => ({ current: value })),
    useState: initial => { const s = slot(() => ({ value: initial })); return [s.value, next => { s.value = typeof next === 'function' ? next(s.value) : next; }]; },
    useCallback: (fn,deps) => memo(() => fn,deps),
    useMemo: memo,
    useLayoutEffect: effect => { effect(); },
    useEffect: () => {},
  };
  const { AlfredProvider } = await load('../src/alfred/useAlfred.tsx', { react: hooks }, (_, props, children) => ({ ...props, children }));
  const record = (patch = {}, id = 'a') => ({ id, hostId: 'mac', revision: 1, name: 'Max', profile: { access: 'ask' }, policy: { ...DEFAULT_POLICY, alwaysAsk: ['send'] }, ...patch });
  const server = { record: record(), sent: [], gate: null };
  const lane = { offline: false, assistant: server.record, configureWorkspace: async input => {
    await server.gate?.promise;
    if (input.expectedRevision !== server.record.revision) throw new Error('revision conflict');
    server.sent.push(input);
    server.record = { ...overlay(server.record, { settings: input.settings, profile: input.profile }), revision: server.record.revision + 1 };
    return server.record;
  } };
  const backend = { call: async () => server.record };
  const view = (current = lane) => { at = 0; return AlfredProvider({ lane: current, backend, machineName: 'This Mac' }).value; };
  const disable = children => { at = 0; return AlfredProvider({ disabled: true, children }); };
  const elsewhere = patch => { server.record = { ...server.record, ...patch, revision: server.record.revision + 1 }; };
  const asks = list => ({ settings: { policy: { alwaysAsk: list } } });
  return { server, lane, backend, view, disable, elsewhere, record, asks };
}

for (const arrived of [true, false]) test(`saving and undoing a list keeps another device's restriction (${arrived ? 'seen' : 'conflict'})`, async () => {
  const f = await provider();
  const screen = f.view();
  f.elsewhere({ policy: { ...f.server.record.policy, alwaysAsk: ['send', 'delete'] } });
  if (arrived) { f.lane.assistant = f.server.record; f.view(); }
  await screen.save(f.asks(['send', 'files']), 'ok');
  assert.deepEqual(f.server.record.policy.alwaysAsk, ['send', 'delete', 'files']);
  f.elsewhere({ policy: { ...f.server.record.policy, alwaysAsk: ['send', 'delete', 'files', 'apps'] } });
  f.view().toast.undo(); await tick();
  assert.deepEqual(f.server.record.policy.alwaysAsk, ['send', 'delete', 'apps']);
});

test('rapid saves stack, and a failed one is not brought back by the next', async () => {
  const f = await provider();
  const real = f.lane.configureWorkspace;
  f.lane.configureWorkspace = async () => { f.lane.configureWorkspace = real; throw new Error('disk'); };
  const first = f.view().save(f.asks(['send', 'files']), 'a');
  const second = f.view().save(f.asks(['send', 'files', 'apps']), 'b');
  assert.deepEqual(f.view().policy.alwaysAsk, ['send', 'files', 'apps']);
  assert.deepEqual([await first, await second], [false, true]);
  assert.deepEqual(f.server.record.policy.alwaysAsk, ['send', 'apps']);
});

test("an undo never loosens a setting another device has since changed", async () => {
  const f = await provider();
  await f.view().save({ profile: { access: 'full' } }, 'ok');
  f.elsewhere({ profile: { access: 'read' } });
  f.view().toast.undo(); await tick();
  assert.equal(f.server.record.profile.access, 'read');
});

test('a queued save is dropped when the machine goes offline or the assistant changes', async () => {
  for (const change of [f => { f.lane.offline = true; }, f => { f.lane.assistant = f.record({}, 'b'); }]) {
    const f = await provider();
    f.server.gate = defer();
    const first = f.view().save(f.asks(['send', 'files']), 'a');
    const second = f.view().save(f.asks(['send', 'files', 'apps']), 'b');
    await tick();
    change(f); f.view();
    f.server.gate.resolve();
    await first;
    assert.equal(await second, false);
    assert.equal(f.server.sent.length, 1);
    if (f.lane.assistant.id === 'b') assert.deepEqual(f.view().policy.alwaysAsk, ['send']);
  }
});

for (const hostId of ['mac', 'vps']) test(`disabling Alfred preserves chat and drops pending settings before returning to ${hostId}`, async () => {
  const f = await provider(), gate = defer(), chat = {};
  const screen = f.view();
  const busy = screen.run(() => gate.promise, '');
  await tick();
  const pending = screen.save(f.asks(['send', 'files']), 'old');
  assert.deepEqual(f.view().policy.alwaysAsk, ['send', 'files']);
  const disabled = f.disable(chat);
  assert.equal(disabled.value, null);
  assert.equal(disabled.children, chat);
  f.lane.assistant = f.server.record = f.record({ hostId });
  f.view();
  const next = f.view();
  assert.deepEqual(next.policy.alwaysAsk, ['send']);
  assert.equal(!!next.toast?.problem,hostId === 'mac');
  let staleRuns = 0;
  assert.equal(await screen.run(async () => { staleRuns++; }, 'old'), false);
  assert.equal(staleRuns, 0);
  gate.resolve();
  await busy;
  assert.equal(await pending, false);
  assert.equal(f.server.sent.length, 0);
  assert.equal(await next.save(f.asks(['send', 'apps']), 'new'), true);
  assert.equal(f.server.sent.length, 1);
  assert.deepEqual(f.server.record.policy.alwaysAsk, ['send', 'apps']);
  f.view().dismiss();
});

test('losing a receipt for an in-flight setting asks for a check without reapplying or offering an old Undo', async () => {
  const f = await provider();
  await f.view().save(f.asks(['send','files']), 'first');
  const undo = f.view().toast.undo;
  f.server.gate = defer();
  const write = f.view().save(f.asks(['send','files','apps']), 'second');
  await tick();
  f.disable();
  f.server.gate.resolve();
  assert.equal(await write,true);
  f.lane.assistant = f.server.record;
  f.view();
  const returned = f.view();
  assert.equal(returned.toast?.problem,true);
  assert.equal(returned.toast.undo,undefined);
  assert.deepEqual(returned.policy.alwaysAsk,['send','files','apps']);
  undo();
  await tick();
  assert.equal(f.server.sent.length,2);
  returned.dismiss();
});

test('a refreshed lane for the same owner accepts an immediate change and an idle reload gives no alert', async () => {
  const f = await provider();
  f.view({...f.lane,offline:true});
  const live = f.view({...f.lane,offline:false});
  assert.equal(await live.save(f.asks(['send','files']), 'updated'), true);
  assert.equal(f.server.sent.length, 1);
  f.view({...f.lane,assistant:undefined});
  f.lane.assistant = f.server.record;
  f.view();
  const returned = f.view();
  assert.equal(returned.toast,null);
  assert.deepEqual(returned.policy.alwaysAsk, ['send','files']);
});

test('settings recovery rejects the same assistant ID on another host', async () => {
  const f = await provider();
  f.elsewhere({});
  f.backend.call = async () => ({ ...f.server.record, hostId: 'other' });
  assert.equal(await f.view().save(f.asks(['send','files']), 'changed'), false);
  assert.equal(f.server.sent.length, 0);
  assert.equal(f.view().record.hostId, 'mac');
  f.view().dismiss();
});

test("an old assistant's Undo does nothing after switching", async () => {
  const f = await provider();
  await f.view().save(f.asks(['send', 'files']), 'ok');
  const { toast } = f.view();
  f.lane.assistant = f.record({}, 'b'); f.view();
  toast.undo(); await tick();
  assert.equal(f.server.sent.length, 1);
});

test('a device that is out of date changes only the field it touched', () => {
  const policy = { ...DEFAULT_POLICY };
  const base = { budget: { unknownCostOk: false }, privacy: { localOnly: false, allowedEndpoints: ['a.example', 'b.example'] }, policy };
  const now = { budget: { dailyLimitMicros: 5_000_000, unknownCostOk: false }, privacy: { localOnly: true, allowedEndpoints: ['a.example', 'b.example', 'c.example'] }, policy: { ...policy, brief: { on: false, at: '08:00' } } };
  const settings = change => rebase({ settings: change }, base, now).settings;
  assert.deepEqual(settings({ budget: { unknownCostOk: true } }), { budget: { dailyLimitMicros: 5_000_000, unknownCostOk: true } }, 'the limit set on the other device stays');
  assert.deepEqual(settings({ privacy: { localOnly: false, allowedEndpoints: ['a.example'] } }), { privacy: { localOnly: true, allowedEndpoints: ['a.example', 'c.example'] } }, 'Local only stays on');
  assert.deepEqual(settings({ policy: { brief: { on: true, at: '09:00' } } }), { policy: { brief: { on: false, at: '09:00' } } });
  // Taking a limit away is a change too.
  assert.equal(rebase({ settings: { budget: { unknownCostOk: false } } }, now, { ...now, budget: { dailyLimitMicros: 5_000_000, unknownCostOk: true } }).settings.budget.dailyLimitMicros, undefined);
});

test('undoing one field leaves the other as another device set it', () => {
  const change = { settings: { budget: { dailyLimitMicros: 1_000_000, unknownCostOk: false } } };
  const before = { budget: { dailyLimitMicros: 9_000_000, unknownCostOk: false } }, after = overlay(before, change), undo = inverse(before, change);
  assert.deepEqual(rebase(undo, after, { budget: { dailyLimitMicros: 1_000_000, unknownCostOk: true } }, true).settings, { budget: { dailyLimitMicros: 9_000_000, unknownCostOk: true } });
  assert.deepEqual(rebase(undo, after, { budget: { dailyLimitMicros: 2_000_000, unknownCostOk: true } }, true).settings, {}, 'the limit was changed again, so nothing is put back');
});

test('ago says how long in plain words', () => {
  const now = new Date(2026, 11, 24, 15, 0).getTime(), min = 60_000;
  assert.equal(ago(now - 20_000, now), 'just now');
  assert.equal(ago(now + 5 * min, now), 'just now');
  assert.equal(ago(now - 6 * min, now), '6 min ago');
  assert.equal(ago(now - 125 * min, now), '2 hr ago');
  assert.equal(ago(new Date(2026, 11, 23, 9, 0).getTime(), now), 'yesterday');
  assert.equal(ago(new Date(2026, 11, 20, 9, 0).getTime(), now), 'Dec 20');
  assert.equal(ago(new Date(2025, 11, 20, 9, 0).getTime(), now), 'Dec 20, 2025');
});

test('one call at a time; a change asks again afterwards', async () => {
  const calls = [];
  const store = new HomeStore({ home: () => { const d = defer(); calls.push(d); return d.promise; } });
  assert.equal(store.get().loading, true);
  store.look('1'); store.look('1'); await tick();
  assert.equal(calls.length, 1);
  calls[0].resolve(home([approval()])); await tick();
  assert.equal(calls.length, 1, 'a second screen mounting does not ask twice');
  store.look('2'); await tick(); store.look('3'); await tick();
  assert.equal(calls.length, 2);
  calls[1].resolve(home()); await tick();
  assert.equal(calls.length, 3);
  calls[2].resolve(home([own])); await tick();
  assert.deepEqual(ids(store), ['own']);
  assert.equal(store.get().loading, false);
});

test('a call that hangs is given up on, and its late answer never replaces a newer one', async t => {
  t.mock.timers.enable({ apis: ['Date'] });
  const calls = [];
  const store = new HomeStore({ home: () => { const d = defer(); calls.push(d); return d.promise; } });
  void store.refresh(); await tick();
  t.mock.timers.tick(STUCK_MS);
  void store.refresh(); await tick();
  assert.equal(calls.length, 2);
  calls[1].resolve(home([own], 2)); await tick();
  calls[0].resolve(home([approval()], 1)); await tick();
  assert.deepEqual(ids(store), ['own']);
});

test('the last good data stays through a failure and while offline', async () => {
  let fail = false, calls = 0;
  const lane = { offline: false, home: async () => { calls++; if (fail) throw new Error('The disk is full.'); return home([own]); } };
  const store = new HomeStore(lane);
  await store.refresh();
  fail = true; await store.refresh();
  assert.equal(store.get().error, 'The disk is full.');
  assert.deepEqual(ids(store), ['own']);
  store.lane = { ...lane, offline: true }; await store.refresh();
  assert.equal(calls, 2);
  assert.deepEqual(ids(store), ['own']);
});

test('it looks again every few seconds only while a screen is up', async t => {
  t.mock.timers.enable({ apis: ['setInterval'] });
  let calls = 0;
  const store = new HomeStore({ home: async () => { calls++; return home(); } });
  const off = store.subscribe(() => {});
  t.mock.timers.tick(POLL_MS); await tick();
  assert.equal(calls, 1);
  off();
  t.mock.timers.tick(POLL_MS * 3); await tick();
  assert.equal(calls, 1);
});

test('one shared store per assistant, always on the newest route', () => {
  const first = { draftKey: 'shared' }, second = { draftKey: 'shared' };
  const store = homeStore(first);
  assert.equal(homeStore(second), store);
  assert.equal(store.lane, second);
  assert.notEqual(homeStore({ draftKey: 'other' }), store);
});

test('an answered need keeps its card until the machine agrees, then a few seconds more', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  let listed = [approval(), own];
  const sending = defer(), sent = [], said = [];
  const store = new HomeStore({ home: async () => home(listed), answerNeed: (need, answer) => { sent.push([need.id, answer]); return sending.promise; } });
  await store.refresh();
  const work = store.answer(approval(), { approve: true }, words(said));
  void store.answer(approval(), { approve: false }, words(said));
  assert.deepEqual(sent, [['n1', { approve: true }]], 'a second tap sends nothing');
  assert.deepEqual([...store.get().sending], ['n1']);
  listed = [own]; await store.refresh();
  assert.deepEqual(ids(store), ['n1', 'own'], 'the card stays while the answer is on its way');
  sending.resolve(); await work; await tick();
  assert.equal(store.get().done.get('n1').text, 'Approval sent.');
  assert.equal(store.get().sending.size, 0);
  t.mock.timers.tick(DONE_MS - 1);
  assert.deepEqual(ids(store), ['n1', 'own']);
  t.mock.timers.tick(1);
  assert.deepEqual(ids(store), ['own']);
  assert.equal(store.get().done.size, 0);
  assert.deepEqual(said, []);
});

test('the done line stays while the machine still lists the need, but never covers a new ask', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  let listed = [own];
  const store = new HomeStore({ home: async () => home(listed), answerNeed: async () => {} });
  await store.refresh();
  await store.answer(own, { approve: false }, words([])); await tick();
  t.mock.timers.tick(DONE_MS * 3);
  assert.equal(store.get().done.get('own').text, "Decline sent.");
  listed = [{ ...own, decisionId: 'd2' }]; await store.refresh();
  assert.equal(store.get().done.size, 0);
  assert.deepEqual(ids(store), ['own']);
});

test('a refused or offline answer says so and leaves the card to answer again', async () => {
  const said = [];
  const lane = { offline: false, home: async () => home([approval()]), answerNeed: async () => { throw new Error('That request is no longer waiting.'); } };
  const store = new HomeStore(lane);
  await store.refresh();
  await store.answer(approval(), { approve: true }, words(said));
  store.lane = { ...lane, offline: true };
  await store.answer(approval(), { approve: true }, words(said));
  assert.deepEqual(said, [['Your answer was not sent. That request is no longer waiting.', true], ['This Mac is offline. Nothing was sent.', true]]);
  assert.equal(store.get().done.size, 0);
  assert.equal(store.get().sending.size, 0);
});

test('a typed answer and a skipped question are described as they were', async () => {
  const store = new HomeStore({ answerNeed: async () => {} });
  await store.answer(question(), { text: 'The new page' }, words([]));
  await store.answer({ ...question(), id: 'q2' }, { approve: false }, words([]));
  assert.equal(store.get().done.get('q1').text, 'You told Reviewer: “The new page”');
  assert.equal(store.get().done.get('q2').text, 'Skipped. Reviewer was told you passed.');
});

async function lane(supported = true) {
  const calls = [], record = { id: 'a', hostId: 'mac', revision: 1, name: 'Max', timezone: 'UTC', profile: null, allowedFolders: [], messages: [], tasks: [] };
  const route = {
    supports: name => supported && name === 'alfred_home_v1',
    host: { connection: { get: () => ({ status: { kind: 'connected', hostId: 'mac' } }) } },
    call: async (cmd, args) => { if (cmd === 'personal_list') return [record]; calls.push([cmd, args]); return { assistant: record }; },
    roomDecide: async (...args) => { calls.push(['roomDecide', ...args]); },
    roomAnswer: async (...args) => { calls.push(['roomAnswer', ...args]); },
  };
  const offline = new Set();
  const collection = new PersonalAssistantsCollection({ hosts: [{ id: 'local', name: 'Mac', remote: false }], hostBackend: () => route, offlineHost: id => offline.has(id), storage: { getItem: () => null, setItem() {} } });
  await collection.refresh();
  return { calls, offline, lane: collection.lane({ hostId: 'mac', assistantId: 'a' }) };
}

test('each answer goes where the thread or the assistant takes it', async () => {
  const f = await lane();
  await f.lane.answerNeed(approval(), { approve: false });
  await f.lane.answerNeed(question(), { text: 'Keep them' });
  await f.lane.answerNeed(question(), { approve: false });
  await f.lane.answerNeed(own, { approve: true });
  assert.deepEqual(f.calls.slice(0, 3), [['roomDecide', 't1', 'req-1', false], ['roomAnswer', 't2', 'req-2', [['Keep them']]], ['roomAnswer', 't2', 'req-2', null]]);
  const [cmd, args] = f.calls[3];
  assert.equal(cmd, 'personal_decide');
  assert.deepEqual([args.assistantId, args.decisionId, args.paramsHash, args.approve], ['a', 'd1', 'h1', true]);
});

test('answers that cannot be given from home are refused without sending anything', async () => {
  const f = await lane();
  const two = question([{ question: 'One?' }, { question: 'Two?' }]);
  for (const [need, answer] of [[two, { text: 'yes' }], [question(), { approve: true }], [approval(), { text: 'instead' }], [{ ...approval(), threadId: null }, { approve: true }]])
    await assert.rejects(f.lane.answerNeed(need, answer), /Open the thread to answer this one/);
  await assert.rejects(f.lane.answerNeed(own, { text: 'x' }), /yes or no/);
  f.offline.add('local');
  await assert.rejects(f.lane.answerNeed(approval(), { approve: true }), /offline/);
  assert.deepEqual(f.calls, []);
});

test('an older service offers no answering from home', async () => {
  assert.equal((await lane(false)).lane.answerNeed, undefined);
});

test('a reopened thread with different approval details never inherits the completed card', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  let listed = [approval()];
  const store = new HomeStore({ home: async () => home(listed), answerNeed: async () => {} });
  await store.refresh();
  await store.answer(approval(), { approve: true }, words([]));
  listed = [];
  await store.refresh();
  const next = approval();
  next.need.detail = 'A different action';
  listed = [next];
  await store.refresh();
  assert.equal(store.get().done.size, 0);
  assert.deepEqual(store.get().home.needs, [next]);
});

test('desktop watches show the route restriction and preserve the watch state and native local controls', async () => {
  let lane = { actionLimits: desktopActionLimits('remote', true) };
  const context = { useAlfred: () => ({ lane, record: {}, name: 'Alex', machineName: 'Remote' }) };
  const kit = await load('../src/alfred/kit.tsx', { './useAlfred.tsx': context }, React.createElement);
  const data = { ...home(), watches: [{ id: 'watch', title: 'Daily report', repeats: true, on: true }] };
  const { HomePageDesktop } = await load('../src/alfred/home/Pages.tsx', {
    react: React, '../useAlfred.tsx': context, '../kit.tsx': kit,
    './homeData.ts': { useAlfredHome: () => ({ home: data }) },
    '../parts/Toast.tsx': () => null,
  }, React.createElement);
  const render = () => renderToStaticMarkup(React.createElement(HomePageDesktop, { page: 'watches' }));
  const html = render();
  assert.match(html, /desktop app.*remote host/);
  assert.doesNotMatch(html, /Update Deck/);
  assert.match(html, /<input[^>]*role="switch"[^>]*disabled[^>]*checked/);
  assert.match(html, /<button[^>]*disabled[^>]*>Cancel</);
  lane = { setWatch() {}, cancelSchedule() {} };
  assert.doesNotMatch(render(), /desktop app|Update Deck|disabled/);
});

test('the newest brief counts project questions, shows machine waits and names every wait once', async () => {
  const data = home();
  const lane = { hostName: 'Studio' };
  const kit = await load('../src/alfred/kit.tsx', { './useAlfred.tsx': { useAlfred: () => ({}) } }, React.createElement);
  const { Brief } = await load('../src/alfred/home/Home.tsx', {
    react: React,
    '../../phone/icons': { Check: () => null, ChevronRight: () => null, X: () => null },
    '../../assistantConversation.ts': { reviewAgain },
    '../kit.tsx': kit,
    '../useAlfred.tsx': { useAlfred: () => ({ lane }) },
    './homeData.ts': { ago: () => 'now', useAlfredHome: () => ({ home: data }) },
  }, React.createElement);
  const message = { id: 'brief', card: { kind: 'brief' }, text: 'Old counts' };
  const render = () => renderToStaticMarkup(React.createElement(Brief, { message }));
  const rows = html => [...html.matchAll(/<(button|div)[^>]*al-work-row[^>]*>.*?<span>(.*?)<\/span>/g)].map(([, tag, title]) => [tag, title]);
  assert.match(render(), /Nothing needs you right now/);
  assert.doesNotMatch(render(), /Old counts|al-work-row|Needs you|Finished|Running now/);
  data.activity = { needsYou: 1, text: '1 project question to answer. 1 task waiting for a Mac to wake.' };
  assert.match(render(), /One thing needs you/);
  assert.ok(render().includes(data.activity.text));

  // A job that already has its own request in the list is counted and named once.
  data.jobs = [{ id: 'local', thread: 't9', title: 'Local job', needsYou: true, status: 'Needs your answer' }];
  assert.match(render(), /Two things need you/);
  assert.deepEqual(rows(render()), [['button', 'Local job']]);
  data.jobs[0].listedInNeeds = true;
  assert.match(render(), /One thing needs you/);
  assert.deepEqual(rows(render()), []);

  // A thread opens. Alfred's own question, and a job with no thread yet, have nowhere to go.
  data.needs = [approval(), question(), own, { ...approval('w1'), from: 'waiting', need: undefined, why: 'Open the thread to see what needs your attention.' }];
  data.jobs = [{ id: 'new', thread: null, title: 'Not started', needsYou: true, status: 'Proposed' }, { id: 'busy', thread: 't3', title: 'Busy job', needsYou: false, status: 'Running' }];
  assert.match(render(), /6 things need you/);
  assert.deepEqual(rows(render()), [['button', 'Publish'], ['button', 'Which?'], ['div', 'Rename'], ['button', 'Pricing'], ['div', 'Not started']]);
  assert.match(render(), /Rename.*What needs approval\?/);
  assert.doesNotMatch(render(), /Approve|Decline|<form|<textarea|Delegated tasks/);
  lane.canAnswerWork = false;
  assert.match(render(), /Rename.*Update Apex Deck on Studio to answer here/);

  Object.assign(data, { needs: [], jobs: [], activity: { needsYou: 0, text: '1 task waiting for a Mac to wake.' } });
  assert.match(render(), /Nothing needs you right now.*Mac to wake/);
});
