// The Design tab carries the worktree and host its design was opened from, so
// switching rooms cannot repoint the canvas at another room's design/Draft.
import test from 'node:test';
import assert from 'node:assert/strict';
import { defaultPanel, designPlaceOf, openDesignTab, parsePanel } from '../src/rightPanelModel.ts';
import { dockPoppedDesign } from '../src/popoutModel.ts';

const tabOf = (state) => state.tabs.find((t) => t.kind === 'design');

test('a design opened from a room carries that room worktree and host', () => {
  const state = openDesignTab(defaultPanel(), 'design/Draft/canvas.json', 1, { cwd: '/rooms/alpha', host: 'mac-mini' });
  assert.equal(tabOf(state).designCwd, '/rooms/alpha');
  assert.equal(tabOf(state).designHost, 'mac-mini');
});

test('the pin survives a save and reload, which is what a room switch does', () => {
  const opened = openDesignTab(defaultPanel(), 'design/Draft/canvas.json', 1, { cwd: '/rooms/alpha', host: 'mac-mini' });
  const reloaded = parsePanel(JSON.stringify(opened));
  assert.equal(tabOf(reloaded).designPath, 'design/Draft/canvas.json');
  assert.equal(tabOf(reloaded).designCwd, '/rooms/alpha');
  assert.equal(tabOf(reloaded).designHost, 'mac-mini');
});

test('a second room with the same relative path repoints the pin', () => {
  const a = openDesignTab(defaultPanel(), 'design/Draft/canvas.json', 1, { cwd: '/rooms/alpha', host: 'mac-mini' });
  const b = openDesignTab(a, 'design/Draft/canvas.json', 2, { cwd: '/rooms/beta', host: 'laptop' });
  assert.equal(b.tabs.filter((t) => t.kind === 'design').length, 1);
  assert.equal(tabOf(b).designCwd, '/rooms/beta');
  assert.equal(tabOf(b).designHost, 'laptop');
});

test('opening without a place clears a stale pin rather than keeping the old worktree', () => {
  const a = openDesignTab(defaultPanel(), 'design/Draft/canvas.json', 1, { cwd: '/rooms/alpha', host: 'mac-mini' });
  const b = openDesignTab(a, 'design/Home/canvas.json', 2);
  assert.equal(tabOf(b).designCwd, undefined);
  assert.equal(tabOf(b).designHost, undefined);
});

test('a damaged save cannot invent a pin', () => {
  const raw = JSON.stringify({ open: true, full: false, active: 'design', tabs: [
    { id: 'design', kind: 'design', usedAt: 3, designPath: 'design/Draft/canvas.json', designCwd: 7, designHost: {} },
  ] });
  const state = parsePanel(raw);
  assert.equal(tabOf(state).designCwd, undefined);
  assert.equal(tabOf(state).designHost, undefined);
});

test('docking a popped-out design keeps the place it is opened from', () => {
  const popped = [{ token: 'tok-design', tab: { id: 'design', kind: 'design', usedAt: 1, designPath: 'design/Home/canvas.json' }, spot: {} }];
  const next = dockPoppedDesign(popped, 'design/Phone/canvas.json', 2, { cwd: '/rooms/alpha', host: 'mac-mini' });
  const state = next.apply(defaultPanel());
  assert.equal(next.closeToken, 'tok-design');
  assert.equal(tabOf(state).designPath, 'design/Phone/canvas.json');
  assert.equal(tabOf(state).designCwd, '/rooms/alpha');
});

test('a design pinned to one worktree keeps that pair whatever room is in front', () => {
  const tab = { designCwd: '/rooms/alpha', designHost: 'mac-mini' };
  const place = designPlaceOf(tab, { cwd: '/rooms/beta', host: 'laptop' });
  assert.deepEqual(place, { cwd: '/rooms/alpha', host: 'mac-mini', pinned: true });
});

test('the pinned marker is only for a design that lives somewhere else', () => {
  const here = designPlaceOf({ designCwd: '/rooms/alpha', designHost: 'mac-mini' }, { cwd: '/rooms/alpha', host: 'mac-mini' });
  assert.equal(here.cwd, '/rooms/alpha');
  assert.equal(here.pinned, false);
});

test('half a pin is no pin: the worktree and host always come from the same room', () => {
  const room = { cwd: '/rooms/beta', host: 'laptop' };
  for (const half of [{ designCwd: '/rooms/alpha' }, { designHost: 'mac-mini' }, {}]) {
    const place = designPlaceOf(half, room);
    assert.deepEqual(place, { cwd: '/rooms/beta', host: 'laptop', pinned: false });
  }
});

test('docking from a detached tab keeps the detached tab worktree, not the focused room', () => {
  // What Add tool -> Design does: the popped tab carries its own pin, so passing it
  // through is what stops a dock from being repointed at whatever room has focus.
  const popped = [{ token: 'tok-design', tab: { id: 'design', kind: 'design', usedAt: 1, designPath: 'design/Draft/canvas.json', designCwd: '/rooms/alpha', designHost: 'mac-mini' }, spot: {} }];
  const detached = popped[0].tab;
  const next = dockPoppedDesign(popped, detached.designPath, 2, { cwd: detached.designCwd, host: detached.designHost });
  const state = next.apply(defaultPanel());
  const tab = state.tabs.find((t) => t.kind === 'design');
  assert.equal(tab.designCwd, '/rooms/alpha');
  assert.equal(tab.designHost, 'mac-mini');
  assert.deepEqual(designPlaceOf(tab, { cwd: '/rooms/beta', host: 'laptop' }), { cwd: '/rooms/alpha', host: 'mac-mini', pinned: true });
});

test('the same folder on another host still counts as living somewhere else', () => {
  const place = designPlaceOf({ designCwd: '/rooms/alpha', designHost: 'mac-mini' }, { cwd: '/rooms/alpha', host: 'laptop' });
  assert.deepEqual(place, { cwd: '/rooms/alpha', host: 'mac-mini', pinned: true });
});

test('the pane that supplies the badge owns its mounted worktree and machine, independent of focus', async () => {
  const { designOrigin } = await import('../src/worktreeMount.ts');
  const workspace = {path:'/projects', hostId:'desk'};
  assert.deepEqual(designOrigin({executionPath:'/worker', mount:'/old', hostId:'mini'},workspace), {cwd:'/worker',host:'mini'});
  assert.deepEqual(designOrigin({mount:'/branch'},workspace), {cwd:'/branch',host:'desk'});
});
