import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import { actOnDecision, decisionActions, gitButton } from '../src/replyDecision.ts';

test('isolated Mac preload binds one real click across the decision refresh to the same host, generation and Git action', async () => {
  let bridge, now = 0, generation = 0;
  const listeners = new Map(), sent = [];
  const ipc = { on() {}, removeListener() {}, sendSync: () => false, invoke: async () => ++generation,
    send(channel, host, gen, line, click) { sent.push({ channel, host, gen, line, click }); } };
  vm.runInNewContext(fs.readFileSync(new URL('../desktop/preload.cjs', import.meta.url), 'utf8'), {
    require: () => ({ contextBridge: { exposeInMainWorld(_name, value) { bridge = value; } }, ipcRenderer: ipc }),
    window: { addEventListener: (name, cb) => listeners.set(name, cb) }, document: { hasFocus: () => true },
    localStorage: { getItem: () => '' }, process: { platform: 'darwin' }, performance: { now: () => now },
  });
  const { daemon } = bridge;
  const host = 'saved', room = 'thread', head = 'a'.repeat(40);
  const gen = await daemon.connect(host);
  const card = { kind: 'pull_request', key: 'current', head };
  const offer = { decision: card, checkout: { branch: 'fix/one', root: '/repo', repo: 'repo', generation: 1 } };
  const backend = { host: { id: host }, call: async (cmd, args) => {
    daemon.send(host, gen, JSON.stringify({ cmd, args }));
    return offer;
  } };
  function click(isTrusted = true, key = gitButton(backend, room, decisionActions[card.kind], head)) {
    listeners.get('click')({ isTrusted, target: { closest: () => ({ dataset: { deckGit: key } }) } });
  }
  click();
  await actOnDecision(backend, room, offer, false);
  assert.deepEqual(sent.map(s => s.click), [false, true]);
  const { line } = sent.at(-1);
  function attempt(target = host, g = gen, payload = line) {
    daemon.send(target, g, payload, true);
    return sent.at(-1).click;
  }
  assert.equal(attempt(), false);
  click(false);
  assert.equal(attempt(), false);
  for (const input of [['other'], [host, 99], ...[room, head, 'open_pull_request'].map(s => [host, gen, line.replace('"' + s + '"', '"other"')])]) {
    click();
    assert.equal(attempt(...input), false);
    assert.equal(attempt(), false);
  }
  const merge = pr => JSON.stringify({cmd:'room_thread_git_action',args:{id:room,action:{kind:'merge_ready',expected:{checkout:{head},pr}}}});
  for (const pr of [1, 2]) {
    click(true, gitButton(backend, room, 'merge_ready', head, 1));
    assert.equal(attempt(host, gen, merge(pr)), pr === 1);
  }
  click(); listeners.get('blur')();
  assert.equal(attempt(), false);
  click(); now += 5001;
  assert.equal(attempt(), false);
  click(); await daemon.connect(host);
  assert.equal(attempt(), false);
});
