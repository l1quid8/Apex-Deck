import assert from 'node:assert/strict';
import test from 'node:test';
import { draftTurn, editDraft, draftProblem } from '../src/alfred/draftTurn.ts';
import { chatWork } from '../src/alfred/chatWork.ts';
import { projectChat } from '../src/alfred/projectChat.ts';

const grant = { id:'0123abcd-2222-3333', computerId:'computer', computer:'Mac', project:'Quartz QA', worker:'Maya', isolated:false };
const question = { state:'question', taskId:'t', threadId:'thread', runId:'run1', taskRevision:2,
  questionId:'ask1', summary:'Which label?\nBlue\nGreen' };
const job = { id:'job', grantId:grant.id, messageId:'pm-1', revision:4, snapshot:question, pending:false };
const chat = (jobs = [job], grants = [grant]) => ({
  remoteProjects:{ grants, jobs },
  messages:[
    { id:'pm-1', eventId:'pe-1', role:'human', kind:'chat', text:'Ask Quartz QA to check the label', at:10 },
    { id:'pm-2', eventId:'pe-1', role:'assistant', kind:'chat', outside:'report', text:'Maya asks\n' + question.summary, at:12 },
  ],
});
const submit = (text, row = chat()) => projectChat(row, text);
const action = (control, current = job) => ({ kind:'project', grantId:grant.id,
  action:{ kind:'control', jobId:current.id, revision:current.revision, snapshot:current.snapshot, control } });

test('addressing an approved project or worker requests read-only work without context', () => {
  for (const words of ['Ask Quartz QA to check the label.', 'Please ask Maya to review it', 'Could you ask Maya in Quartz QA to look?',
    'ask linked project Quartz QA to read this', 'Ask Quartz QA on Mac to inspect', 'Ask link 0123ABCD to inspect']) {
    assert.deepEqual(submit(words, chat([])), { kind:'project', grantId:grant.id, action:{ kind:'queue', mode:'readOnly' } });
  }
  assert.equal(submit('Ask Quartz QA to check the label').kind, 'clarify');
  const isolated = 'Ask Maya to work in an isolated copy and fix the label';
  assert.equal(submit(isolated, chat([])).kind, 'clarify');
  assert.equal(submit(isolated, chat([], [{...grant, isolated:true}])).action.mode, 'isolated');
  for (const text of ['Ask June to inspect', 'Ask Quartz to inspect', 'Should I ask Maya to inspect?', 'Do not ask Maya to inspect',
    'What did Maya say?', 'What would “cancel Quartz QA” do?', 'Cancel Quartz QA?', 'Tell me about Quartz QA']) {
    assert.equal(submit(text), undefined, text);
  }
  for (const text of ['Ask Maya to read it\nAttached file: /private/a', 'Tell Quartz QA Attached image: /private/b']) {
    assert.equal(submit(text, chat([])).kind, 'clarify');
  }
});

test('conflicting links require a specific worker, project, or link and never use the first match', () => {
  const second = { ...grant, id:'4422-2211-3333-4444', computerId:'other', worker:'Joy' };
  const both = chat([], [second, grant]);
  const ask = submit('Ask Quartz QA to check the label', both);
  assert.equal(ask.kind, 'clarify');
  assert.match(ask.text, /0123ABCD/);
  assert.equal(submit('ask Maya in Quartz QA to check', both).grantId, grant.id);
  assert.equal(submit('ask link 0123ABCD to check', both).grantId, grant.id);
  assert.equal(submit('Tell Quartz QA Blue', both).kind, 'clarify');
  assert.equal(submit('Ask Maya to check', chat([], [grant,{...second, worker:'Maya', project:'Stone'}])).kind, 'clarify');
  assert.equal(submit('Ask link 00000000 to check', both).kind, 'clarify');
});

test('one addressed answer sends only the typed response with the current question, revision and attempt', () => {
  for (const text of ['tell quartz qa Blue', 'Answer Maya: Blue!', 'Tell Maya, Blue', 'Answer Quartz QA Blue.', 'Blue.', 'Blue']) {
    assert.deepEqual(submit(text), action({kind:'answer',text:'Blue'}), text);
  }
  assert.deepEqual(submit('Tell Maya yes'), action({kind:'answer',text:'yes'}));
  assert.equal(submit('Who is Maya?'), undefined);
  assert.equal(submit('yes').kind, 'clarify');
  assert.equal(submit('Blue', chat([{...job, pending:true}])), undefined);
  assert.equal(submit('Tell Maya Blue', chat([{...job, pending:true}])).kind, 'clarify');
  for (const other of [{chatReplyTarget:{}}, {chatCancelTarget:{}}, {pendingHandoffs:[{}]}, {handoffControlConfirmations:[{}]}]) {
    assert.equal(submit('Blue', {...chat(), ...other}).kind, 'clarify');
  }
  for (const change of [{eventId:'pe-2'}, {role:'human'}, {outside:undefined}, {text:'Which label?\nBlue\nGreen'}]) {
    const row = chat();
    Object.assign(row.messages.at(-1), change);
    assert.equal(submit('Blue', row), undefined);
  }
  assert.equal(submit('Blue', {...chat(), conversationFrom:11}), undefined);
  const other = {...grant,id:'second',project:'Stone'};
  assert.equal(submit('Blue', chat([job, {...job, grantId:'second',id:'two'}],[grant,other])).kind, 'clarify');
});

