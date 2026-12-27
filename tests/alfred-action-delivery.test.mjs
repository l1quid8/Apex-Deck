import assert from 'node:assert/strict';
import { createRequire, register } from 'node:module';
import test, { mock } from 'node:test';
import { retryMessageText } from '../src/apexAgentMessageControls.ts';

const React = createRequire(import.meta.url)('react');
let current;
mock.method(React, 'useState', initial => {
  const { values } = current;
  const index = current.cursor++;
  if (!(index in values)) values[index] = typeof initial === 'function' ? initial() : initial;
  return [values[index], next => { values[index] = typeof next === 'function' ? next(values[index]) : next; }];
});
mock.method(React, 'useEffect', effect => { current.effects.push(effect); });
mock.method(React, 'useLayoutEffect', () => {});
mock.method(React, 'useRef', value => ({current: value}));
mock.method(React, 'useMemo', get => get());
mock.method(React, 'useCallback', fn => fn);
mock.method(React, 'useSyncExternalStore', (_, get) => get());
register(new URL('./helpers/tsx-loader.mjs', import.meta.url), {parentURL: import.meta.url});
const { ApexAgentAll } = await import('../src/ApexAgentAll.tsx');
const { PendingMessages } = await import('../src/alfred/PendingMessages.tsx');
const { assistantComposerDraftFor, setAssistantComposerField } = await import('../src/assistantComposerDrafts.ts');
const { alfredTextDraftFor } = await import('../src/phone/alfredTextDraft.ts');
const { HandoffTaskQuestion, PausedQuestion } = await import('../src/AssistantHandoff.tsx');
const { PersonalAssistantsCollection } = await import('../src/usePersonalAssistants.ts');
const { hostConnectionStore } = await import('../src/hostConnections.ts');
globalThis.window = {};

function mount(component, props) {
  const state = {values: [], effects: []};
  return {
    render() {
      current = state;
      state.cursor = 0;
      state.effects = [];
      return component(props);
    },
    runEffects() { state.effects.forEach(fn => fn()); },
  };
}

function find(node, match) {
  if (!React.isValidElement(node)) return;
  if (match(node)) return node;
  for (const child of React.Children.toArray(node.props.children)) {
    const found = find(child, match);
    if (found) return found;
  }
}

const ref = {hostId:'vps', assistantId:'alfred'};
async function fixture(checked = true, device = 'mac') {
  const calls = [], saved = new Map();
  const storage = {
    getItem: key => saved.get(key) ?? null,
    setItem: (key, value) => saved.set(key, value),
    removeItem: key => saved.delete(key),
  };
  const connection = hostConnectionStore('paired', 'Server');
  const connect = () => connection.setStatus({kind:'connected', hostId:ref.hostId});
  connect();
  const assistant = {hostId:ref.hostId, id:ref.assistantId, name:'Alfred', revision:1, counters:{event:3},
    tasks:[], events:[], messages:[{id:'m1',role:'assistant',kind:'chat',at:1,text:'Original answer'}]};
  const backend = {
    host:{connection}, supports: capability => checked && capability === 'alfred_delivery_v1',
    async call(cmd, args) {
      if (cmd === 'personal_list') return [assistant];
      calls.push([cmd, args]);
      return {assistant, eventId:'pe-4'};
    },
  };
  const collection = new PersonalAssistantsCollection({
    device, deviceStorage: storage, hosts:[{id:'paired', name:'Server', remote:true, transport:'paired'}],
    hostBackend:() => backend, offlineHost:() => connection.get().status.kind !== 'connected',
  });
  await collection.refresh();
  const lane = collection.lane(ref);
  const chat = mount(ApexAgentAll, {personal:lane, workspaces:[], monitors:[], embedded:true});
  const retry = find(chat.render(), element => !!element.props.onRetry).props.onRetry;
  const task = {id:'t', status:'needs_you', revision:1};
  const handoff = mount(HandoffTaskQuestion, {task, lane:{...lane, handoffQuestion:async () =>
    ({canContinue:true, questionId:'q', workerName:'Agent', text:'Continue?'})}});
  handoff.render();
  handoff.runEffects();
  await new Promise(setImmediate);
  const ask = find(handoff.render(), element => element.type === PausedQuestion).props;
  const form = mount(PausedQuestion, ask);
  const input = () => find(form.render(), el => el.type === 'input').props;
  const submit = () => find(form.render(), el => el.type === 'button' && el.props.children === 'Send').props.onClick();
  return {calls, storage, collection, assistant, retry, ask, handoff, input, submit, connect,
    disconnect:() => connection.setStatus({kind:'reconnecting'})};
}

