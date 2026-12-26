import test from 'node:test';
import assert from 'node:assert/strict';
import { accessPick, turnSaver } from '../src/phone/turnSave.ts';

const agent = (access = 'read', edit = {}) => ({ id: 'bot', display_name: 'Bot', persona: '', access, effort: null, speed: null, backend: { kind: 'agent', tool: 'codex', model: null }, ...edit });
const lists = { reported: [], apiModels: [], folder: '/project' };
const settle = () => new Promise((resolve) => setImmediate(resolve));

/** A machine holding one agent. `hold()` makes the next write wait until its answer is let go. */
function machine(access = 'read') {
  const box = { agent: agent(access), writes: [], gate: null, fail: null };
  box.hold = () => { let release; box.gate = new Promise((resolve) => { release = resolve; }); return () => { box.gate = null; release(); }; };
  box.save = turnSaver({
    read: async () => structuredClone(box.agent),
    write: async (next, base, folder) => {
      const gate = box.gate;
      box.writes.push({ access: next.access, base: base.access, speed: next.speed ?? null, folder });
      if (box.fail) { const error = box.fail; box.fail = null; throw error; }
      box.agent = next;
      await gate;
    },
  });
  return box;
}

test('a save waiting behind Full access never gives it back after another device took it away', async () => {
  const mac = machine('read');
  const release = mac.hold();
  const pick = accessPick('read');
  const first = mac.save({ change: { access: 'full' }, pick, ...lists });
  await settle();
  // Speed picked before the first save finished: the sheet still carries Full with it.
  const second = mac.save({ change: { access: 'full', speed: 'fast' }, pick, ...lists });
  // Meanwhile the desktop takes Full away again.
  mac.agent = agent('read');
  release();
  await Promise.all([first, second]);
  assert.equal(mac.agent.access, 'read', 'the level set on the desktop stays');
  assert.equal(mac.agent.speed, 'fast', 'the Speed picked on the phone is saved');
  assert.deepEqual(mac.writes.map((write) => write.access), ['full', 'read']);
});

test('more access is only given over the level the person was looking at', async () => {
  const mac = machine('read');
  // The phone still showed Edit when Full was picked; the desktop had just set Read-only.
  await assert.rejects(mac.save({ change: { access: 'full' }, pick: accessPick('edits'), ...lists }), /changed on another device/);
  assert.deepEqual(mac.writes, []);
  // Less access is saved whatever the machine has.
  mac.agent = agent('full');
  await mac.save({ change: { access: 'ask' }, pick: accessPick('edits'), ...lists });
  assert.equal(mac.agent.access, 'ask');
});

test('a second pick made while the first is saving builds on it', async () => {
  const mac = machine('read');
  const release = mac.hold();
  const one = accessPick('read'), first = mac.save({ change: { access: 'edits' }, pick: one, ...lists });
  await settle();
  const second = mac.save({ change: { access: 'full' }, pick: accessPick('read', one), ...lists });
  release();
  await Promise.all([first, second]);
  assert.equal(mac.agent.access, 'full');
  assert.equal(mac.writes[1].base, 'edits');
});

test('picks that never left the phone are saved as the newest one', async () => {
  const mac = machine('read');
  const release = mac.hold();
  const speed = mac.save({ change: { speed: 'fast' }, pick: null, ...lists });
  await settle();
  const one = accessPick('read'), waiting = mac.save({ change: { access: 'edits' }, pick: one, ...lists });
  const newest = mac.save({ change: { access: 'full' }, pick: accessPick('read', one), ...lists });
  release();
  await Promise.all([speed, waiting, newest]);
  assert.deepEqual(mac.writes.map((write) => write.access), ['read', 'full']);
});

test('an access change that failed is reported again, not tried again behind the next save', async () => {
  const mac = machine('read');
  const pick = accessPick('read');
  mac.fail = new Error('The connection dropped.');
  const first = mac.save({ change: { access: 'full' }, pick, ...lists });
  const second = mac.save({ change: { access: 'full', speed: 'fast' }, pick, ...lists });
  await assert.rejects(first, /connection dropped/);
  await assert.rejects(second, /connection dropped/);
  assert.equal(mac.writes.length, 1);
  // Picked again, it is a new pick.
  await mac.save({ change: { access: 'full' }, pick: accessPick('read'), ...lists });
  assert.equal(mac.agent.access, 'full');
});

test('the folder on screen goes with the save, which Full access needs', async () => {
  const mac = machine('read');
  await mac.save({ change: { access: 'full' }, pick: accessPick('read'), ...lists, folder: '/project-worktrees/fix' });
  assert.equal(mac.writes[0].folder, '/project-worktrees/fix');
});
