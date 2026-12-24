import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { transform } from 'sucrase';
import * as choices from '../src/approvalChoices.ts';
import { LOCAL_HOST_NAME } from '../src/hostFacts.ts';

const source = readFileSync(new URL('../src/ApprovalCard.tsx', import.meta.url), 'utf8');
const code = transform(source.replace(/^import .*;\n/gm, '').replaceAll('export ', ''), { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' }).code;
const find = (node, predicate) => {
  if (!node || typeof node !== 'object') return null;
  if (predicate(node)) return node;
  for (const child of node.children ?? []) { const match = find(child, predicate); if (match) return match; }
  return null;
};
function textOf(node) {
  if (typeof node === 'string' || typeof node === 'number') return String(node);
  if (!node || typeof node !== 'object') return '';
  return (node.children ?? []).map(textOf).join('');
}
function harness(actionOrKind = 'plan') {
  const action = typeof actionOrKind === 'string'
    ? { kind: actionOrKind, title: 'Start the work?', detail: '# Full plan\n\nReview every step.', risky: false }
    : actionOrKind;
  const states = []; let cursor = 0; let idCursor = 0; const decisions = [];
  const React = { createElement: (type, props, ...children) => ({ type, props: props ?? {}, children: children.flat(Infinity) }) };
  const useState = initial => {
    const i = cursor++;
    if (!(i in states)) states[i] = typeof initial === 'function' ? initial() : initial;
    return [states[i], value => { states[i] = typeof value === 'function' ? value(states[i]) : value; }];
  };
  const useId = () => `test-id-${++idCursor}`;
  const Card = new Function('React', 'useState', 'useRef', 'useId', 'Markdown', 'LOCAL_HOST_NAME', ...Object.keys(choices), `${code}; return ApprovalCard;`)(React, useState, value => ({ current: value }), useId, 'Markdown', LOCAL_HOST_NAME, ...Object.values(choices));
  return { decisions, render() { cursor = 0; idCursor = 0; return Card({ action, name: 'Builder', onDecide: (...args) => decisions.push(args) }); } };
}
test('plan expands and collapses without answering the approval', () => {
  const h = harness(); let tree = h.render();
  let toggle = find(tree, n => n.type === 'button' && n.props['aria-expanded'] !== undefined);
  assert.ok(toggle, 'plan needs an expansion control');
  assert.equal(toggle.props['aria-expanded'], false);
  const detailId = toggle.props['aria-controls'];
  assert.ok(detailId);
  toggle.props.onClick(); tree = h.render();
  toggle = find(tree, n => n.type === 'button' && n.props['aria-expanded'] !== undefined);
  assert.equal(toggle.props['aria-expanded'], true);
  assert.equal(find(tree, n => n.props.id === detailId).props['data-expanded'], true);
  assert.deepEqual(h.decisions, []);
  assert.ok(find(tree, n => n.props['data-answer'] === 'once'));
  toggle.props.onClick(); tree = h.render();
  assert.equal(find(tree, n => n.props.id === detailId).props['data-expanded'], false);
  assert.deepEqual(h.decisions, []);
});
test('short command starts closed with no preview and shows the command once opened', () => {
  const action = { kind: 'command', title: 'Run tests', detail: 'npm test -- --run', risky: false };
  const h = harness(action);
  let tree = h.render();
  const toggle = find(tree, n => n.type === 'button' && n.props['aria-expanded'] !== undefined);
  assert.ok(toggle, 'compact card needs an expansion toggle');
  assert.equal(toggle.props['aria-expanded'], false);
  assert.equal(textOf(toggle).trim(), 'Wants to run a command');
  const panel = find(tree, n => n.props.id === toggle.props['aria-controls']);
  assert.ok(panel);
  assert.equal(panel.props.hidden, true);
  toggle.props.onClick();
  tree = h.render();
  const openToggle = find(tree, n => n.type === 'button' && n.props['aria-expanded'] !== undefined);
  assert.equal(openToggle.props['aria-expanded'], true);
  assert.equal(textOf(openToggle).trim(), 'Wants to run a command', 'opening leaves the row unchanged');
  const openPanel = find(tree, n => n.props.id === openToggle.props['aria-controls']);
  assert.equal(openPanel.props.hidden, false);
  assert.equal(textOf(openPanel), action.detail);
  openToggle.props.onClick();
  tree = h.render();
  assert.equal(textOf(find(tree, n => n.type === 'button' && n.props['aria-expanded'] !== undefined)).trim(), 'Wants to run a command');
});
test('a closed MCP tool card names the tool but not its arguments', () => {
  const action = { kind: 'tool', title: 'github.create_pull_request', detail: '{"base":"main"}', risky: false };
  const tree = harness(action).render();
  const toggle = find(tree, n => n.type === 'button' && n.props['aria-expanded'] !== undefined);
  assert.equal(toggle.props['aria-expanded'], false);
  assert.ok(textOf(toggle).includes(action.title));
  assert.ok(!textOf(toggle).includes(action.detail));
  assert.equal(find(tree, n => n.props.id === toggle.props['aria-controls']).props.hidden, true);
});
test('scope line shows on hover and focus while compact card is closed', () => {
  const action = { kind: 'command', title: 'npm test', detail: 'npm test', risky: false };
  const h = harness(action);
  let tree = h.render();
  const scope = () => find(tree, n => n.type === 'p' && String(n.props.className).includes('approval-scope'));
  const always = () => find(tree, n => n.type === 'button' && n.props['data-answer'] === 'always');
  assert.ok(String(scope().props.className).includes('faded'));
  always().props.onMouseEnter();
  tree = h.render();
  assert.ok(!String(scope().props.className).includes('faded'));
  always().props.onMouseLeave();
  tree = h.render();
  assert.ok(String(scope().props.className).includes('faded'));
  always().props.onFocus();
  tree = h.render();
  assert.ok(!String(scope().props.className).includes('faded'));
  always().props.onBlur();
  tree = h.render();
  assert.ok(String(scope().props.className).includes('faded'));
});
test('edits, spend, risky, multiline, and long (>160 char) details start open', () => {
  const cases = [
    { kind: 'edit', title: 'Edit src/a.ts', detail: '+const a = 1;', risky: false },
    { kind: 'spend', title: 'Generate image', detail: '1 image (~$0.04)', risky: false },
    { kind: 'command', title: 'Deploy', detail: 'npm run deploy', risky: true },
    { kind: 'command', title: 'Multi-line', detail: 'echo a\necho b', risky: false },
    { kind: 'tool', title: 'github.create_pull_request', detail: 'x'.repeat(161), risky: false },
  ];
  for (const action of cases) {
    const tree = harness(action).render();
    const toggle = find(tree, n => n.type === 'button' && n.props['aria-expanded'] !== undefined);
    assert.ok(toggle, `${action.kind} needs toggle`);
    assert.equal(toggle.props['aria-expanded'], true, `${action.title} must start open`);
  }
});
test('spend card has no Always allow button and risky card always shows scope line', () => {
  const spendTree = harness({ kind: 'spend', title: 'Generate image', detail: '1 image', risky: false }).render();
  assert.equal(find(spendTree, n => n.props['data-answer'] === 'always'), null);
  assert.ok(find(spendTree, n => n.props['data-answer'] === 'once'));
  assert.ok(find(spendTree, n => n.props['data-answer'] === 'deny'));
  const riskyTree = harness({ kind: 'command', title: 'Publish', detail: 'npm publish', risky: true }).render();
  const scope = find(riskyTree, n => n.type === 'p' && String(n.props.className).includes('approval-scope'));
  assert.ok(scope);
  assert.ok(!String(scope.props.className).includes('faded'));
});
