import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const phoneSource = readFileSync(new URL('../src/phone/PhoneApp.tsx', import.meta.url), 'utf8');

test('Alfred on the phone keeps project handoffs inside the conversation', () => {
  const start = phoneSource.indexOf('<ApexAgentAll');
  assert.ok(start > 0);
  const props = phoneSource.slice(start, start + 4000);
  assert.doesNotMatch(props, /\bonDelegateTask\b/);
  assert.doesNotMatch(phoneSource, /\bphoneTasks=|tasksReturn|<PhoneTasks\b|<WorkspaceTaskDetails\b/);
  assert.match(props, /delegatedTasks=\{handoffTasks\}/);
});
