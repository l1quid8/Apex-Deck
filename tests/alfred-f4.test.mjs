import test from 'node:test';
import assert from 'node:assert/strict';
import { allowedLabel, neverAsk, overriddenBy, whereLabel } from '../src/alfred/neverAsk.ts';

const grant = (over = {}) => ({ id: 'g', capability: 'commandRun', scope: { kind: 'allProjects' }, mode: 'always', delegate: false, revoked: false, ...over });

test('only standing Always answers are listed', () => {
  const grants = [grant({ id: 'a' }), grant({ id: 'b', mode: 'ask' }), grant({ id: 'c', mode: 'onRequest' }), grant({ id: 'd', revoked: true })];
  assert.deepEqual(neverAsk({ permissions: { revision: 1, grants } }).map(item => item.id), ['a']);
  assert.deepEqual(neverAsk({}), []);
});

test('the Always ask list wins over a matching answer and not over an unrelated one', () => {
  assert.equal(overriddenBy(grant(), ['commands']), true);
  assert.equal(overriddenBy(grant({ capability: 'publish' }), ['send']), true);
  assert.equal(overriddenBy(grant({ capability: 'browserUse' }), ['send']), true);
  assert.equal(overriddenBy(grant({ capability: 'computerUse' }), ['delete']), true);
  assert.equal(overriddenBy(grant({ capability: 'computerUse' }), ['work']), false);
  assert.equal(overriddenBy(grant({ capability: 'statusRead' }), ['reading', 'commands']), false);
  assert.equal(overriddenBy(grant(), ['send', 'delete']), false);
});

test('every saved answer reads in plain words', () => {
  assert.equal(allowedLabel(grant()), 'Running commands and tests');
  assert.equal(whereLabel({ kind: 'allProjects' }), 'Every project');
  assert.equal(whereLabel({ kind: 'project', host: 'h', cwd: '/Users/demo/website/' }), 'In website');
  assert.equal(whereLabel({ kind: 'thread', host: 'h', cwd: 'C:\\code\\shop', thread: 't' }, { t: 'Checkout' }), 'Thread “Checkout” in shop');
  assert.equal(whereLabel({ kind: 'thread', host: 'h', cwd: '/a/shop', thread: 'gone' }), 'One thread in shop');
});
