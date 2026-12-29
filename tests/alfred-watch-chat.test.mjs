import test from 'node:test';
import assert from 'node:assert/strict';
import { needsFreshTurn } from '../src/alfred/chatWork.ts';
import { watchChat } from '../src/alfred/watchChat.ts';

const question = (messageId, workerName) => ({ state:'watching', decision:{ messageId, workerName, status:'pending' } });
function record(...workers) {
  const responsibilities = workers.map((worker, i) => question('m' + i, worker));
  return { id:'alfred', hostId:'origin', counters:{event:3, message:workers.length}, tasks:[], responsibilities,
    messages:responsibilities.map(({decision}, i) => ({ role:'assistant', kind:'chat', id:decision.messageId, outside:'report',
      at:100 + i, text:'An outside report. Ask the worker for an update?' })) };
}

test('a pending worker never captures ordinary word prefixes as commands', () => {
  const a = {...record(), pendingHandoffs:[{id:'draft'}]};
  for (const text of ['good morning', 'continued from before', 'starting point', 'goals', 'confirmation page'])
    assert.equal(needsFreshTurn(a,text),false,text);
  for (const text of ['go', 'start it', 'use Maya', 'never mind']) assert.equal(needsFreshTurn(a,text),true,text);
});

test('only explicit one-watch answers bind the latest pending question', () => {
  const watch = watchChat(), a = record('Maya');
  for (const text of ['ask maya', 'Only ask Maya.', 'Yes. Only ask Maya.'])
    assert.deepEqual(watch(a,text), {kind:'watch',messageId:'m0',text:'Ask Maya'});
  for (const text of ['Wait', 'wait for the receipt', 'Hold off for now.', 'Let’s wait'])
    assert.deepEqual(watch(a,text), {kind:'watch',messageId:'m0',text:'Wait'});
  for (const text of ['yes','no','ask Maya?','Wait?','Ask Maya to sign','Ask Lila', 'Ask Maya and Lila',
    '“Ask Maya”','> Ask Maya', 'Ask Maya\nAttached file: /tmp/synthetic.txt', 'The worker says ask Maya'])
    assert.equal(watch(a,text), undefined, text);
});

test('choices use visible order and require a previous clarification for the same subjects', () => {
  const watch = watchChat(), a = record('Maya','Maya');
  a.responsibilities.reverse();
  const pick = watch(a,'Ask Maya for watch 2');
  assert.equal(pick.kind, 'clarify');
  assert.match(pick.text, /1\. Maya.*2\. Maya/);
  assert.doesNotMatch(pick.text, /m0|m1|outside report/);
  assert.deepEqual(watch(a,'Ask Maya for watch 2'), {kind:'watch',messageId:'m1',text:'Ask Maya'});
  assert.equal(watch(a,'Wait').kind, 'clarify');
  assert.deepEqual(watch(a,'Wait on watch 1'), {kind:'watch',messageId:'m0',text:'Wait'});
  assert.equal(watch(a,'Wait on watch 1').kind, 'clarify');
  const b = record('Maya','Lee');
  assert.equal(watch(b,'Ask Maya for watch 2').kind, 'clarify');
  assert.deepEqual(watch(b,'Ask Lee for watch 2'), {kind:'watch',messageId:'m1',text:'Ask Lee'});
});

test('switches, updated questions and ordinary chat discard the offered watch numbers', () => {
  for (const change of [{hostId:'other'},{id:'different'},{ownerTransfer:{attempt:'later'}},{counters:{event:4,message:2}},
    {counters:{event:3,message:4}},{...record('Maya','Lee')}]) {
    const a = record('Maya','Maya'), watch = watchChat();
    assert.equal(watch(a,'Wait').kind, 'clarify');
    assert.equal(watch({...a,...change},'Wait on watch 2').kind, 'clarify');
  }
  const watch = watchChat(), a = record('Maya','Lee');
  assert.equal(watch(a,'Wait').kind, 'clarify');
  assert.equal(watch(a,'What changed today?'), undefined);
  assert.equal(watch(a,'Wait on watch 2').kind, 'clarify');
});

test('a competing approval, worker, unrelated message, or hidden question cannot receive a bare Wait', () => {
  const a = record('Maya');
  for (const change of [{chatReplyTarget:{}}, {chatCancelTarget:{}}, {pendingHandoffs:[{}]},
    {handoffControlConfirmations:[{}]}, {tasks:[{status:'needsYou',decision:{status:'open'}}]},
    {remoteProjects:{jobs:[{snapshot:{state:'question'}}]}}, {schedules:[{status:'proposed'}]},
    {messages:[...a.messages,{id:'x',role:'assistant',kind:'chat',at:102}]},
    {paused:true},{conversationFrom:101},{messages:[{...a.messages[0],role:'human'}]}]) {
    const watch = watchChat();
    assert.equal(watch({...a,...change},'Wait').kind, 'clarify');
  }
  assert.equal(watchChat()(record(),'Wait'), undefined);
});
