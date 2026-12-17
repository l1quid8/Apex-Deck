import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { transform } from 'sucrase';
import * as model from '../src/workSteps.ts';

const source = fs.readFileSync(new URL('../src/WorkSteps.tsx', import.meta.url), 'utf8');
const compiled = transform(source.replace(/^import .*;\n/gm, '').replace(/^export /gm, ''), {
  transforms: ['typescript', 'jsx'], jsxRuntime: 'classic',
}).code;
const React = { createElement: (type, props, ...children) => ({ type, props: props ?? {}, children: children.flat(Infinity) }) };

/** Mounts WorkSteps with a fake React: hook state lives across renders, the returned tree is plain data. */
function mount(props) {
  const slots = [];
  let at = 0;
  const useState = (initial) => {
    const i = at++;
    if (!(i in slots)) slots[i] = typeof initial === 'function' ? initial() : initial;
    return [slots[i], (value) => { slots[i] = typeof value === 'function' ? value(slots[i]) : value; }];
  };
  const useRef = (initial) => {
    const i = at++;
    if (!(i in slots)) slots[i] = { current: initial };
    return slots[i];
  };
  const useLayoutEffect = () => {};
  const { WorkSteps } = new Function('React', 'useLayoutEffect', 'useRef', 'useState', 'liveWindowTimelineIndex', 'stepTree', 'stepsCountLabel', `${compiled}\nreturn { WorkSteps };`)(
    React, useLayoutEffect, useRef, useState, model.liveWindowTimelineIndex, model.stepTree, model.stepsCountLabel,
  );
  return (updates = {}) => { Object.assign(props, updates); at = 0; return WorkSteps(props); };
}

const all = (node, pick, out = []) => {
  if (node && typeof node === 'object') {
    if (pick(node)) out.push(node);
    for (const child of node.children ?? []) all(child, pick, out);
  }
  return out;
};
const text = (node) => (node == null || node === false || node === true ? '' : typeof node === 'object' ? (node.children ?? []).map(text).join('') : String(node));
const buttons = (tree) => all(tree, (n) => n.type === 'button');
const button = (tree, words) => {
  const found = buttons(tree).find((b) => text(b).includes(words));
  assert.ok(found, `a button reading "${words}" in: ${buttons(tree).map(text).join(' | ')}`);
  return found;
};
const rows = (tree) => all(tree, (n) => n.type === 'button' && n.props.className?.split(' ').includes('work-steps-step'));

const step = (n, extra = {}) => ({
  key: `s${n}`, parent: null, kind: 'command', label: `Ran step ${n}`, folder: null, detail: `echo ${n}`,
  output: `out ${n}`, status: 'done', exit_code: 0, duration_ms: 400, ...extra,
});
const turn = (steps, todo = []) => ({ steps, todo, structured: true });

test('a long list shows the last 4 rows under an earlier-steps button, and opens to all of them', () => {
  const render = mount({ turn: turn(Array.from({ length: 10 }, (_, i) => step(i + 1))), live: true });
  let tree = render();
  assert.equal(rows(tree).length, 4);
  assert.deepEqual(rows(tree).map(text).map((t) => t.match(/Ran step \d+/)[0]), ['Ran step 7', 'Ran step 8', 'Ran step 9', 'Ran step 10']);
  button(tree, '6 earlier steps').props.onClick();
  tree = render();
  assert.equal(rows(tree).length, 10);
  assert.ok(button(tree, 'Show fewer'));
  // Open survives a new event in the same turn.
  tree = render({ turn: turn(Array.from({ length: 11 }, (_, i) => step(i + 1))) });
  assert.equal(rows(tree).length, 11);
  button(tree, 'Show fewer').props.onClick();
  assert.equal(rows(render()).length, 4);
});

test('one hidden row reads "1 earlier step"', () => {
  const tree = mount({ turn: turn(Array.from({ length: 5 }, (_, i) => step(i + 1))), live: true })();
  assert.ok(button(tree, '1 earlier step'));
});

