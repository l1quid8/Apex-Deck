import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import http from 'node:http';
import { workspaceFixture, eventually, readAssistant } from './workspace-fixture.mjs';
import { checkedDecision, checkedCancellation, cancellationPending } from '../../src/alfred/taskControls.ts';

async function model(t) {
  const calls = [];
  const replies = [
    { reply: "I'll check the quote.", task: { goal: 'Read quote', argv: ['cat', 'quote.txt'] },
      helpers: [{ assignment: 'What is a 10% discount on USD 500?' }] },
    'A 10% discount on USD 500 is USD 50.',
    { reply: 'Vienna.' },
    { reply: 'The USD 510 quote exceeds the USD 50 discount by USD 460.' },
    { reply: "I'll wait and check.", task: { goal: 'Wait briefly', argv: ['sleep', '30'] },
      helpers: [{ assignment: 'What is two plus two?' }] },
    'Four.',
  ];
  const server = http.createServer(async (request, response) => {
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    if (request.method !== 'POST') { response.end('{"data":[{"id":"fixture-text","object":"model"}]}'); return; }
    const reply = replies[calls.length] ?? { reply: 'Unexpected extra model call.' };
    calls.push(Buffer.concat(chunks).toString('utf8'));
    const content = typeof reply === 'string' ? reply : JSON.stringify(reply);
    const delta = { choices: [{ delta: { content } }], usage: { prompt_tokens: 1, completion_tokens: 1 } };
    response.setHeader('Content-Type', 'text/event-stream');
    response.end('data: ' + JSON.stringify(delta) + '\n\ndata: [DONE]\n\n');
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => server.close(resolve)));
  return { calls, base_url: 'http://127.0.0.1:' + server.address().port + '/v1' };
}

test('two Alfred clients share one decision and answer through restart, then confirm a running task stopped', {
  timeout: 90_000, skip: process.platform === 'win32' && 'This fixture uses a Unix socket and POSIX cat and sleep.',
}, async t => {
  const { calls, base_url } = await model(t);
  const f = await workspaceFixture(t, 'ade-long');
  const host = await f.host('owner');
  const folder = path.join(f.root, 'project');
  fs.mkdirSync(folder);
  fs.writeFileSync(path.join(folder, 'quote.txt'), 'USD 510');
  const profile = { ...f.profile, access: 'ask', backend: { ...f.profile.backend, base_url } };
  const { id: assistantId } = await host.client.call('personal_create', { name: 'Alfred', folder, profile });
  await host.client.call('personal_configure', {
    assistantId, settings: { modes: { read: 'ask', write: 'ask', send: 'ask', spend: 'ask' } },
  });
  const wait = (label, ready) => eventually(label, async () => {
    const a = await readAssistant(host, assistantId);
    return ready(a) ? a : null;
  });
  const send = (client, requestId, text) => client.call('personal_send', { assistantId, requestId, text });
  const approve = (client, requestId, record, task) => client.call('personal_decide_checked', {
    assistantId, requestId, ...checkedDecision(record, task.decision.id, task.decision.paramsHash, true),
  });
  let mac = host.client, phone = await host.connect();
  const source = await send(mac, 'mac:source', 'Read quote.txt and calculate a 10% discount on USD 500.');
  const held = await wait('held quote and finished helper', a =>
    a.tasks[0]?.status === 'needsYou' && a.tasks[1]?.status === 'done' && a.tasks[2]?.kind === 'goal');
  const [command, helper, goal] = held.tasks;
  assert.equal(command.parent, goal.id);
  assert.equal(helper.parent, goal.id);
  assert.equal(goal.fromEvent, source.eventId);
  const question = await send(phone, 'phone:question', "What's the capital of Austria?");
  await wait('unrelated reply', a => a.messages.some(m => m.text === 'Vienna.' && m.eventId === question.eventId));
  assert.equal(calls.length, 3);

  await host.stop();
  await host.start();
  mac = host.client;
  phone = await host.connect();
  const responses = await Promise.allSettled([
    approve(mac, 'mac:yes', held, command),
    approve(phone, 'phone:yes', held, command),
  ]);
  assert.equal(responses.filter(r => r.status === 'fulfilled').length, 1);
  assert.match(responses.find(r => r.status === 'rejected').reason.message, /already answered|changed/);
  const done = await wait('one final response', a => a.tasks[2]?.status === 'done');
  const finals = a => a.messages.filter(m => m.taskId === goal.id && m.eventId === source.eventId && m.role === 'assistant');
  assert.equal(finals(done).length, 1);
  assert.match(finals(done)[0].text, /USD 460/);
  assert.equal(done.tasks[0].receipts.length, 1);
  assert.equal(done.tasks[0].receipts[0].phase, 'verified');
  assert.ok(calls[3].includes('USD 510') && calls[3].includes('USD 50'));
  assert.ok(!calls[3].includes('Vienna.'));
  assert.equal(calls.length, 4);

  await host.stop();
  await host.start();
  mac = host.client;
  phone = await host.connect();
  assert.equal(finals(await readAssistant(host, assistantId)).length, 1);
  const replay = await approve(mac, responses[0].status === 'fulfilled' ? 'mac:yes' : 'phone:yes', held, command);
  assert.equal(replay.duplicate, true);
  await send(mac, 'mac:second', 'Wait thirty seconds and calculate two plus two.');
  const next = await wait('new independent pair', a =>
    a.tasks[3]?.status === 'needsYou' && a.tasks[4]?.status === 'done' && a.tasks[5]?.kind === 'goal');
  await approve(phone, 'phone:start', next, next.tasks[3]);
  const running = await wait('command started', a => a.tasks[3].status === 'running' && a.tasks[3].receipts[0]?.process);
  const { assistant: pending } = await mac.call('personal_cancel_checked', {
    assistantId, requestId: 'mac:cancel', ...checkedCancellation(running, running.tasks[5].id),
  });
  assert.ok(cancellationPending(pending.tasks[5], pending.tasks));
  const ended = await wait('acknowledged stop', a =>
    a.tasks[5].status === 'cancelled' && !cancellationPending(a.tasks[5], a.tasks));
  assert.equal(ended.tasks[3].receipts.length, 1);
  const result = ended.tasks[3].receipts[0];
  assert.equal(result.phase, 'failed');
  assert.match(result.note, /stopped.*cancelled/i);
  assert.ok(result.finishedAt);
  assert.equal(ended.tasks[4].status, 'done');
  assert.equal(ended.messages.filter(m => m.taskId === ended.tasks[5].id && m.role === 'assistant').length, 0);
  assert.equal(finals(ended).length, 1);
  assert.equal(calls.length, 6);
});
