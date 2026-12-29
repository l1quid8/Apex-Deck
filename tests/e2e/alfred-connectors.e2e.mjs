import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { eventually, readAssistant, workspaceFixture } from './workspace-fixture.mjs';

test('Alfred reviews one exact draft across two clients and a restart, then reports a local receipt and keeps chatting', {
  timeout: 90_000, skip: process.platform === 'win32' && 'This fixture uses a Unix socket.',
}, async t => {
  const fields = ['fixture@example.invalid', 'Updated quote', 'Hi Sam,\nThe price is USD 510.'];
  const prompts = [];
  const turn = (tool, argv) => ({ reply: 'CLAIMED REMOTE DELIVERY', task: { tool, argv } });
  let next;
  const f = await workspaceFixture(t, 'ade-connect', { replyForPrompt: prompt => {
    prompts.push(prompt);
    const response = next;
    next = undefined;
    return response ?? 'Unexpected extra model call.';
  } });
  const host = await f.host('owner');
  const folder = path.join(f.root, 'drafts');
  fs.mkdirSync(folder);
  const { id: assistantId } = await host.client.call('personal_create', {
    name: 'Alfred', folder, profile: { ...f.profile, access: 'ask' },
  });
  await host.client.call('personal_configure', {
    assistantId, settings: { modes: { read: 'ask', write: 'ask', send: 'ask', spend: 'ask' } },
  });
  const wait = (label, ready) => eventually(label, async () => {
    const a = await readAssistant(host, assistantId);
    return ready(a) ? a : null;
  });
  const ask = (client, requestId, text) => client.call('personal_send', { assistantId, requestId, text });
  const answer = (client, requestId, task, approve) => client.call('personal_decide', {
    assistantId, requestId, decisionId: task.decision.id, paramsHash: task.decision.paramsHash, approve,
  });
  const mac = host.client;
  let phone = await host.connect();
  assert.notEqual(mac, phone);
  next = turn('sandbox.draft', fields);
  await ask(mac, 'mac:draft', 'Draft the quote for the sandbox.');
  const draft = (await wait('draft for review', a => a.tasks[0]?.status === 'needsYou')).tasks[0];
  assert.deepEqual(draft.operation.argv, fields);
  assert.ok(draft.decision.prompt.endsWith(fields[2]));
  assert.match(prompts[0], /sandbox\.draft/);
  await answer(phone, 'phone:save', draft, true);
  const saved = await wait('draft saved', a => a.tasks[0]?.status === 'done');
  assert.equal(saved.tasks[0].receipts[0].phase, 'verified');
  assert.equal(saved.sandboxMailReceipts, undefined);
  next = turn('sandbox.send', [draft.id]);
  await ask(phone, 'phone:send', 'Send the saved quote only to the local sandbox.');
  const declined = (await wait('send for review', a => a.tasks[1]?.status === 'needsYou')).tasks[1];
  assert.match(prompts[1], /sandbox\.send/);
  assert.ok(prompts[1].includes(draft.id));
  await answer(mac, 'mac:decline', declined, false);
  const no = await wait('declined', a => a.tasks[1]?.status === 'cancelled');
  assert.equal(no.sandboxMailReceipts, undefined);
  next = turn('sandbox.send', [draft.id]);
  await ask(mac, 'mac:again', 'Review the saved quote again.');
  const held = (await wait('fresh review', a => a.tasks[2]?.status === 'needsYou')).tasks[2];
  assert.notEqual(held.decision.id, declined.decision.id);
  assert.ok(fields.every(field => held.decision.prompt.includes(field)));
  assert.ok(held.decision.prompt.endsWith(fields[2]));
  assert.deepEqual(held.operation.argv, [draft.id, ...fields]);
  await host.stop();
  await host.start();
  const desktop = host.client;
  phone = await host.connect();
  const decisions = await Promise.allSettled([
    answer(phone, 'phone:allow', held, true),
    answer(desktop, 'mac:allow', held, true),
  ]);
  assert.ok(decisions.some(result => result.status === 'fulfilled'));
  const sent = await wait('verified sandbox copy', a => a.tasks[2]?.status === 'done');
  assert.equal(sent.tasks[2].receipts.length, 1);
  const receipt = sent.tasks[2].receipts[0];
  assert.equal(receipt.phase, 'verified');
  assert.match(receipt.outputExcerpt, /No external email was sent/);
  assert.equal(sent.sandboxMailReceipts[draft.id].opId, receipt.opId);
  assert.equal(sent.sandboxMailReceipts[draft.id].paramsHash, held.decision.paramsHash);
  assert.ok(!sent.messages.some(m => m.text.includes('CLAIMED REMOTE DELIVERY')));
  await host.stop();
  await host.start();
  next = turn('sandbox.send', [draft.id]);
  await ask(host.client, 'mac:duplicate', 'Send the same local copy again.');
  await wait('duplicate prevented', a => a.messages.some(m => m.text.includes('already accepted')));
  next = 'Vienna.';
  const chat = await ask(await host.connect(), 'phone:chat', "What's the capital of Austria?");
  const final = await wait('normal reply', a => a.messages.some(m => m.text === 'Vienna.' && m.eventId === chat.eventId));
  assert.deepEqual(final.sandboxMailReceipts, sent.sandboxMailReceipts);
  assert.equal(Object.keys(final.sandboxMailReceipts).length, 1);
  assert.equal(final.tasks.length, 3);
  assert.deepEqual(final.tasks[2].receipts, [receipt]);
  assert.equal(prompts.length, 5);
});
