import test from 'node:test';
import assert from 'node:assert/strict';
import { assistantConversationMessages, retainedConversationMessages } from '../src/assistantConversation.ts';

const receipt = { opId:'op-1', phase:'verified', exitCode:0, outputExcerpt:'Thread renamed.', rerunAfterRestart:false, startedAt:5, finishedAt:9 };
const task = { id:'task', goal:'Rename this chat', status:'done', completionCriteria:[], targetHost:'host', updatedAt:9, operation:{tool:'room.rename',host:'host',cwd:'/project',argv:['thread','Review']}, receipts:[receipt] };
const result = { id:'result', role:'assistant', kind:'result', text:'room.rename exited with 0.', at:9, taskId:'task' };
const update = { id:'update', role:'system', kind:'update', text:'Running without asking.', at:3, taskId:'task' };

test('native outcomes use verified operation metadata instead of executing receipts or restating an unproved goal', () => {
  const cases = [
    ['room.create',['thread','created-id','Planning'],'Created the chat “Planning”.'],
    ['room.rename',['thread','Review'],'Renamed the chat to “Review”.'],
    ['room.addParticipant',['thread','participant-id'],'Added the participant to the chat.'],
    ['room.removeParticipant',['thread','participant-id'],'Removed the participant from the chat.'],
    ['room.send',['thread','participant-id','Hello'],'Sent the message to the chat.'],
    ['room.assign',['thread','participant-id','Hello'],'Sent the message to the chat.'],
    ['room.resume',['thread','participant-id'],'Sent the message to the chat.'],
    ['room.read',['thread'],'Read the chat. Its saved messages are in Tasks.'],
    ['room.readFile',['thread','notes.md'],'Read the file. Its contents are in Tasks.'],
  ];
  for (const [tool,argv,want] of cases) {
    const [message] = assistantConversationMessages([update,result],[{...task,operation:{...task.operation,tool,argv}}]);
    assert.equal(message.text,want,tool);
    assert.equal(message.role,'assistant');
    assert.equal(message.taskProblem,undefined);
  }
});

test('a stale done status cannot convert the latest failed, uncertain, attempted or nonzero receipt into success', () => {
  for (const latest of [{...receipt,phase:'failed'}, {...receipt,phase:'uncertain'}, {...receipt,phase:'attempted'}, {...receipt,exitCode:1}]) {
    const [message] = assistantConversationMessages([update,result],[{...task,receipts:[receipt,latest]}]);
    assert.equal(message.taskProblem,true);
    assert.match(message.text,/couldn’t verify/);
    assert.doesNotMatch(message.text,/Renamed/);
  }
});

test('queued and running actions leave ordinary conversation intact without approval acknowledgements', () => {
  const chat = {id:'chat',role:'assistant',kind:'chat',text:'What would you like to do next?',at:4};
  for (const status of ['queued','running','waiting','cancelled']) {
    assert.deepEqual(assistantConversationMessages([update,chat],[{...task,status,receipts:[]}]),[chat]);
  }
});

test('helper reports remain conversational and a helper failure remains actionable', () => {
  const report = {...result,kind:'helper',text:'Found three useful options.'};
  assert.deepEqual(assistantConversationMessages([update,report],[{...task,kind:'helper'}]),[report]);
  const [failure] = assistantConversationMessages([update],[{...task,kind:'helper',status:'failed',receipts:[{...receipt,phase:'failed',note:'The provider is unavailable.'}]}]);
  assert.equal(failure?.taskProblem,true);
  assert.equal(failure?.text,'The provider is unavailable.');
});

test('an automatic helper failure is surfaced even when the host emitted no task-linked message', () => {
  const dispatched = {id:'helpers',role:'system',kind:'update',text:'Sent helpers to look into this.',at:3,eventId:'source'};
  const messages = assistantConversationMessages([dispatched],[{...task,fromEvent:'source',kind:'helper',status:'failed',receipts:[{...receipt,phase:'failed',note:'The provider is unavailable.'}]}]);
  assert.equal(messages.length,2);
  assert.equal(messages[1].taskProblem,true);
  assert.equal(messages[1].taskId,'task');
  assert.equal(messages[1].text,'The provider is unavailable.');
});