test('clicking a row opens its command and output', () => {
  const render = mount({ turn: turn([step(1, { detail: 'npm test -- --grep x', output: 'all 12 passed', exit_code: 2, duration_ms: 65_000, status: 'failed', folder: 'ios-sim-upgrade' })]), live: true });
  let tree = render();
  const row = rows(tree)[0];
  assert.equal(row.props['aria-expanded'], false);
  assert.match(text(row), /in ios-sim-upgrade/);
  assert.match(text(row), /✕/);
  assert.ok(!text(tree).includes('all 12 passed'));
  row.props.onClick();
  tree = render();
  assert.equal(rows(tree)[0].props['aria-expanded'], true);
  const pres = all(tree, (n) => n.type === 'pre');
  assert.deepEqual(pres.map(text), ['npm test -- --grep x', 'all 12 passed']);
  assert.match(text(tree), /Exit code 2/);
  assert.match(text(tree), /1m 05s/);
  assert.ok(!text(tree).includes('Output was cut to fit'));
});

test('a cut output says so', () => {
  for (const extra of [{ output_cut: true }, { output: 'head\n… 1200 lines cut …\ntail' }]) {
    const render = mount({ turn: turn([step(1, extra)]), live: true });
    rows(render())[0].props.onClick();
    assert.match(text(render()), /Output was cut to fit/);
  }
});

test('exit code shows only when known', () => {
  const render = mount({ turn: turn([step(1, { exit_code: null, duration_ms: null })]), live: true });
  rows(render())[0].props.onClick();
  assert.ok(!/Exit code/.test(text(render())));
});

test('a helper renders as a folded box and opens to its own steps', () => {
  const steps = [
    step(1, { key: 'h', kind: 'helper', label: 'Check the tests', detail: '', output: null }),
    step(2, { parent: 'h' }), step(3, { parent: 'h' }), step(4, { parent: 'h' }),
  ];
  const render = mount({ turn: turn(steps), live: true });
  let tree = render();
  const box = button(tree, 'Check the tests');
  assert.equal(box.props['aria-expanded'], false);
  assert.match(text(box), /Done/);
  assert.match(text(box), /3 steps/);
  assert.equal(rows(tree).length, 0);
  box.props.onClick();
  tree = render();
  assert.equal(rows(tree).length, 3);
});

test('a helper without streamed child steps shows its task, result and duration when opened', () => {
  const helper = step(1, { kind: 'helper', label: 'Line Counter', detail: 'Read the file and count the lines.' });
  const render = mount({ turn: turn([helper]), live: true });
  const box = button(render(), 'Line Counter');
  assert.doesNotMatch(text(box), /0 steps/);
  box.props.onClick();
  const details = text(render());
  assert.match(details, /Read the file and count the lines/);
  assert.match(details, /out 1/);
  assert.match(details, /0\.4s/);
});

test('a working helper shows its latest step under the title', () => {
  const steps = [
    step(1, { key: 'h', kind: 'helper', label: 'Check the tests', status: 'running', detail: '', output: null }),
    step(2, { parent: 'h' }), step(3, { parent: 'h', label: 'Reading the logs', status: 'running' }),
  ];
  const tree = mount({ turn: turn(steps), live: true })();
  const box = button(tree, 'Check the tests');
  assert.match(text(box), /Working/);
  assert.match(text(box), /Reading the logs/);
});

test('output is set as text, never as HTML', () => {
  const render = mount({ turn: turn([step(1, { output: '<b>bold</b>' })]), live: true });
  rows(render())[0].props.onClick();
  const tree = render();
  assert.ok(text(tree).includes('<b>bold</b>'));
  assert.equal(all(tree, (n) => n.type === 'b' || 'dangerouslySetInnerHTML' in n.props).length, 0);
});

