import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';
import { transform } from 'sucrase';
import { copyIntent, copyTarget } from '../src/alfred/copyChoice.ts';
import { chatWork, needsFreshTurn } from '../src/alfred/chatWork.ts';
import { draftTurn, editDraft, draftProblem } from '../src/alfred/draftTurn.ts';

const source = new URL('../src/alfred/useMachineCopy.ts', import.meta.url);
const load = createRequire(source);
const { code } = transform(await readFile(source, 'utf8'), { transforms: ['typescript', 'imports'] });
const install = new Function('require', 'exports', 'document', code);
const file = (text = 'synthetic invoice') => new File([text], 'local.txt');

function record() {
  return {
    hostId: 'vps', id: 'alfred', revision: 7, messages: [],
    machines: [{ hostId: 'mac', service: { availability: 'asleep' } }],
    tasks: [{
      id: 'read', fromEvent: 'request', status: 'waiting', createdAt: 20, updatedAt: 25,
      wait: { kind: 'machine', hostId: 'mac' },
      operation: { tool: 'machine.read', argv: ['invoice.txt'], host: 'mac' },
      decision: { status: 'approved', paramsHash: 'approved-read' },
    }],
  };
}

function fixture() {
  const calls = [];
  const lane = { name: 'Alfred', hostName: 'Home VPS', assistant: record(), copyMachineFile: async (...args) => { calls.push(args); } };
  const document = new EventTarget();
  const inputs = new Set();
  document.body = { append: input => inputs.add(input) };
  document.createElement = tag => {
    assert.equal(tag, 'input');
    return {
      click() { assert.ok(inputs.has(this)); assert.equal(this.type, 'file'); },
      remove() { inputs.delete(this); },
      select(file) { this.files = file ? [file] : []; return this.onchange(); },
    };
  };
  const hide = hidden => { document.hidden = hidden; document.dispatchEvent(new Event('visibilitychange')); };
  const slots = [];
  let cursor, dirty, unmounted = false;
  const react = {
    useRef(value) { return slots[cursor++] ??= { current: value }; },
    useState(value) {
      const slot = slots[cursor++] ??= { value };
      return [slot.value, next => {
        assert.ok(!unmounted, 'no updates from a stale file read after unmount');
        if (!Object.is(slot.value, next)) { slot.value = next; dirty = true; }
      }];
    },
    useLayoutEffect(run, deps) {
      const slot = slots[cursor++] ??= {};
      if (slot.deps && deps.every((value, i) => Object.is(value, slot.deps[i]))) return;
      slot.cleanup?.();
      slot.deps = deps;
      slot.cleanup = run();
    },
  };
  const hooks = {};
  install(name => name === 'react' ? react : load(name), hooks, document);
  function view(active = true, from = 0) {
    let state;
    for (let pass = 0; pass < 4; pass++) {
      cursor = 0;
      dirty = false;
      state = hooks.useMachineCopy(lane, from, active);
      if (!dirty) return state;
    }
    assert.fail('copy preview did not settle');
  }
  function unmount() { unmounted = true; for (const slot of slots) slot.cleanup?.(); }
  async function choose(request = 'use a copy') {
    const action = view().submit(request);
    assert.ok(action, 'the chooser consumes this message locally');
    await action;
    assert.equal(inputs.size, 1);
    return [...inputs][0];
  }
  async function preview(selected = file()) { await (await choose()).select(selected); return view().preview; }
  return { choose, preview, calls, lane, view, unmount, inputs, hide, get mounted() { return !unmounted; } };
}

test('copy requests use exact phrases and stay out of normal chat routing', () => {
  for (const [text, kind] of [[' Use a copy! ', 'choose'], ['choose a copy', 'choose'], ['Use this copy.', 'use'], ['discard this copy', 'discard']]) {
    assert.equal(copyIntent(text), kind);
    assert.equal(needsFreshTurn(record(), text), true);
    assert.equal(chatWork(record(), text).kind, 'clarify');
  }
  for (const text of ['yes', 'use this copy later', 'please use this copy', '“use this copy”', 'use this copy?'])
    assert.equal(copyIntent(text), undefined);
});

test('one visible approved read or search on a linked machine is required', () => {
  const valid = record();
  assert.equal(copyTarget(valid).label, '"invoice.txt"');
  valid.tasks[0].operation.tool = 'machine.search';
  assert.equal(copyTarget(valid).label, 'the search for "invoice.txt"');
  assert.equal(copyTarget(valid, 20), undefined);
  for (const change of [
    r => r.privacy = { localOnly: true }, r => r.archivedAt = 5, r => r.paused = true,
    r => r.conversationFrom = 20, r => r.machines[0].service = undefined, r => r.machines[0].hostId = 'elsewhere',
    r => r.tasks.push({ ...r.tasks[0], id: 'other' }), r => r.tasks[0].deletedAt = 26,
    r => r.tasks[0].decision.status = 'pending', r => r.tasks[0].status = 'done',
    r => r.tasks[0].operation.tool = 'other', r => r.tasks[0].wait.hostId = 'another',
  ]) {
    const r = record();
    change(r);
    assert.equal(copyTarget(r), undefined, String(change));
  }
});