test('Clear keeps failures from an earlier source event out of the new conversation', () => {
  const oldRequest={id:'old-request',role:'human',kind:'chat',text:'Research this.',at:2,eventId:'source'};
  const newRequest={id:'new-request',role:'human',kind:'chat',text:'Start something else.',at:6,eventId:'new-source'};
  const failed={...task,fromEvent:'source',kind:'helper',status:'failed',receipts:[{...receipt,phase:'failed',note:'The provider is unavailable.'}]};
  assert.deepEqual(assistantConversationMessages([oldRequest,newRequest],[failed],5),[oldRequest,newRequest]);
});

test('approved hand-off, spend and computer permission tasks settle without execution receipts or false failure messages', () => {
  for (const [kind,tool] of [['handOff','host.command'],['spend','model.reply'],['approve','computer.reply']]) {
    const settled={...task,operation:{...task.operation,tool},decision:{id:'approval',kind,status:'approved',paramsHash:'hash',prompt:'Allow this?',openedAt:2},receipts:[]};
    assert.deepEqual(assistantConversationMessages([update],[settled]),[],tool);
  }
});

test('a consumed reply-cost authorization is not presented as the provider finishing its reply', () => {
  for (const tool of ['model.reply','model.summary']) {
    const approval={id:'approval',kind:'spend',status:'approved',paramsHash:'hash',prompt:'Allow this?',openedAt:2};
    const accounting={...receipt,outputExcerpt:'',note:'One model-call cost authorization consumed before provider invocation.'};
    assert.deepEqual(assistantConversationMessages([update],[{...task,operation:{...task.operation,tool},decision:approval,receipts:[accounting]}]),[],tool);
  }
});

test('a blocked action reports the blocker instead of repeating an older successful receipt', () => {
  const [message] = assistantConversationMessages([update,result],[{...task,status:'blocked',lastUpdate:'Reconnect this Mac before continuing.'}]);
  assert.equal(message.taskProblem,true);
  assert.equal(message.text,'Reconnect this Mac before continuing.');
});

test('multiline command output stays in Tasks while a short plain result stays in the conversation', () => {
  const command = {...task,operation:{...task.operation,tool:'host.command'}};
  for (const [output,want] of [['55G free','55G free'], ['Filesystem Size Used\\n/dev/disk1 1TB 200GB','The action finished. Its output is in Tasks.'], ['{"status":"ok"}','The action finished. Its output is in Tasks.']]) {
    const [message] = assistantConversationMessages([result],[{...command,receipts:[{...receipt,outputExcerpt:output.replace('\\n','\n')}]}]);
    assert.equal(message.text,want);
  }
});

test('delegated milestones project once with saved attribution and keep cleared sources out',()=>{
 const human={id:'human',role:'human',kind:'chat',text:'Please inspect.',at:1,eventId:'source'};
 const job={id:'job',lineage:{sourceEventId:'source'},workerNames:{worker:'Alex'},conversationEvents:[{id:'run:1',taskId:'job',runId:'run',workerId:'worker',atMs:2,kind:'milestone',text:'Started working'},{id:'run:1',taskId:'job',runId:'run',workerId:'worker',atMs:2,kind:'milestone',text:'Started working'}]};
 const shown=assistantConversationMessages([human],[],0,[job]);
 assert.equal(shown.length,2);
 assert.equal(shown[1].text,'Alex: Started working');
 assert.equal(shown[1].role,'system','lifecycle is not an invented worker quote');
 assert.equal(assistantConversationMessages([human],[],3,[job]).length,1);
 assert.equal(assistantConversationMessages([],[],0,[job]).length,0);
});