test('the to-do list sits above the steps with the current item marked', () => {
  const todo = [
    { text: 'Read the code', status: 'completed' },
    { text: 'Write the fix', status: 'in_progress' },
    { text: 'Run the tests', status: 'pending' },
    { text: 'Fetch dependencies', status: 'failed' },
  ];
  const tree = mount({ turn: turn([step(1)], todo), live: true })();
  const items = all(tree, (n) => n.type === 'li' && n.props.className?.includes('work-steps-todo-item'));
  assert.equal(items.length, 4);
  assert.deepEqual(items.map(text), ['✔Read the code', '▸Write the fix', '□Run the tests', '✕Fetch dependencies (failed)']);
  assert.equal(items[1].props['aria-current'], 'step');
  assert.equal(items.filter((i) => i.props['aria-current']).length, 1);
  const flat = text(tree);
  assert.ok(flat.indexOf('Run the tests') < flat.indexOf('Ran step 1'));
});

test('ordered timeline interleaves text and plain-English summaries, with todo underneath', () => {
  const steps = [step(1, { key: 'r1', kind: 'read', label: 'Read a.ts' }), step(2, { key: 'r2', kind: 'read', label: 'Read b.ts' }), step(3, { key: 'c1', kind: 'command', label: 'Run tests', status: 'failed' })];
  const timeline = [
    { kind: 'text', text: 'I will inspect the files.' },
    { kind: 'activity', keys: ['r1', 'r2'] },
    { kind: 'text', text: 'Now running tests.' },
    { kind: 'activity', keys: ['c1'] },
  ];
  const tree = mount({ turn: { ...turn(steps, [{ text: 'Finish work', status: 'in_progress' }]), timeline }, live: true })();
  const flat = text(tree);
  assert.ok(flat.indexOf('I will inspect') < flat.indexOf('Read 2 files'));
  assert.ok(flat.indexOf('Read 2 files') < flat.indexOf('Now running'));
  assert.match(flat, /Run tests · failed/);
  assert.doesNotMatch(flat, /ran 1 command/i);
  assert.ok(flat.indexOf('Finish work') > flat.indexOf('Now running'));
  assert.equal(all(tree, (n) => n.type === 'details').length, 2);
});

test('live activity summary shows what is currently running in plain English instead of command counts', () => {
  const steps = [
    step(1, { key: 'c1', kind: 'command', label: 'Checking git status', status: 'done' }),
    step(2, { key: 'c2', kind: 'command', label: 'Running Rust tests', status: 'running' }),
  ];
  const timeline = [{ kind: 'activity', keys: ['c1', 'c2'] }];
  const tree = mount({ turn: { ...turn(steps, [{ text: 'Keep checklist', status: 'in_progress' }]), timeline }, live: true })();
  const summary = all(tree, (n) => n.type === 'summary')[0];
  assert.equal(summary.props['aria-label'], 'Running Rust tests · 2 steps · working');
  assert.doesNotMatch(text(summary), /command/i);
  assert.equal(all(summary, (n) => n.props?.className === 'work-steps-spinner').length, 1);
  // Checklist remains visible alongside live activity.
  assert.match(text(tree), /Keep checklist/);

  // Completed multi-command block stays concise without repeating every row name or saying "ran N commands".
  const doneSteps = [
    step(1, { key: 'c1', kind: 'command', label: 'Checking git status', status: 'done' }),
    step(2, { key: 'c2', kind: 'command', label: 'Running Rust tests', status: 'done' }),
  ];
  const doneTree = mount({ turn: { ...turn(doneSteps), timeline }, live: true })();
  const doneSummary = all(doneTree, (n) => n.type === 'summary')[0];
  assert.equal(doneSummary.props['aria-label'], '2 steps done');
  assert.doesNotMatch(text(doneSummary), /command/i);
  assert.equal(all(doneSummary, (n) => n.props?.className === 'work-steps-spinner').length, 0);

  // Completed multi-command block with a failure still surfaces the failure count.
  const failedDoneSteps = [
    step(1, { key: 'c1', kind: 'command', label: 'Checking git status', status: 'done' }),
    step(2, { key: 'c2', kind: 'command', label: 'Running Rust tests', status: 'failed' }),
  ];
  const failedDoneTree = mount({ turn: { ...turn(failedDoneSteps), timeline }, live: true })();
  assert.equal(all(failedDoneTree, (n) => n.type === 'summary')[0].props['aria-label'], '2 steps · 1 failed');

  // Running helper shows its active child step.
  const helperSteps = [
    step(1, { key: 'h1', kind: 'helper', label: 'Codebase Researcher', status: 'running' }),
    step(2, { key: 'r1', parent: 'h1', kind: 'read', label: 'Reading WorkSteps.tsx', status: 'running' }),
  ];
  const helperTree = mount({ turn: { ...turn(helperSteps), timeline: [{ kind: 'activity', keys: ['h1'] }] }, live: true })();
  assert.equal(all(helperTree, (n) => n.type === 'summary')[0].props['aria-label'], 'Codebase Researcher: Reading WorkSteps.tsx · working');
});

