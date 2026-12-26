import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import { transform } from 'sucrase';

const source = await fs.readFile(new URL('../src/alfred/home/homeData.ts', import.meta.url), 'utf8');
const { code } = transform(source, { transforms: ['typescript', 'imports'], production: true });
const exports = {};
new Function('require', 'exports', code)(() => ({}), exports);
const { HomeStore, homeStore } = exports;

const tick = () => new Promise(resolve => setImmediate(resolve));
const need = { id: 'own', from: 'alfred', threadId: null, decisionId: 'd1', paramsHash: 'h1' };
const home = (needs = []) => ({ at: 1, needs, finished: [], running: [], watches: [], actions: [] });
const words = { name: 'Max', machineName: 'This Mac', say() {} };

test('one owner never shows another owner’s data or answers, even offline', async () => {
  const a = homeStore({ draftKey: 'owner-a', home: async () => home([need]), answerNeed: async () => {} });
  await a.refresh();
  await a.answer(need, { approve: true }, words);
  await tick();
  const b = homeStore({ draftKey: 'owner-b', offline: true });
  await b.refresh();
  assert.equal(b.get().home, null);
  assert.equal(b.get().done.size, 0);
  assert.equal(b.get().sending.size, 0);
});

test('the same assistant id on two machines is two owners', () => {
  const on = hostId => homeStore({ assistant: { id: 'same', hostId } });
  assert.notEqual(on('mac'), on('vps'));
  assert.equal(on('mac'), on('mac'));
});

test('a read finishing for one owner does not reach another', async () => {
  let finish;
  const a = homeStore({ draftKey: 'slow-a', home: () => new Promise(resolve => { finish = resolve; }) });
  const b = homeStore({ draftKey: 'slow-b', home: async () => home() });
  const reading = a.refresh();
  await b.refresh();
  finish(home([need]));
  await reading;
  assert.deepEqual(b.get().home.needs, []);
});

test('a failed answer can be retried, even if reporting the failure throws', async () => {
  let calls = 0;
  const store = new HomeStore({ home: async () => home([need]), answerNeed: async () => { if (++calls === 1) throw new Error('Lost.'); } });
  await store.refresh();
  await assert.rejects(store.answer(need, { approve: true }, { ...words, say() { throw new Error('closed'); } }), /closed/);
  await store.answer(need, { approve: true }, words);
  await tick();
  assert.equal(calls, 2);
  assert.equal(store.get().done.has('own'), true);
  assert.equal(store.get().sending.size, 0);
});

test('status-only waits cannot be answered, and a handoff reports submission without claiming execution', async () => {
  const sent = [], problems = [];
  const store = new HomeStore({ answerNeed: async (_, answer) => sent.push(answer) });
  await store.answer({ id: 'private', from: 'waiting', threadId: 'thread' }, { approve: true }, { ...words, say: text => problems.push(text) });
  assert.deepEqual(sent, []);
  assert.deepEqual(problems, ['Open the thread to answer this one.']);
  await store.answer({ ...need, decisionKind: 'handOff' }, { approve: true }, words);
  assert.deepEqual(sent, [{ approve: true }]);
  assert.equal(store.get().done.get('own').text, 'Sent your update: I did it.');
});