test('succeeded inline room.read folds into the steps line only when its reply has stepCount > 0, while failed, standalone and scheduled reads stay visible', () => {
  const human = { id: 'h-1', role: 'human', kind: 'chat', text: 'What happened in Bug #4?', at: 1, eventId: 'ev-1' };
  const readUpdate = { id: 'u-1', role: 'system', kind: 'update', text: 'Running without asking.', at: 3, taskId: 'read-1' };
  const readResult = { id: 'r-1', role: 'assistant', kind: 'result', text: 'room.read exited with 0.', at: 5, taskId: 'read-1' };
  const replyWithSteps = { id: 'a-1', role: 'assistant', kind: 'chat', text: 'Opussy fixed the preview.', at: 8, eventId: 'ev-1', stepCount: 1 };
  const readTask = {
    ...task,
    id: 'read-1',
    fromEvent: 'ev-1',
    updatedAt: 5,
    operation: { ...task.operation, tool: 'room.read', argv: ['thread-4'] },
    receipts: [receipt],
  };

  // Succeeded inline read with stepCount > 0 on chat or delegation_failed reply: folded (no extra bubble).
  assert.deepEqual(
    assistantConversationMessages([human, readUpdate, readResult, replyWithSteps], [readTask]),
    [human, replyWithSteps],
  );
  const failedReplyWithSteps = { ...replyWithSteps, kind: 'delegation_failed', text: "I couldn't start that." };
  assert.deepEqual(
    assistantConversationMessages([human, readUpdate, readResult, failedReplyWithSteps], [readTask]),
    [human, failedReplyWithSteps],
  );

  // Standalone read (reply has no stepCount or stepCount === 0): stays visible.
  for (const reply of [{ ...replyWithSteps, stepCount: undefined }, { ...replyWithSteps, stepCount: 0 }]) {
    const shown = assistantConversationMessages([human, readUpdate, readResult, reply], [readTask]);
    assert.equal(shown.length, 3);
    assert.equal(shown[1].text, 'Read the chat. Its saved messages are in Tasks.');
  }

  // Scheduled read (scheduleId set): stays visible even if fromEvent matches a reply with stepCount > 0.
  const scheduledShown = assistantConversationMessages(
    [human, readUpdate, readResult, replyWithSteps],
    [{ ...readTask, scheduleId: 'sched-1' }],
  );
  assert.equal(scheduledShown.length, 3);
  assert.equal(scheduledShown[1].text, 'Read the chat. Its saved messages are in Tasks.');

  // Failed inline read (even when reply has stepCount > 0): stays visible with taskProblem.
  const failedReadTask = {
    ...readTask,
    status: 'failed',
    receipts: [{ ...receipt, phase: 'failed', note: 'The thread could not be opened.' }],
  };
  const failedShown = assistantConversationMessages([human, readUpdate, readResult, replyWithSteps], [failedReadTask]);
  assert.equal(failedShown.length, 3);
  assert.equal(failedShown[1].taskProblem, true);
  assert.equal(failedShown[1].text, 'The thread could not be opened.');

  // Non-read room actions still report their outcome even when stepCount > 0.
  const sendShown = assistantConversationMessages(
    [human, readUpdate, readResult, replyWithSteps],
    [{ ...readTask, operation: { ...readTask.operation, tool: 'room.send', argv: ['thread-4', 'opussy', 'Hi'] } }],
  );
  assert.equal(sendShown.length, 3);
  assert.equal(sendShown[1].text, 'Sent the message to the chat.');
});