test('desktop liveWindow anchors newest steps at the bottom, keeps checklist above, and expands on row click', () => {
  const steps = [
    step(1, { key: 's1', label: 'Checked git status', status: 'done', detail: 'git status --short' }),
    step(2, { key: 's2', label: 'Read login test', status: 'done', detail: 'cat login.rs' }),
    step(3, { key: 's3', label: 'Found failing fixture', status: 'done', detail: 'rg login' }),
    step(4, { key: 's4', label: 'Updated fixture', status: 'done', detail: 'apply_patch users.json' }),
    step(5, { key: 's5', label: 'Re-running login tests', status: 'running', detail: 'cargo test login' }),
  ];
  const todo = [
    { text: 'Find the failing test', status: 'completed' },
    { text: 'Fix the stale fixture', status: 'in_progress' },
  ];
  const timeline = [
    { kind: 'text', text: 'Running the suite now.' },
    { kind: 'activity', keys: ['s1', 's2', 's3', 's4', 's5'] },
  ];
  const render = mount({ turn: { ...turn(steps, todo), timeline }, live: true, liveWindow: true });
  let tree = render();

  // Leading text -> checklist -> fixed-height live window (no <details> wrapper for the live group).
  assert.equal(all(tree, (n) => n.type === 'details').length, 0);
  const flat = text(tree);
  assert.ok(flat.indexOf('Running the suite now.') < flat.indexOf('Fix the stale fixture'));
  assert.ok(flat.indexOf('Fix the stale fixture') < flat.indexOf('Activity'));
  assert.match(flat, /4 done/);

  // Window shows the latest 4 rows with newest at the bottom and soft top-edge clipping.
  const win = all(tree, (n) => n.type === 'ul' && n.props.className?.includes('work-steps-window'))[0];
  assert.ok(win);
  assert.ok(win.props.className.includes('work-steps-window-clipped'));
  assert.ok(!win.props.className.includes('work-steps-window-inspecting'));
  const visibleRows = rows(win);
  assert.equal(visibleRows.length, 4);
  assert.deepEqual(
    visibleRows.map((r) => text(all(r, (n) => n.props?.className === 'work-steps-label')[0])),
    ['Read login test', 'Found failing fixture', 'Updated fixture', 'Re-running login tests'],
  );
  // Done rows show ✓ and the running bottom row shows the spinner.
  assert.equal(all(visibleRows[0], (n) => n.props?.className === 'work-steps-done-mark').length, 1);
  assert.equal(all(visibleRows[3], (n) => n.props?.className === 'work-steps-spinner').length, 1);

  // Clicking a row switches the window into inspecting mode and reveals the raw command; clicking again folds back.
  visibleRows[3].props.onClick();
  tree = render();
  const openWin = all(tree, (n) => n.type === 'ul' && n.props.className?.includes('work-steps-window'))[0];
  assert.ok(openWin.props.className.includes('work-steps-window-inspecting'));
  assert.ok(!openWin.props.className.includes('work-steps-window-clipped'));
  assert.match(text(openWin), /cargo test login/);

  rows(openWin)[3].props.onClick();
  tree = render();
  const closedWin = all(tree, (n) => n.type === 'ul' && n.props.className?.includes('work-steps-window'))[0];
  assert.ok(!closedWin.props.className.includes('work-steps-window-inspecting'));
  assert.ok(closedWin.props.className.includes('work-steps-window-clipped'));

  // "Show all" opens all 5 rows; "Show recent" returns to the fixed 4-row window.
  button(tree, 'Show all').props.onClick();
  tree = render();
  assert.equal(rows(tree).length, 5);
  button(tree, 'Show recent').props.onClick();
  tree = render();
  assert.equal(rows(tree).length, 4);
});

