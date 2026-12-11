import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const phoneSource = readFileSync(new URL('../src/phone/PhoneApp.tsx', import.meta.url), 'utf8');
const projectsSource = readFileSync(new URL('../src/AssistantProjects.tsx', import.meta.url), 'utf8');

test('phone Alfred chat removes inline Delegate a task fallback while keeping menu Tasks navigation and the Tasks screen Delegate button', () => {
  const start = phoneSource.indexOf('<ApexAgentAll');
  assert.ok(start > 0);
  const props = phoneSource.slice(start, start + 4000);
  assert.doesNotMatch(props, /\bonDelegateTask\b/);
  assert.match(props, /phoneTasks=\{\{ count: waitingTaskCount, onOpen: \(\) => \{ tasksReturn\.current = "alfred"; setOpenId\(null\); setTab\("tasks"\); \} \}\}/);
  assert.match(projectsSource, />Delegate a task</);
});
