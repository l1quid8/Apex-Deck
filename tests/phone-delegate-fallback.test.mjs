import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const source = readFileSync(new URL('../src/phone/PhoneApp.tsx', import.meta.url), 'utf8');

test('the phone Alfred conversation wires Delegate a task to the Tasks tab', () => {
  const start = source.indexOf('<ApexAgentAll');
  assert.ok(start > 0);
  const props = source.slice(start, start + 4000);
  assert.match(props, /onDelegateTask=\{\(\) => \{ tasksReturn\.current = "alfred"; setOpenId\(null\); setTab\("tasks"\); \}\}/);
});