test('desktop liveWindow folds earlier activity groups and keeps trailing activity pinned between steps', () => {
  const steps = [
    step(1, { key: 'a1', label: 'Checked git status', status: 'done' }),
    step(2, { key: 'a2', label: 'Read README.md', status: 'done' }),
    step(3, { key: 'b1', label: 'Running Rust tests', status: 'done' }),
  ];
  const timeline = [
    { kind: 'activity', keys: ['a1', 'a2'] },
    { kind: 'text', text: 'Checking tests next.' },
    { kind: 'activity', keys: ['b1'] },
  ];
  const liveTurn = { ...turn(steps), timeline };
  assert.equal(model.hasLiveActivityWindow(liveTurn), true);

  const tree = mount({ turn: liveTurn, live: true, liveWindow: true })();
  // Earlier activity folds into a compact details summary ("2 steps done"); trailing group stays in the live window.
  const summaries = all(tree, (n) => n.type === 'summary');
  assert.equal(summaries.length, 1);
  assert.equal(summaries[0].props['aria-label'], '2 steps done');
  const win = all(tree, (n) => n.type === 'ul' && n.props.className?.includes('work-steps-window'))[0];
  assert.ok(win);
  assert.equal(rows(win).length, 1);

  // Once text follows finished activity, hasLiveActivityWindow turns false so working-line can show "Writing".
  const writingTurn = { ...turn(steps), timeline: [...timeline, { kind: 'text', text: 'All tests pass.' }] };
  assert.equal(model.hasLiveActivityWindow(writingTurn), false);
});

test('currentActivityLabel picks the active plain-English task for live status lines', () => {
  const runningTurn = turn([
    step(1, { key: 'c1', kind: 'command', label: 'Checking git status', status: 'done' }),
    step(2, { key: 'c2', kind: 'command', label: 'Typechecking TypeScript', status: 'running' }),
  ]);
  assert.equal(model.currentActivityLabel(runningTurn, ['old'], 'tool'), 'Typechecking TypeScript');
  assert.equal(model.currentActivityLabel(runningTurn, ['old'], 'thinking'), 'Typechecking TypeScript');
  assert.equal(model.currentActivityLabel(runningTurn, ['old'], 'writing'), null);

  // When structured steps are all finished, do not linger on stale activity text.
  const finishedTurn = turn([step(1, { key: 'c1', kind: 'command', label: 'Checking git status', status: 'done' })]);
  assert.equal(model.currentActivityLabel(finishedTurn, ['Checking git status'], 'tool'), null);

  // Legacy turns without structured steps use the latest non-approval activity string.
  assert.equal(model.currentActivityLabel(model.emptyTurnSteps, ['Checking git status'], 'tool'), 'Checking git status');
  assert.equal(model.currentActivityLabel(model.emptyTurnSteps, ['Waiting for approval: git push'], 'tool'), null);

  // Running helper includes its running child label.
  const helperTurn = turn([
    step(1, { key: 'h1', kind: 'helper', label: 'Reviewer', status: 'running' }),
    step(2, { key: 'c1', parent: 'h1', kind: 'command', label: 'Running Rust tests', status: 'running' }),
  ]);
  assert.equal(model.currentActivityLabel(helperTurn, [], 'tool'), 'Reviewer: Running Rust tests');
});

