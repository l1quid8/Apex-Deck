import test from 'node:test';
import assert from 'node:assert/strict';
import { linkedQuestionForm, readAlfredQuestion, taskQuestionLinks } from '../src/phone/alfredQuestion.ts';

const target = { hostId: 'worker-host', roomId: 'worker-room', taskId: 'task', runId: 'run-2', request: 'request-2' };
const first = { id: 'sam', request: 'request-1', questions: [], at: 1 };
const second = { id: 'maya', request: target.request, questions: [], at: 2 };

test('an Alfred link chooses exactly one pending question in its original attempt', () => {
  const asks = { questions: [first, second], offer: null };
  assert.deepEqual(linkedQuestionForm(asks, target.runId, target), { kind: 'question', ask: second, position: 2, of: 2 });
  assert.deepEqual(linkedQuestionForm(asks, 'run-3', target), { kind: 'none' });
  assert.deepEqual(linkedQuestionForm({ ...asks, questions: [first] }, target.runId, target), { kind: 'none' });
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