test('choosing shows a private preview for the named recipient and only explicit use sends exact text once', async () => {
  const f = fixture();
  const text = '<b>Synthetic</b>\r\nLine two\t  ';
  assert.throws(() => f.view().submit('use this copy'), /choose/i);
  assert.throws(() => f.view().submit('choose a copy', false), /without attachments/);
  assert.equal(f.inputs.size, 0);
  const before = structuredClone(f.lane.assistant);
  const input = await f.choose('Choose a copy.');
  await input.select(file(text));
  assert.equal(f.inputs.size, 0);
  const { preview } = f.view();
  assert.equal(preview.request, 'Choose a copy.');
  for (const part of ['invoice.txt', 'Alfred', 'Home VPS', 'model', text, 'use this copy', 'discard this copy'])
    assert.ok(preview.reply.includes(part), part);
  assert.ok(!preview.reply.includes('local.txt'));
  assert.deepEqual(f.lane.assistant, before);
  assert.ok(!draftTurn(f.lane, false, preview.revision).key.includes('Synthetic'));
  for (const reply of ['yes', 'yes to both', 'approve']) assert.throws(() => f.view().submit(reply), /use this copy/);
  assert.throws(() => f.view().submit('use this copy', false), /without attachments/);
  assert.deepEqual(f.calls, []);
  await f.view().submit('USE THIS COPY!');
  assert.deepEqual(f.calls, [['read', 7, text]]);
  assert.equal(f.view().preview, undefined);
  assert.throws(() => f.view().submit('use this copy'));
  assert.equal(f.calls.length, 1);
});

test('declining or changing topic forgets the local text and only unrelated chat falls through', async () => {
  const f = fixture();
  for (const words of ['no', 'No thanks!', 'No, thanks.', 'no thank you', 'decline', 'discard', 'discard this copy', 'cancel', 'Tell me a story']) {
    await f.preview();
    const result = f.view().submit(words);
    assert.equal(result === undefined, words === 'Tell me a story');
    await result;
    assert.equal(f.view().preview, undefined);
    assert.throws(() => f.view().submit('use this copy'));
  }
  assert.deepEqual(f.calls, []);
});

test('replacing the file invalidates an in-progress confirmation even for the same task', async () => {
  const f = fixture();
  const text = 'use this copy';
  const first = await f.preview();
  const turn = draftTurn(f.lane, false, first.revision);
  const edit = editDraft(null, turn, '', text, 0, 1);
  assert.equal(draftProblem(edit, turn, text, 1, text), undefined);
  const second = await f.preview();
  assert.equal(second.reply, first.reply);
  assert.notEqual(second.revision, first.revision);
  assert.match(draftProblem(edit, draftTurn(f.lane, false, second.revision), text, 1, text), /retype/);
  assert.deepEqual(f.calls, []);
});

test('a hidden, covered, offline, cleared or changed request cannot reuse a previous preview', async () => {
  for (const change of [
    f => { f.hide(true); f.hide(false); }, f => f.view(false), f => f.view(true, 20),
    f => f.lane.offline = true, f => f.lane.copyMachineFile = undefined,
    f => f.lane.assistant.hostId = 'new-owner', f => f.lane.assistant.id = 'new-assistant',
    f => f.lane.assistant.ownerTransfer = { attempt: 'transfer' }, f => f.lane.assistant.revision++,
    f => f.lane.assistant.tasks[0].decision.paramsHash = 'new-read',
    f => f.lane.assistant.tasks[0].id = 'new-task', f => f.lane.assistant.tasks[0].fromEvent = 'new-event',
  ]) {
    const f = fixture();
    assert.ok(await f.preview());
    change(f);
    assert.equal(f.view().preview, undefined, String(change));
    assert.throws(() => f.view().submit('use this copy'));
    assert.deepEqual(f.calls, []);
  }
});

test('cancelling the picker and rejected input leave no shareable copy', async () => {
  const f = fixture();
  (await f.choose()).oncancel();
  assert.equal(f.inputs.size, 0);
  assert.equal(f.view().preview, undefined);
  for (const invalid of [file('☃'.repeat(1334)), file('abc\0'), file(' '), new File(['secret'], '.hidden.txt'), new File(['pdf'], 'report.pdf')]) {
    assert.equal(await f.preview(invalid), undefined);
    assert.match(f.view().problem, /plain text/i);
    assert.throws(() => f.view().submit('use this copy'));
  }
  assert.ok(await f.preview(file('x'.repeat(4000))));
  assert.equal(f.view().problem, '');
  assert.deepEqual(f.calls, []);
});

test('a slow file read cannot replace a newer preview or survive dismissal, scope change, hiding or unmount', async () => {
  for (const change of [
    f => f.view().submit('discard this copy'), f => { f.lane.assistant.revision++; f.view(); },
    f => f.hide(true), f => f.unmount(), f => f.preview(file('newer')),
    f => f.view().submit('Tell me a story'),
  ]) {
    const f = fixture();
    const { promise, resolve } = Promise.withResolvers();
    const slow = file();
    slow.arrayBuffer = () => promise;
    const reading = (await f.choose()).select(slow);
    const replacement = await change(f);
    resolve(await file('old').arrayBuffer());
    await reading;
    if (f.mounted) {
      assert.equal(f.view().preview, replacement);
      assert.equal(f.view().problem, '');
    }
    assert.deepEqual(f.calls, []);
  }
});

test('teardown closes an open picker before its late callback', async () => {
  const f = fixture();
  const input = await f.choose();
  f.unmount();
  assert.equal(f.inputs.size, 0);
  await input.select(file('too late'));
  assert.deepEqual(f.calls, []);
});

test('a submit callback captured before dismissal cannot share an old preview', async () => {
  for (const change of [f => f.view().submit('discard this copy'), f => f.preview(), f => f.hide(true), f => f.unmount()]) {
    const f = fixture();
    await f.preview();
    const { submit } = f.view();
    await change(f);
    await assert.rejects(async () => submit('use this copy'));
    assert.deepEqual(f.calls, []);
  }
});