test('initiallyOpen shows every row', () => {
  const tree = mount({ turn: turn(Array.from({ length: 10 }, (_, i) => step(i + 1))), live: false, initiallyOpen: true })();
  assert.equal(rows(tree).length, 10);
});

test('a phone can show more rows', () => {
  const tree = mount({ turn: turn(Array.from({ length: 10 }, (_, i) => step(i + 1))), live: true, maxShown: 6 })();
  assert.equal(rows(tree).length, 6);
  assert.ok(button(tree, '4 earlier steps'));
});

test('durations read compactly', () => {
  const { formatDuration } = new Function('React', 'useLayoutEffect', 'useRef', 'useState', 'liveWindowTimelineIndex', 'stepTree', 'stepsCountLabel', `${compiled}\nreturn { formatDuration };`)(
    React, () => {}, (v) => ({ current: v }), () => [], model.liveWindowTimelineIndex, model.stepTree, model.stepsCountLabel,
  );
  assert.deepEqual([400, 12_000, 65_000, 9_960, 59_700].map(formatDuration), ['0.4s', '12s', '1m 05s', '10s', '1m 00s']);
});

/** Mounts SavedSteps (the "83 steps" line) the same way. */
function mountSaved(props) {
  const slots = [];
  let at = 0;
  const useState = (initial) => {
    const i = at++;
    if (!(i in slots)) slots[i] = typeof initial === 'function' ? initial() : initial;
    return [slots[i], (value) => { slots[i] = typeof value === 'function' ? value(slots[i]) : value; }];
  };
  const useRef = (initial) => {
    const i = at++;
    if (!(i in slots)) slots[i] = { current: initial };
    return slots[i];
  };
  const useLayoutEffect = () => {};
  // A nested component is expanded in place, sharing the hook slots.
  const Nested = { createElement: (type, p, ...kids) => (typeof type === 'function' ? type(p ?? {}) : React.createElement(type, p, ...kids)) };
  const { SavedSteps } = new Function('React', 'useLayoutEffect', 'useRef', 'useState', 'liveWindowTimelineIndex', 'stepTree', 'stepsCountLabel', `${compiled}\nreturn { SavedSteps };`)(
    Nested, useLayoutEffect, useRef, useState, model.liveWindowTimelineIndex, model.stepTree, model.stepsCountLabel,
  );
  return () => { at = 0; return SavedSteps(props); };
}
const reply = (extra = {}) => ({ by: 'bot', seq: 7, steps: [step(1), step(2)], todo: [], dropped: 0, ...extra });
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

test('a saved reply shows "83 steps", loads nothing until clicked, loads once, and folds on a second click', async () => {
  let calls = 0;
  const render = mountSaved({ count: 83, load: async () => { calls++; return reply(); } });
  let tree = render();
  assert.equal(text(button(tree, '83 steps')), '83 steps');
  assert.equal(calls, 0);
  assert.equal(rows(tree).length, 0);
  button(tree, '83 steps').props.onClick();
  tree = render();
  assert.match(text(tree), /Loading steps…/);
  await settle();
  tree = render();
  assert.equal(calls, 1);
  assert.equal(rows(tree).length, 2);
  assert.ok(!text(tree).includes('Loading steps'));
  button(tree, '83 steps').props.onClick();
  tree = render();
  assert.equal(rows(tree).length, 0);
  assert.equal(calls, 1);
  button(tree, '83 steps').props.onClick();
  assert.equal(rows(render()).length, 2);
  assert.equal(calls, 1);
});

test('one step reads "1 step"; a cached reply opens without a call', () => {
  let calls = 0;
  const render = mountSaved({ count: 1, cached: reply(), load: async () => { calls++; return null; } });
  button(render(), '1 step').props.onClick();
  assert.equal(rows(render()).length, 2);
  assert.equal(calls, 0);
});