test('review and interrupt requests require matching live states and explicit intent', () => {
  const running = { ...job, snapshot:{state:'running',threadId:'thread',runId:'run2'} };
  const review = { ...job, snapshot:{state:'review',threadId:'thread',runId:'run2'} };
  assert.equal(submit('Request changes to Quartz QA: Update').kind, 'clarify');
  assert.deepEqual(submit('Request changes to Quartz QA: Update', chat([review])), action({kind:'requestChanges',text:'Update'}, review));
  assert.equal(submit('Follow up with Maya: Check the code', chat([running])).kind, 'clarify');
  assert.deepEqual(submit('Stop Maya and follow up: Check the code', chat([running])), action({kind:'followUp',text:'Check the code'}, running));
  assert.deepEqual(submit('Cancel Quartz QA.'), action({kind:'cancel'}));
  assert.deepEqual(submit('Cancel Maya’s request'), action({kind:'cancel'}));
  assert.equal(submit('Cancel Maya', chat([{...job,snapshot:{state:'done'}}])).kind, 'clarify');
  assert.equal(submit('Cancel Maya and start over.'), undefined);
});

test('status questions never answer a waiting worker or request a review on the project computer', () => {
  for (const text of ['How is Quartz QA doing?', 'What did Maya say?', 'Is Maya still waiting?', 'Cancel Quartz QA?', 'Review Quartz QA?']) {
    assert.equal(chatWork(chat(), text), undefined, text);
  }
  assert.deepEqual(chatWork(chat(), 'What’s running?'), {kind:'reply', target:{kind:'review'}});
  const old = chat();
  Object.assign(old.messages.at(-1), {role:'system', kind:'update', outside:undefined,
    text:'Quartz QA · Mac — The project worker has a question.'});
  assert.equal(chatWork(old, 'Blue'), undefined);
  assert.deepEqual(chatWork(old, 'Tell Quartz QA Blue'), action({kind:'answer', text:'Blue'}));
  const status = chat();
  status.messages.at(-1).eventId = 'pe-review';
  assert.equal(chatWork(status, 'Blue'), undefined);
  assert.deepEqual(chatWork(status, 'Tell Quartz QA Blue'), action({kind:'answer', text:'Blue'}));
});

test('typed review and show changes select only the exact current project and stage', () => {
  const proposed = {...job, snapshot:{state:'proposed'}};
  const waiting = {...job, pending:true};
  const ready = {...job, mode:'isolated', snapshot:{state:'review'}};
  assert.deepEqual(chatWork(chat([proposed]), 'Review Quartz QA'), {kind:'reviewProject', grant, job:proposed});
  assert.deepEqual(chatWork(chat([waiting]), 'Review link 0123ABCD'), {kind:'reviewProject', grant, job:waiting});
  assert.deepEqual(chatWork(chat([ready]), 'Show changes for Quartz QA'), {kind:'showChanges', grant, job:ready});
  assert.equal(chatWork(chat([waiting]), 'Show changes for Quartz QA').kind, 'clarify');
  assert.equal(chatWork(chat([ready]), 'Review Quartz QA').kind, 'clarify');
  const other = {...grant, id:'bbbbcccc-2222-3333'};
  assert.equal(chatWork(chat([proposed],[grant, other]), 'Review Quartz QA').kind, 'clarify');
});

test('mark reviewed is only a local review of this read-only result and cannot reuse a stale draft', () => {
  const ready = {...job, mode:'readOnly', snapshot:{state:'review',taskId:'task',threadId:'thread',runId:'run1',taskRevision:5,summary:'42'}};
  const row = chat([ready]);
  const mark = 'Mark Quartz QA reviewed';
  for (const text of ['Review Quartz QA',mark,'Please mark link 0123ABCD reviewed.']) {
    assert.deepEqual(chatWork(row,text), {kind:'reviewProject',grant,job:ready});
    const turn = draftTurn({assistant:row}, false);
    const edit = editDraft(null,turn,'',text);
    assert.equal(draftProblem(edit, turn, text, undefined, text),undefined);
    for (const next of [{revision:5}, {pending:true}, {snapshot:{...ready.snapshot,runId:'run2'}}]) {
      const changed = draftTurn({assistant:chat([{...ready,...next}])},false);
      assert.match(draftProblem(edit, changed, text, undefined, text),/retype/);
    }
  }
  for (const change of [{pending:true},{mode:'isolated'},{snapshot:{state:'done'}},{snapshot:{state:'proposed'}},
    {snapshot:{...ready.snapshot,summary:undefined}},{snapshot:{...ready.snapshot,runId:undefined}}])
    assert.equal(submit(mark,chat([{...ready,...change}])).kind,'clarify');
  assert.equal(submit(mark,chat([ready],[grant,{...grant,id:'other'}])).kind,'clarify');
  for (const text of ['Mark Quartz QA reviewed?', 'Should I mark Quartz QA reviewed?', '“Mark Quartz QA reviewed”', 'I reviewed Quartz QA'])
    assert.equal(submit(text,row),undefined);
});
