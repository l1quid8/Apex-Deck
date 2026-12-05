import test from 'node:test';
import assert from 'node:assert/strict';
import { costDays, costProvider } from '../src/phone/alfredCosts.ts';

test('cost provider comes from the endpoint host, never the raw endpoint', () => {
  assert.equal(costProvider('https://api.anthropic.com/v1/messages'), 'Anthropic');
  assert.equal(costProvider('api.openai.com'), 'OpenAI');
  assert.equal(costProvider('http://127.0.0.1:8765/v1'), 'This computer');
  assert.equal(costProvider('https://l1.example.ts.net:9443/v1'), 'l1.example.ts.net');
  assert.equal(costProvider(''), 'Unknown provider');
});

test('unknown-cost entries fold into one count per day; days and entries are newest first', () => {
  const day1 = new Date(2026, 11, 4, 10).getTime();
  const day2 = new Date(2026, 11, 5, 9).getTime();
  const entry = (at, source, micros) => ({ at, purpose: 'reply', kind: 'text', source, micros, bytesOut: 10, endpoint: 'api.anthropic.com' });
  const days = costDays([entry(day1, 'unknown'), entry(day2, 'reported', 101100), entry(day2 + 1000, 'unknown'), entry(day2 + 2000, 'unknown'), entry(day1 + 5, 'estimated', 2000)]);
  assert.equal(days.length, 2);
  assert.equal(days[0].unknown, 2);
  assert.deepEqual(days[0].priced.map(e => e.source), ['reported']);
  assert.equal(days[1].unknown, 1);
  assert.deepEqual(days[1].priced.map(e => e.source), ['estimated']);
});