test('retained chat applies one deletion and conversation boundary to saved and projected messages', () => {
  const project = {hostId:'project', workspaceId:'w', cwd:'/home'};
  const job = (id, hostId = 'owner') => ({
    id, lineage:{assistant:{hostId, assistantId:'a'}, project, sourceEventId:'request'},
    conversationEvents:[{taskId:id, id:'event', kind:'question', atMs:11, text:'Question'}]
  });
  const line = (id, taskId) => ({id, taskId, role:'assistant', kind:'chat', text:id, at:10});
  const assistant = {
    id:'a', hostId:'owner', conversationFrom:7,
    purgedDelegatedTaskIds:['purged'], tasks:[{...task, deletedAt:12}],
    messages:[
      {...line('past'), at:7}, {...line('request'), role:'human', eventId:'request'},
      line('removed',task.id), line('tuple', JSON.stringify([project,'purged','event'])),
      line('gone','deleted'), line('ok','other'), {...line('n'), kind:'notice'}
    ]
  };
  const jobs = [
    job('purged'), job('kept'), {...job('deleted'), resultData:{deletedAtMs:12}},
    {...job('other','elsewhere'), resultData:{deletedAtMs:12}}, job('elsewhere','another')
  ];
  const ids = () => retainedConversationMessages(assistant, 0, jobs).map(m => m.id);
  assert.deepEqual(ids(), ['request','ok','handoff:kept:event']);
  assistant.purgedDelegatedTaskIds.push('kept');
  assert.deepEqual(ids(), ['request','ok']);
  assert.deepEqual(retainedConversationMessages(assistant, 10, jobs), []);
  assert.deepEqual(retainedConversationMessages(null, 0, jobs), []);
  const snapshot = { ...assistant, messages:[line('saved','old')], deletedDelegatedTasks:[
    {...job('old'), revision:4, resultData:{deletedAtMs:21}}
  ]};
  assert.deepEqual(retainedConversationMessages(snapshot), []);
  assert.deepEqual(retainedConversationMessages(snapshot, 0, [{...job('old'), revision:3}]), []);
  assert.deepEqual(retainedConversationMessages(snapshot, 0, [{...job('old'), revision:5}]), snapshot.messages);
});

test('the grouped chat projection retains one final and never revives cleared or removed work', () => {
  const parent = { ...task, id: 'parent', kind: 'goal', fromEvent: 'ask', createdAt: 2, receipts: [] };
  const child = { ...task, id: 'command', parent: 'parent', fromEvent: 'ask', createdAt: 2 };
  const helper = { ...child, id: 'helper', kind: 'helper' };
  const human = { id: 'ask-msg', eventId: 'ask', at: 1, role: 'human', kind: 'chat', text: 'Compare these.' };
  const progress = { ...update, eventId: 'ask', taskId: 'parent', kind: 'progress' };
  const answer = { ...result, taskId: 'parent', eventId: 'ask', kind: 'chat', text: 'The second option is cheaper.' };
  const entries = [human, progress, { ...result, id: 'raw', taskId: 'command' }, answer];
  assert.deepEqual(assistantConversationMessages(entries, [parent, child, helper], 0, [], true), [human, answer]);
  assert.deepEqual(assistantConversationMessages(entries, [parent, child, helper], 4, [], true), [human]);
  assert.deepEqual(assistantConversationMessages([human, progress], [], 0, [], true), [human]);
});

test('cancelled work reports a late receipt and interrupted cancellation honestly', () => {
  for (const [phase, expected] of [['attempted', /Waiting for confirmation/], ['uncertain', /restarted/], ['verified', /finished before/], ['failed', /Task cancelled/]]) {
    const stopped = { ...task, status: 'cancelled', receipts: [{ ...receipt, phase, finishedAt: phase === 'attempted' ? undefined : 9 }] };
    const [row] = assistantConversationMessages([update], [stopped], 0, [], true);
    assert.match(row.text, expected);
    assert.notEqual(row.taskProgress, 'active');
  }
});

