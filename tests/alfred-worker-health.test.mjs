import test from 'node:test';
import assert from 'node:assert/strict';
import { describeHealth, watchWorkerHealth } from '../src/alfred/workerStatus.ts';

const health = {worker:'ready', provider:'succeeded', lastTickAt:12345, blockedReason:null};
const settle = () => new Promise(resolve => setImmediate(resolve));

test('worker and provider observations are distinct, including missing first tick, pauses and stale ticks', () => {
  assert.match(describeHealth(health), /^Ready · Last check .+ · Latest provider request succeeded$/);
  assert.match(describeHealth({...health, provider:'unverified', worker:'starting', lastTickAt:null}), /Starting · No successful check yet · Provider unverified/);
  assert.match(describeHealth({...health, blockedReason:'paused'}), /Tasks paused/);
  const blocked = describeHealth({...health, blockedReason:'providerPolicyBlocked'});
  assert.match(blocked, /Privacy settings block this provider/);
  assert.doesNotMatch(blocked, /succeeded/);
  assert.match(describeHealth({...health, worker:'stale'}), /Check failed or overdue/);
  assert.match(describeHealth({...health, worker:'unavailable',provider:'unconfigured'}), /Unavailable .*Choose a provider/);
  assert.match(describeHealth({...health, provider:'failed'}), /Latest provider request failed/);
});

test('hidden settings, backgrounding and removal discard in-flight status and stop polling', async t => {
  t.mock.timers.enable({apis:['setTimeout']});
  let intersect, disconnected = false;
  const doc = new EventTarget();
  doc.defaultView = {IntersectionObserver:class {
    constructor(callback) { intersect = isIntersecting => callback([{isIntersecting}]); }
    observe() {}
    disconnect() { disconnected = true; }
  }};
  const requests = [], messages = [];
  const stop = watchWorkerHealth({ownerDocument:doc}, () => new Promise(resolve => requests.push(resolve)), text => messages.push(text));
  assert.equal(requests.length, 0);
  intersect(true);
  intersect(false);
  requests[0](health);
  await settle();
  t.mock.timers.tick(60_000);
  assert.equal(requests.length, 1);
  assert.equal(messages.includes(describeHealth(health)), false);
  intersect(true);
  requests[1](health);
  await settle();
  assert.equal(messages.at(-1), describeHealth(health));
  doc.hidden = true;
  doc.dispatchEvent(new Event('visibilitychange'));
  t.mock.timers.tick(60_000);
  assert.equal(requests.length, 2);
  assert.equal(messages.at(-1), 'Checking…');
  doc.hidden = false;
  doc.dispatchEvent(new Event('visibilitychange'));
  assert.equal(requests.length, 3);
  stop();
  assert.ok(disconnected);
  requests[2](health);
  intersect(true);
  await settle();
  t.mock.timers.tick(60_000);
  assert.equal(messages.at(-1), 'Checking…');
  assert.equal(requests.length, 3);
});

test('timed-out probes retry with a two-call limit and discard late results', async t => {
  t.mock.timers.enable({apis:['setTimeout']});
  const messages = [], requests = [];
  const stop = watchWorkerHealth({ownerDocument:new EventTarget()}, () => new Promise(resolve => requests.push(resolve)), text => messages.push(text));
  requests[0](health);
  await settle();
  assert.equal(messages.at(-1), describeHealth(health));
  t.mock.timers.tick(15_000);
  t.mock.timers.tick(15_000);
  assert.equal(messages.at(-1), 'Status unavailable');
  assert.equal(requests.length, 3);
  requests[2]({...health,provider:'failed'});
  await settle();
  assert.match(messages.at(-1), /Latest provider request failed/);
  requests[1](health);
  await settle();
  assert.match(messages.at(-1), /Latest provider request failed/);
  for (let i = 0; i < 10; i++) t.mock.timers.tick(15_000);
  assert.equal(messages.at(-1), 'Status unavailable');
  assert.equal(requests.length, 5);
  requests[3](health);
  await settle();
  assert.equal(messages.at(-1), 'Status unavailable');
  assert.equal(requests.length, 6);
  requests[5](health);
  await settle();
  assert.equal(messages.at(-1), describeHealth(health));
  stop();
});

test('a rejected probe recovers without leaking an error', async t => {
  t.mock.timers.enable({apis:['setTimeout']});
  let calls = 0;
  const messages = [];
  const stop = watchWorkerHealth({ownerDocument:new EventTarget()}, async () => {
    if (++calls === 1) throw new Error('private provider output');
    return health;
  }, text => messages.push(text));
  await settle();
  assert.equal(messages.at(-1), 'Status unavailable');
  t.mock.timers.tick(15_000);
  await settle();
  assert.equal(messages.at(-1), describeHealth(health));
  stop();
});
