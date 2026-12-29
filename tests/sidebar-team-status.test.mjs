import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';

const { transform } = createRequire(import.meta.url)('sucrase');
const source = fs.readFileSync(new URL('../src/AssistantTeamRow.tsx', import.meta.url), 'utf8');
const compiled = transform(source.replace(/^import .*;\n/gm, '').replace(/^export /gm, ''), { transforms: ['typescript', 'jsx'], jsxRuntime: 'classic' }).code;
const React = { createElement: (type, props, ...children) => ({ type, props: props ?? {}, children: children.flat(Infinity) }) };
const text = n => typeof n === 'string' || typeof n === 'number' ? String(n) : n?.children?.map(text).join('') ?? '';
const find = (n, p) => !n || typeof n !== 'object' ? null : p(n) ? n : (n.children ?? []).map(c => find(c, p)).find(Boolean) ?? null;
const Avatar = () => null;
const bindings = { React, Avatar, useMemo: fn => fn(), assistantAppearance: () => ({ seed: 's', color: '#123456', kind: 'pixel' }), assistantIdentityKey: r => `${r.hostId}/${r.assistantId}`, createAssistantAvatarApi: () => undefined };
const { AssistantTeamRow } = new Function(...Object.keys(bindings), `${compiled}\nreturn {AssistantTeamRow};`)(...Object.values(bindings));
const assistant = { ref: { hostId: 'mac', assistantId: 'a' }, name: 'Apex Assistant', hostName: 'Mac', offline: false, revision: 1, lastSeen: 0, paused: false, personalTasks: [], projects: [] };
const status = (state, label) => ({ state, label, needsYou: 0, failed: 0, working: 0 });
const row = (s, extra = {}) => AssistantTeamRow({ assistant, status: s, selected: false, onOpen() {}, ...extra });

test('ready row has no subtitle', () => {
  const tree = row(status('ready', 'Ready'));
  assert.equal(text(tree), 'Apex Assistant');
  assert.equal(find(tree, n => n.props.className === 'assistant-team-subtitle'), null);
});

test('the sidebar keeps task counters out of titles, accessible names and subtitles', () => {
  for (const state of ['needs_you','failed','working']) {
    const tree = row(status(state, 'Waiting for you · 1'));
    const button = find(tree, n => n.props.className === 'assistant-team-row');
    assert.doesNotMatch([text(tree),button.props.title,button.props['aria-label']].join(' '), /Waiting for you|· 1/);
  }
});

test('offline row says Offline and never says Assistant ·', () => {
  const tree = row(status('offline', 'Offline'));
  assert.match(text(tree), /Offline/);
  assert.doesNotMatch(text(tree), /Assistant ·/);
});

test('selected row is the current page and opens on click', () => {
  const opened = [];
  const tree = row(status('ready', 'Ready'), { selected: true, onOpen: r => opened.push(r) });
  const mainButton=find(tree,n=>n.type==='button'&&String(n.props.className).split(' ').includes('assistant-team-row'));
  assert.equal(mainButton.props['aria-current'], 'page');
  assert.match(tree.props.className,/selected/,'shared full row owns selection');
  assert.equal(tree.props.onClick,undefined,'container cannot merge the two independent actions');
  mainButton.props.onClick();
  assert.deepEqual(opened, [assistant.ref]);
});

test('a multi-machine roster identifies both the chat and pop-out before opening either', () => {
  const opened = [];
  for (const [hostName, shared, state] of [['Home VPS',true,'ready'],['Second VPS',false,'ready'],['Home VPS',true,'offline']]) {
    const ref = { hostId: hostName, assistantId: 'a' };
    const tree = row(status(state, state === 'ready' ? 'Ready' : 'Offline'), {
      assistant: { ...assistant, hostName, shared, lastSeen: 1, ref },
      showMachine: true,
      onOpen: target => opened.push(target), onPopOut: target => opened.push(target)
    });
    const main = find(tree, n => n.props.className === 'assistant-team-row');
    const pop = find(tree, n => n.props.className === 'assistant-team-popout');
    assert.ok(text(main).includes(hostName));
    assert.equal(text(main).includes('Default'), shared);
    assert.equal(text(main).includes('Offline'), state === 'offline');
    for (const action of [main, pop]) {
      assert.ok(action.props['aria-label'].includes('Apex Assistant on '+hostName));
      action.props.onClick();
      assert.deepEqual(opened.at(-1),ref);
    }
  }
});