function mixedRead() {
  const base = { fromEvent: 'source', goal: 'Compare both reports', createdAt: 2, updatedAt: 5, receipts: [] };
  const parent = { ...base, id: 'parent', status: 'waiting', kind: 'goal', wait: { kind: 'children', taskIds: ['mac', 'quote'] },
    lastUpdate: '1 of 2 steps finished. Waiting for Mac to connect.' };
  const step = { ...base, parent: parent.id, decision: { status: 'approved' } };
  const mac = { ...step, id: 'mac', kind: 'command', operation: { tool: 'machine.read', host: 'laptop', argv: ['invoice3.txt'] },
    status: 'waiting', wait: { kind: 'machine', hostId: 'laptop' } };
  const quote = { ...step, id: 'quote', kind: 'parallelRead', operation: { tool: 'host.command', host: 'host', argv: ['cat', 'quote.txt'] },
    status: 'done', receipts: [receipt] };
  const line = (task, kind) => ({ id: 'line-' + task.id, role: 'system', taskId: task.id, eventId: 'source', kind, at: 3, text: task.goal });
  const assistant = { hostId: 'host', id: 'a', tasks: [mac, quote, parent], machines: [{ hostId: 'laptop', service: { availability: 'stopped' } }],
    messages: [{ id: 'original', eventId: 'source', role: 'human', kind: 'chat', at: 1, text: base.goal },
      line(mac, 'approval'), line(quote, 'approval'), line(parent, 'progress')] };
  return { assistant, parent, mac, quote, rows: (checked = true) => retainedConversationMessages(assistant, 0, [], checked) };
}

test('a mixed read folds resolved approvals once and keeps the report and decision ledger distinct', () => {
  const { assistant, parent, mac, rows } = mixedRead();
  const before = structuredClone(assistant);
  const shown = rows();
  assert.deepEqual(shown.map(row => row.text), [parent.goal, '1 of 2 steps finished.']);
  assert.equal(shown[1].mixedRead.waitingStep, mac.id);
  assert.deepEqual(shown[1].mixedRead.approvals.map(step => [step.id, step.text]), [['mac','Approved.'],['quote','Approved.']]);
  assert.deepEqual(assistant, before);
  assert.equal(rows(false).at(-1).text, parent.lastUpdate);
  assert.equal(rows(false).filter(row => row.text === 'Approved.').length, 2);
  assert.deepEqual(retainedConversationMessages(assistant, 3, [], true), []);
  parent.status = mac.status = 'done';
  delete parent.wait;
  delete mac.wait;
  mac.receipts = [receipt];
  assistant.messages.push({ id: 'report', role: 'assistant', kind: 'chat', at: 6, taskId: parent.id, text: 'The amounts differ.' });
  const done = rows();
  assert.equal(done.length, 3);
  assert.equal(done[1].mixedRead.approvals.length, 2);
  assert.equal(done[1].mixedRead.waitingStep, undefined);
  assert.equal(done[2].text, 'The amounts differ.');
});

test('unrecognized groups keep the original detail and changed task states keep authoritative progress', () => {
  for (const change of [
    f => { f.mac.fromEvent = 'elsewhere'; },
    f => { f.parent.wait.taskIds[1] = 'unknown'; },
    f => { f.quote.kind = 'command'; },
    f => { f.assistant.machines = []; },
    f => { f.mac.wait.hostId = 'different'; },
    f => { f.mac.operation.argv = []; },
    f => { f.quote.operation.argv = []; },
    f => { f.assistant.messages.shift(); },
    f => { f.assistant.tasks.pop(); },
  ]) {
    const f = mixedRead();
    change(f);
    assert.equal(f.rows().some(row => row.mixedRead), false);
  }
  for (const change of [
    f => { f.quote.status = 'queued'; f.quote.receipts = []; },
    f => { f.quote.receipts = [{ ...receipt, phase: 'attempted' }]; },
    f => { f.quote.receipts = [{ ...receipt, phase: 'uncertain' }]; },
    f => { f.parent.status = 'blocked'; },
  ]) {
    const f = mixedRead();
    change(f);
    f.parent.lastUpdate = 'Check the latest task before proceeding.';
    const rows = f.rows();
    assert.equal(rows.find(row => row.taskId === f.parent.id).text, f.parent.lastUpdate);
    assert.ok(!rows.some(row => row.mixedRead?.waitingStep));
  }
  const f = mixedRead();
  f.mac.status = 'needsYou';
  delete f.mac.wait;
  f.mac.decision = { status: 'open', prompt: 'Read invoice3.txt?' };
  assert.equal(f.rows().find(row => row.taskId === f.mac.id).text, f.mac.decision.prompt);
});
