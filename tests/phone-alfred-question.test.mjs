import test from 'node:test';
import assert from 'node:assert/strict';
import { readAlfredQuestion, taskQuestionLinks, workerAnswers, workerPrompt } from '../src/phone/alfredQuestion.ts';

const target = { hostId: 'worker-host', roomId: 'worker-room', taskId: 'task', runId: 'run-2', request: 'request-2' };
const first = { id: 'sam', request: 'request-1', questions: [], at: 1 };
test('an Alfred link requires a worker run', () => {
  assert.equal(readAlfredQuestion({ ...target, runId: null }), null);
});

test('the check-in links use Host task metadata and disappear when the run ends', () => {
  const task = {
    id: target.taskId, owner: { hostId: 'local' }, lineage: { project: { hostId: target.hostId } }, executionThreadId: target.roomId,
    attempts: [{ runId: target.runId, finishedAtMs: null }],
    resultData: { pendingQuestions: [{ request: target.request }, { invalid: true }] },
  };
  assert.deepEqual(taskQuestionLinks(task), [target]);
  task.attempts[0].finishedAtMs = 42;
  assert.deepEqual(taskQuestionLinks(task), []);
});

test('a notification choice must match the live single-choice question, run, task and owner', async () => {
  const { readNotificationChoice, notificationDecision } = await import('../src/phone/alfredQuestion.ts');
  const labels = ['Restart now', 'Tonight'];
  const choice = readNotificationChoice('apex.question.choice.1', labels);
  const assistant = { hostId: 'owner', assistantId: 'alfred' };
  const linked = { ...target, assistant, choice };
  const questions = [{ request: target.request, questions: [{multi_select:false, options: labels.map(label => ({label}))}] }];
  const snapshot = { runId: target.runId, assistantTaskId: target.taskId, assistantOwner: assistant, questions };
  assert.deepEqual(notificationDecision(snapshot, linked), {kind:'answer',answers:[['Tonight']]});
  for (const change of [{ runId:'other' }, { assistantTaskId:'other' }, { assistantOwner:{...assistant,hostId:'other'} }, { questions:[] }]) {
    assert.equal(notificationDecision({...snapshot,...change},linked).kind, "resolved");
  }
  assert.equal(notificationDecision(snapshot, {...linked, choice:{index:1,labels:labels.toReversed()}}).kind, "changed");
  assert.equal(readNotificationChoice('tap', labels), undefined);
  assert.equal(readNotificationChoice('apex.question.choice.2', labels), undefined);
  assert.equal(readNotificationChoice('apex.question.choice.1', ['same','same']), undefined);
});

const ask = {id:'maya',request:target.request,questions:[
  {question:'Choose one', options:[{label:'back'}, {label:'No change'}], multi_select:false},
  {question:'Include which rooms?', options:[{label:'Kitchen'}, {label:'Dining room'}], multi_select:true},
]};
const link = {...target, assistant:{hostId:'owner',assistantId:'alfred'}};
const room = {runId:link.runId, assistantOwner:link.assistant, assistantTaskId:link.taskId,
  snapshot:{participants:[{id:'maya',display_name:'Maya'}]}, questions:[first,ask]};

test('replying in chat keeps ordinary words, exact choice labels, order and multiple answers',()=>{
  const answers=(a,b)=>workerAnswers(ask.questions,[a,b]);
  assert.deepEqual(answers('no change',' Dining room\nkitchen\nKitchen\nmy own words '),[['No change'],['Dining room','Kitchen','my own words']]);
  assert.deepEqual(answers('back','skip\nprevious'),[['back'],['skip','previous']]);
  assert.deepEqual(answers('/skip','/1\n/back'),[['/skip'],['/1','/back']]);
  assert.deepEqual(answers('Two\nlines','Kitchen'),[['Two\nlines'],['Kitchen']]);
  assert.equal(answers('back',' '),undefined);
  assert.equal(answers('','Kitchen'),undefined);
  assert.equal(workerAnswers(ask.questions,['back']),undefined);
  assert.equal(workerAnswers([],[]),undefined);
});

test('the worker reply identifies only the original question, preserving every displayed choice',async()=>{
  const prompt=workerPrompt(room,link);
  assert.equal(prompt.name,'Maya');
  assert.deepEqual(prompt.questions,ask.questions);
  assert.equal(workerPrompt({...room, questions:[ask]},link).key,prompt.key);
  for(const change of [{assistantOwner:{...link.assistant,assistantId:'other'}},{assistantOwner:{...link.assistant,hostId:'other'}},
    {runId:'other'},{assistantTaskId:'other'},{questions:[first]},{questions:[ask,{...ask,id:'sam'}]}]){
    assert.equal(workerPrompt({...room,...change},link),null);
  }
  for(const change of [{id:'sam'},{questions:[{...ask.questions[0],question:'Another question?'}]},
    {questions:ask.questions.toReversed()},{questions:[ask.questions[0],{...ask.questions[1],options:[{label:'New room'}]}]}]){
    assert.notEqual(workerPrompt({...room,questions:[{...ask,...change}]},link).key,prompt.key);
  }
});