const actions = [
  ['Retry answer', f => f.retry(), retryMessageText('Original answer')],
  ['Ask', f => f.ask.onAsk('Explain step two'), 'Explain step two'],
];
for (const device of ['mac','phone']) test(device + ' can recover old text into a newer draft without submitting a file path or sending', async () => {
  const f = await fixture(true, device);
  f.disconnect();
  await f.collection.lane(ref).queueMessage('Earlier text\n\nAttached file: /old/private.pdf\nAttached image: C:\\old\\cat.jpg');
  f.assistant.ownerTransfer = {phase:'restored', attempt:'move', peer:{hostId:'other',assistantId:'destination'}};
  f.assistant.revision++;
  f.connect();
  await f.collection.refresh();
  const personal = f.collection.lane(ref);
  const draftKey = personal.draftKey;
  const phone = device === 'phone';
  setAssistantComposerField(draftKey,'text','Existing draft');
  const chat = mount(ApexAgentAll, {personal, draftKey, phone, phoneTab:phone, embedded:!phone, workspaces:[], monitors:[]});
  const review = find(chat.render(), el => el.type === 'details' && el.props.className === 'al-transfer-review');
  assert.ok(review);
  const pending = find(review, el => el.type === PendingMessages);
  const controls = mount(PendingMessages, pending.props);
  assert.ok(find(controls.render(), el => el.type === 'span' && el.props.children?.[1] === 'private.pdf, cat.jpg'));
  const button = label => find(controls.render(), el => el.type === 'button' && el.props.children === label);
  assert.equal(button('Retry same request'), undefined);
  const append = button('Append to draft').props.onClick;
  setAssistantComposerField(draftKey,'text','Newer edit');
  append();
  const expected = 'Newer edit\n\nEarlier text';
  assert.equal(assistantComposerDraftFor(draftKey).fields.get('text'), expected);
  if (phone) assert.equal(alfredTextDraftFor(draftKey).text, expected);
  assert.equal(f.collection.lane(ref).transferReviews.length,1);
  button('Remove…').props.onClick();
  button('Remove from queue').props.onClick();
  assert.equal(f.collection.lane(ref).transferReviews.length,0);
  assert.equal(assistantComposerDraftFor(draftKey).fields.get('text'), expected);
  assert.deepEqual(f.calls,[]);
});

for (const [name, act, text] of actions) {
  test(name + ' survives disconnect after render and sends once on its original paired machine', async () => {
    const f = await fixture();
    f.disconnect();
    await act(f);
    const pending = f.collection.lane(ref).delivery.pending;
    assert.deepEqual(pending.map(item => item.text), [text]);
    assert.equal(f.calls.length, 0);
    f.connect();
    await f.collection.refresh();
    await new Promise(setImmediate);
    assert.deepEqual(f.calls, [['personal_send_checked', {assistantId:ref.assistantId, expectedHostId:ref.hostId,
      requestId:pending[0].id, text, afterEvent:3}]]);
    assert.deepEqual(f.collection.lane(ref).delivery.pending, []);
  });

  test(name + ' keeps the existing phone send path on older hosts', async () => {
    const f = await fixture(false, 'phone');
    await act(f);
    assert.equal(f.calls.length, 1);
    assert.equal(f.calls[0][0], 'personal_send');
    assert.equal(f.calls[0][1].text, text);
  });
}

test('the paired desktop keeps Ask text and rejects Retry when the remote host needs an update',async()=>{
  const f = await fixture(false);
  await assert.rejects(f.retry(),/Update Deck/);
  f.input().onChange({target:{value:'Keep my question'}});
  await f.submit();
  assert.equal(f.input().value,'Keep my question');
  assert.deepEqual(f.calls,[]);
});

test('Ask retains its typed question when saving fails and clears it after successful enqueue', async () => {
  const {storage, input, submit, handoff, calls} = await fixture();
  input().onChange({target:{value:'Explain this step'}});
  const save = storage.setItem;
  storage.setItem = () => { throw new Error('full'); };
  await submit();
  assert.equal(input().value, 'Explain this step');
  assert.match(find(handoff.render(), el => el.props.role === 'alert').props.children, /storage/i);
  assert.equal(calls.length, 0);
  storage.setItem = save;
  await submit();
  assert.equal(input().value, '');
  assert.equal(calls.length, 1);
});

test('Ask sends control-like words as ordinary text and preserves a newer draft', async () => {
  const {input, submit, calls} = await fixture();
  input().onChange({target:{value:'  Keep going  '}});
  const sending = submit();
  input().onChange({target:{value:'What happened next?'}});
  await sending;
  assert.equal(calls.length, 1);
  assert.equal(calls[0][0], 'personal_send_checked');
  assert.equal(calls[0][1].text, 'Keep going');
  assert.equal(input().value, 'What happened next?');
});
