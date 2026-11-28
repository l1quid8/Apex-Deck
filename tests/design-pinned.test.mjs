// The Design tab carries the worktree and host its design was opened from, so
// switching rooms cannot repoint the canvas at another room's design/Draft.
import test from 'node:test';
import assert from 'node:assert/strict';
import { defaultPanel, openDesignTab, parsePanel } from '../src/rightPanelModel.ts';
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
