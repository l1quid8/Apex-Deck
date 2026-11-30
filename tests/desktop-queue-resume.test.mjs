import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { transform } from 'sucrase';
import { createRequire } from 'node:module';
import { renderToStaticMarkup } from 'react-dom/server';
import { ParticipantQueues } from '../src/turnQueue.ts';

const source = readFileSync(new URL('../src/QueueResumeControls.tsx', import.meta.url), 'utf8');
const compiled = transform(source, { transforms: ['typescript', 'jsx', 'imports'], jsxRuntime: 'automatic', production: true }).code;
const controls = {};
new Function('require', 'exports', compiled)(createRequire(import.meta.url), controls);
const nameOf = id => id === 'sam' ? 'Sam' : 'Maya';
function buttons(tree) {
  if (Array.isArray(tree)) return tree.flatMap(buttons);
  if (!tree || typeof tree !== 'object') return [];
  return tree.type === 'button' ? [tree] : buttons(tree.props.children);
}
function row(queue, item, hold) {
  return controls.QueueRowResume({ queue, item, hold, nameOf, disabled: false });
}
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

test('desktop Resume releases the row participants and posts only once', async () => {
  const sent = [];
  const queue = new ParticipantQueues(async () => [], async (text, to) => {
    sent.push({ text, to });
  }, async () => {}, () => {});
  queue.started('sam');
  queue.started('maya');
  await queue.sendTo('Investigate the crash', ['sam']);
  await queue.sendTo('Review installer logs', ['maya']);
  await queue.haltParticipant('sam');
  await queue.haltParticipant('maya');
  queue.idle('sam');
  queue.idle('maya');

  const item = queue.items.find(entry => entry.to.includes('sam'));
  assert.equal(queue.holdOf(item), 'stopped');
  const [button] = buttons(row(queue, item, queue.holdOf(item)));
  button.props.onClick();
  button.props.onClick();
  await tick();

  assert.deepEqual(sent, [{ text: 'Investigate the crash', to: ['sam'] }]);
  assert.deepEqual(queue.items.map(entry => queue.holdOf(entry)), ['stopped']);
  assert.equal(queue.isParticipantHalted('maya'), true);
});

test('desktop Resume for a connection hold keeps its thread-wide action', () => {
  const calls = [];
  const queue = { resume: (...args) => calls.push(args) };
  buttons(row(queue, { to: ['sam'] }, 'connection'))[0].props.onClick();
  assert.deepEqual(calls, [[]]);
});

test('a shared queued row names and resumes each stopped recipient separately', async () => {
  const sent = [];
  const queue = new ParticipantQueues(async () => [], async (text, to) => sent.push({ text, to }), async () => {}, () => {});
  await queue.haltParticipant('sam');
  await queue.haltParticipant('maya');
  await queue.sendTo('Compare notes', ['sam', 'maya']);
  const [item] = queue.items;
  const [sam, maya] = buttons(row(queue, item, queue.holdOf(item)));
  assert.deepEqual([sam.props.children, maya.props.children], ['Resume Sam', 'Resume Maya']);
  sam.props.onClick();
  await tick();
  assert.equal(queue.isParticipantHalted('maya'), true);
  assert.deepEqual(sent, []);
  maya.props.onClick();
  await tick();
  assert.deepEqual(sent, [{ text: 'Compare notes', to: ['sam', 'maya'] }]);
});

test('participant chip offers an accessible Resume action with an empty queue', async () => {
  const queue = new ParticipantQueues(async () => [], async () => {}, async () => {}, () => {});
  await queue.haltParticipant('sam');
  await queue.haltParticipant('maya');
  assert.equal(queue.items.length, 0);
  const chip = controls.ParticipantPause({ id: 'sam', name: 'Sam', queue, disabled: false });
  assert.match(renderToStaticMarkup(chip), />Paused<.*aria-label="Resume Sam"/);
  buttons(chip)[0].props.onClick();
  assert.equal(queue.isParticipantHalted('sam'), false);
  assert.equal(queue.isParticipantHalted('maya'), true);
});

for (const control of ['queue row', 'participant chip']) {
  test(`${control} Resume preserves the held draft's recipient after Maya changes the default`, async () => {
    const sent = [];
    let defaultRecipient = 'sam';
    const route = async text => text.startsWith('@maya') ? ['maya'] : [defaultRecipient];
    const queue = new ParticipantQueues(route, async (text, to) => {
      sent.push({ text, to });
      defaultRecipient = to[0];
    }, async () => {}, () => {}, undefined, undefined, true, route);

    await queue.haltParticipant('sam');
    const text = 'Investigate the crash';
    await queue.admit({
      kind: 'message', routing: text, to: null, label: text, keep: false,
      prepare: async () => ({ text }),
    }).done;
    assert.deepEqual(sent, []);
    const [item] = queue.items;
    assert.equal(queue.holdOf(item), 'stopped');
    await queue.send('@maya Review installer logs');
    queue.idle('maya');
    assert.deepEqual(sent, [{ text: '@maya Review installer logs', to: ['maya'] }]);

    const tree = control === 'queue row'
      ? row(queue, item, queue.holdOf(item))
      : controls.ParticipantPause({ id: 'sam', name: 'Sam', queue, disabled: false });
    const [button] = buttons(tree);
    button.props.onClick();
    button.props.onClick();
    await tick();

    assert.deepEqual(sent, [
      { text: '@maya Review installer logs', to: ['maya'] },
      { text, to: ['sam'] },
    ]);
  });
}