test('a failed or empty load says the steps are not available', async () => {
  for (const load of [async () => null, async () => { throw new Error('boom'); }]) {
    const render = mountSaved({ count: 5, load });
    button(render(), '5 steps').props.onClick();
    await settle();
    assert.match(text(render()), /Steps aren't available for this reply\./);
  }
});

test('dropped steps are counted quietly after the list', async () => {
  const render = mountSaved({ count: 9, load: async () => reply({ dropped: 12 }) });
  button(render(), '9 steps').props.onClick();
  await settle();
  const tree = render();
  assert.match(text(tree), /12 more steps weren't kept/);
  const none = mountSaved({ count: 9, cached: reply() });
  button(none(), '9 steps').props.onClick();
  assert.ok(!text(none()).includes("weren't kept"));
});

test('saved ordered rendering shows the final text once and keeps preceding timeline text', async () => {
  const timeline = [{ kind: 'text', text: 'Planning.' }, { kind: 'activity', keys: ['s1'] }, { kind: 'text', text: 'Done.' }];
  const render = mountSaved({ count: 2, finalText: 'Done.', cached: reply({ timeline }), load: async () => null });
  const tree = render();
  assert.equal(all(tree, (n) => n.type === 'div' && n.props.className === 'work-steps-saved-final').length, 1);
  button(tree, '2 steps').props.onClick();
  const opened = render();
  assert.equal(text(opened).split('Done.').length - 1, 1);
  assert.match(text(opened), /Planning\./);
});

test('saved reconciliation keeps the last segment when it matches and drops ambiguous timeline text', async () => {
  const combined = mountSaved({ count: 2, finalText: 'A B', cached: reply({ timeline: [{ kind: 'text', text: 'A ' }, { kind: 'activity', keys: ['s1'] }, { kind: 'text', text: 'B' }] }), load: async () => null });
  button(combined(), '2 steps').props.onClick();
  assert.equal(text(combined()).split('A ').length - 1, 1);
  assert.equal(all(combined(), n => n.props.className === 'work-steps-saved-final').map(text).join(''), 'B');
  assert.match(text(combined()), /A /);
  const mismatch = mountSaved({ count: 2, finalText: 'Answer', cached: reply({ timeline: [{ kind: 'text', text: 'Answer draft' }, { kind: 'activity', keys: ['s1'] }] }), load: async () => null });
  button(mismatch(), '2 steps').props.onClick();
  assert.equal(text(mismatch()).split('Answer').length - 1, 1);
});

test('saved checklist-only progress uses the completed summary label', async () => {
  const render = mountSaved({ count: 0, todoCount: 3, todoCompleted: 2, cached: reply({ steps: [], todo: [{ text: 'one', status: 'completed' }] }), load: async () => null });
  const tree = render();
  assert.equal(text(button(tree, '2 of 3 steps completed')), '2 of 3 steps completed');
  button(tree, '2 of 3 steps completed').props.onClick();
  assert.match(text(render()), /one/);
});

test('the index loader coalesces, shuts off for an unknown command, and retries after other errors', async () => {
  const indexOf = (n) => ({ version: 1, replies: { 3: { by: 'bot', count: n, helpers: 0, offset: 0, len: 1 } } });
  // Coalescing: three requests while one is in flight make exactly one more call.
  let calls = 0;
  let release;
  const seen = [];
  const loader = model.createStepsIndexLoader(() => { calls++; return calls === 1 ? new Promise((r) => { release = () => r(indexOf(1)); }) : Promise.resolve(indexOf(calls)); }, (i) => seen.push(i));
  const first = loader.refresh();
  loader.refresh(); loader.refresh(); loader.refresh();
  assert.equal(calls, 1);
  release();
  await first;
  assert.equal(calls, 2);
  assert.equal(seen.at(-1).replies[3].count, 2);
  // Unknown command: no line, never called again.
  let unknownCalls = 0;
  const old = model.createStepsIndexLoader(async () => { unknownCalls++; throw new Error('unknown variant `room_steps`'); }, (i) => seen.push(i));
  await old.refresh();
  await old.refresh();
  assert.equal(unknownCalls, 1);
  assert.equal(old.unsupported(), true);
  assert.equal(seen.at(-1), null);
  // Other errors: no line now, retried on the next refresh.
  let tries = 0;
  const flaky = model.createStepsIndexLoader(async () => { if (tries++ === 0) throw new Error('offline'); return indexOf(4); }, (i) => seen.push(i));
  await flaky.refresh();
  assert.equal(seen.at(-1), null);
  await flaky.refresh();
  assert.equal(seen.at(-1).replies[3].count, 4);
  assert.equal(flaky.unsupported(), false);
});

test('an opened saved reply lists every step with no "Show fewer"', () => {
  const render = mountSaved({ count: 10, cached: reply({ steps: Array.from({ length: 10 }, (_, i) => step(i + 1)) }), load: async () => null });
  button(render(), '10 steps').props.onClick();
  const tree = render();
  assert.equal(rows(tree).length, 10);
  assert.ok(!buttons(tree).some((b) => /Show fewer|earlier/.test(text(b))));
});

test('an index of null (or one without the reply, or a zero count) shows no line', () => {
  const entry = { by: 'bot', count: 83, helpers: 0, offset: 0, len: 1 };
  assert.equal(model.savedEntry(null, 7), null);
  assert.equal(model.savedEntry({ version: 1, replies: { 3: entry } }, 7), null);
  assert.equal(model.savedEntry({ version: 1, replies: { 7: { ...entry, count: 0 } } }, 7), null);
  assert.equal(model.savedEntry({ version: 1, replies: { 7: entry } }, 7).count, 83);
});

test('dropStepsFrom forgets loaded steps and index entries from the cut seq up', () => {
  const entry = { by: 'bot', count: 3, helpers: 0, offset: 0, len: 1 };
  const index = { version: 1, replies: { 2: entry, 5: entry, 9: entry } };
  const cache = new Map([[2, reply({ seq: 2 })], [5, reply({ seq: 5 })], [9, reply({ seq: 9 })]]);
  const next = model.dropStepsFrom(index, cache, 5);
  assert.deepEqual(Object.keys(next.replies), ['2']);
  assert.deepEqual([...cache.keys()], [2]);
  assert.deepEqual(Object.keys(index.replies), ['2', '5', '9']);
  const cleared = new Map([[0, reply()]]);
  assert.equal(model.dropStepsFrom(null, cleared, 0), null);
  assert.equal(cleared.size, 0);
  assert.deepEqual(model.dropStepsFrom(index, new Map(), 0).replies, {});
});

test('ordered activity renders each tool once and hides the legacy row list', () => {
  const steps = [step(1), step(2)];
  const tree = mount({turn: {...turn(steps), timeline: [{kind: 'activity', keys: ['s1', 's2']}]}, live: true})();
  assert.equal(rows(tree).length, 2);
  assert.equal(all(tree, n => n.props['aria-label'] === 'Steps so far').length, 0);
});

test('a running or stopped activity never claims it completed', () => {
  for (const status of ['running', 'stopped']) {
    const tree = mount({turn: {...turn([step(1, {kind: 'other', status})]), timeline: [{kind: 'activity', keys: ['s1']}]}, live: true})();
    const summary = all(tree, n => n.type === 'summary').map(text).join('');
    assert.ok(!summary.includes('Completed'));
    assert.match(summary, new RegExp(status === 'running' ? 'working' : 'stopped', 'i'));
  }
});

test('truncated records without a retained timeline still explain missing progress', () => {
 const tree=mount({turn:{...turn([]),timeline_cut:true,outcome:'passed'},live:false})();
 assert.match(text(tree),/Earlier progress was omitted/);
 assert.match(text(tree),/No reply/);
});

test('an orphan or retained tool without an ordered reference is still inspectable', () => {
 const tree=mount({turn:{...turn([step(1,{parent:'unknown'})]),timeline:[{kind:'text',text:'Working'}]},live:true})();
 assert.equal(rows(tree).length,1);
});
