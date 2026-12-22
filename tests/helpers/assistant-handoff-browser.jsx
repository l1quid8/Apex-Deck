import React from 'react';
import { createRoot } from 'react-dom/client';
import '/src/assistant-handoff.css';
import { HandoffDraftView, HandoffPillView, PausedQuestion } from '/src/AssistantHandoff.tsx';
import { Markdown } from '/src/Markdown.tsx';
import { classifyPlainHandoffReply, preserveTypedAgentOrder } from '/src/assistantHandoffModel.ts';

const owner = { workspaceId: 'watchdog-test', cwd: '/work/watchdog-test', hostId: 'local', conversationId: 'monitor-1' };
const agents = ['Hyke', 'Muck', 'Null', 'Jigga'];

function task(overrides = {}) {
  return {
    id: 'at-409',
    workspaceId: owner.workspaceId,
    owner,
    destination: { threadId: 'watchdog-qa', workers: ['Hyke'], newThread: false },
    origin: 'human_request',
    originalRequest: 'Run the watchdog steps.',
    brief: 'From the project folder, run tools/step.sh 1 up to 40',
    evidence: [],
    reviewCriteria: [],
    parentThreadId: 'alfred',
    executionThreadId: 'watchdog-qa',
    workers: ['Hyke'],
    attempts: [{ number: 1, runId: 'run-1', status: 'running', startedAtMs: 1, finishedAtMs: null, reviewRevision: null, usage: null }],
    status: 'running',
    result: null,
    revision: 7,
    mode: 'in_place',
    usage: null,
    createdAtMs: 1,
    updatedAtMs: 2,
    ...overrides,
  };
}

const steps = Array.from({ length: 40 }, (_, index) => ({ text: `step ${index + 1}`, status: index < 20 ? 'done' : 'open' }));
const progress = { taskId: 'at-409', runId: 'run-1', todos: steps, latestActivity: 'ran tools/step.sh 21' };

const scenarios = {
  running: { task: task(), progress },
  team: { task: task({ workers: ['Muck', 'Null'], destination: { threadId: 'watchdog-qa', workers: ['Muck', 'Null'], newThread: false } }), progress },
  needs_ok: { task: task({ status: 'proposed', attempts: [] }), progress: undefined },
  needs_you: { task: task({ status: 'needs_you' }), progress },
  failed: { task: task({ status: 'failed', attempts: [{ number: 1, runId: 'run-1', status: 'failed', startedAtMs: 1, finishedAtMs: 2, reviewRevision: null, usage: null }] }), progress },
  stopped: { task: task({ status:'cancelled', desiredState:'cancelled', availableHandoffActions:['retry','open'], attempts:[{number:1,runId:'run-1',status:'cancelled',startedAtMs:1,finishedAtMs:2,reviewRevision:null,usage:null}] }), progress },
  queued: { task: task({ status: 'queued', attempts: [] }), progress: undefined },
  stopping: { task: task({ status: 'running', desiredState: 'paused' }), progress },
  done: { task: task({ status: 'done' }), progress },
  no_total: { task: task(), progress: { taskId: 'at-409', runId: 'run-1', latestActivity: 'ran tools/step.sh 21' } },
  stopped_no_total: { task: task({ status: 'cancelled', desiredState: 'cancelled', attempts: [{ number: 1, runId: 'run-1', status: 'cancelled', startedAtMs: 1, finishedAtMs: 2 }] }), progress: undefined },
  cancelled_step: { task: task(), progress: { ...progress, todos: [{ text: 'Skipped at the worker’s request', status: 'cancelled' }] } },
};

function record(type, args) {
  window.calls.push({ type, args });
}

function Harness() {
  const [name, setName] = React.useState('running');
  const [capability, setCapability] = React.useState(true);
  const [offline, setOffline] = React.useState(false);
  const [draftMissing, setDraftMissing] = React.useState('confirm');
  const [draftError, setDraftError] = React.useState('');
  const [line, setLine] = React.useState('');
  const scenario = scenarios[name] ?? scenarios.running;

  window.setScenario = next => {
    window.calls = [];
    setName(next);
    setOffline(false);
    setCapability(true);
  };
  window.setCapability = on => setCapability(!!on);
  window.setOffline = on => setOffline(!!on);
  window.setDraftMissing = next => setDraftMissing(next);
  window.setDraftError = next => setDraftError(next || '');
  window.setComposerLine = text => setLine(text);
  window.classify = classifyPlainHandoffReply;
  window.preserveTyped = text => preserveTypedAgentOrder(text, agents);

  const draft = {
    id: 'handoff-confirm-1',
    revision: 2,
    sourceEventId: 'ev-confirm',
    originalRequest: 'lets get opussy and methos on bug #4',
    brief: 'lets get opussy and methos on bug #4',
    missing: draftMissing,
    plan: 'Start Bug #4 in apex-deck with Opussy + Methos · can edit files',
    assistantId: 'asst-1',
    hostId: 'local',
  };
  const draftLane = {
    name: 'Alfred',
    hostName: 'MacBook Pro',
    assistant: null,
    offline,
    send: async () => {},
    react: async () => {},
    saveAttachment: async () => '',
    pickFolder: async () => null,
    decide: async () => {},
    cancel: async () => {},
    handoffSelect: async (selectedDraft, selection) => {
      record('handoff-select', [selectedDraft.id, selection]);
      if (draftError) throw new Error(draftError);
      return { duplicate: false };
    },
  };

  const pill = !offline && capability ? (
    <HandoffPillView
      key={name}
      task={scenario.task}
      progress={scenario.progress}
      threadLabel="Watchdog QA"
      onStop={(taskId, revision) => record('stop', [taskId, revision])}
      onRetry={(taskId, revision) => record('retry', [taskId, revision])}
      onOpen={taskId => record('open', [taskId])}
    />
  ) : (
    <p className="assistant-handoff-fallback">
      {offline ? 'Alfred is offline. This task can’t be changed from here.' : 'Handing this to Hyke in Watchdog QA.'}
    </p>
  );

  return (
    <main>
      <div className="assistant-handoff-stage" style={{ position: 'relative', height: 90, overflow: 'hidden', marginTop: 20 }}>{pill}</div>
      <div id="composer-line" className="assistant-handoff-composer-line">{line}</div>
      <div id="draft-stage"><HandoffDraftView draft={draft} lane={draftLane} /></div>
      <div id="start-bubble-stage" className="ph-msg assistant-chat-message assistant apex-agent-personal">
        <div className="apex-agent-message-body ph-md">
          <Markdown text="Starting **WDA bug 4** in apex-deck with Opussy + Methos · read-only" onOpen={() => {}} />
        </div>
        {!offline && capability && (
          <div className="assistant-handoff-attached">
            <HandoffPillView task={scenario.task} sentence="" progress={scenario.progress} threadLabel="apex-deck" onStop={() => {}} onOpen={() => {}} />
          </div>
        )}
      </div>
      <PausedQuestion
        workerName="Hyke"
        questionText="Should I keep going?"
        questionId="q-keep"
        taskRev={7}
        onContinue={(questionId, rev) => record('continue', [questionId, rev])}
        onStop={(questionId, rev) => record('pause-stop', [questionId, rev])}
        onAsk={text => record('ask', [text])}
      />
    </main>
  );
}

window.runNarrowHandoffCheck = async () => {
  window.setScenario('running'); await settle();
  const pill=document.querySelector('.assistant-handoff-pill'); pill.click(); await settle();
  const pop=document.querySelector('.assistant-handoff-popover'); const r=pop?.getBoundingClientRect();
  const button=[...(pop?.querySelectorAll('button') ?? [])].find(b=>b.textContent==='Open task'); const b=button?.getBoundingClientRect();
  const visible=!!r && r.left>=0 && r.right<=innerWidth && r.top>=0 && r.bottom<=innerHeight;
  const hit=!!b && document.elementFromPoint(b.x+b.width/2,b.y+b.height/2)===button;
  button?.click(); await settle();
  return {visible,hit,opened:window.calls.some(c=>c.type==='open' && c.args[0]==='at-409'),closed:!document.querySelector('.assistant-handoff-popover')};
};

window.calls = [];
window.__handoffReady = false;

function settle() {
  return new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
}

function setValue(el, value) {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, value);
  el.dispatchEvent(new Event('input', { bubbles: true }));
}

window.runHandoffChecks = async () => {
  const failures = [];
  const check = (name, ok, detail) => { if (!ok) failures.push(detail ? `${name}: ${detail}` : name); };
  const q = selector => document.querySelector(selector);
  const text = selector => q(selector)?.textContent || '';
  const style = el => getComputedStyle(el);
  const pill = () => q('.assistant-handoff-pill');
  const stop = () => q('.assistant-handoff-stop');
  const calls = () => window.calls.map(call => `${call.type}:${JSON.stringify(call.args)}`);
  const use = async name => { window.setScenario(name); await settle(); };

  await use('running');
  check('sentence', text('.assistant-handoff-sentence') === "Handing this to Hyke in Watchdog QA, I'll tell you when it's done.", text('.assistant-handoff-sentence'));
  check('running label', text('.assistant-handoff-pill') === 'Hyke · step 20/40 ▾', text('.assistant-handoff-pill'));
  check('stop name', stop()?.getAttribute('aria-label') === 'Stop Hyke', stop()?.getAttribute('aria-label'));
  check('stop quiet', stop()?.textContent === 'Stop' && !/Esc/.test(stop()?.textContent || ''));
  const before = q('.assistant-handoff-pill-wrap').getBoundingClientRect().width;
  check('stop hidden', style(stop()).opacity === '0' && style(stop()).pointerEvents === 'none', `${style(stop()).opacity} ${style(stop()).pointerEvents}`);
  const hiddenRect = stop().getBoundingClientRect();
  check('hidden stop is not the click target', document.elementFromPoint(hiddenRect.x + hiddenRect.width / 2, hiddenRect.y + hiddenRect.height / 2) !== stop());
  pill().focus();
  await new Promise(resolve => setTimeout(resolve, 180));
  check('focus reveals stop', style(stop()).opacity === '1' && style(stop()).pointerEvents === 'auto', `opacity ${style(stop()).opacity} active ${document.activeElement?.className || ''} within ${q('.assistant-handoff-pill-wrap').matches(':focus-within')}`);
  check('stop height matches pill', Math.abs(stop().getBoundingClientRect().height - pill().getBoundingClientRect().height) < 1);
  check('reveal does not move the wrap', q('.assistant-handoff-pill-wrap').getBoundingClientRect().width === before);
  check('pill is not draggable', pill().draggable !== true);
  stop().click();
  check('stop sends task id and revision', calls().includes('stop:["at-409",7]'), calls().join('|'));

  window.calls = [];
  pill().click();
  await settle();
  const pop = q('.assistant-handoff-popover');
  const rect = pop?.getBoundingClientRect();
  const openButton = [...(pop?.querySelectorAll('button') ?? [])].find(b => b.textContent === 'Open task');
  const buttonRect = openButton?.getBoundingClientRect();
  check('details fit viewport', rect && rect.top >= 0 && rect.left >= 0 && rect.bottom <= innerHeight && rect.right <= innerWidth, JSON.stringify(rect));
  check('Open task is visible and hit-testable through clipping ancestors', buttonRect && document.elementFromPoint(buttonRect.x + buttonRect.width / 2, buttonRect.y + buttonRect.height / 2) === openButton);
  openButton?.click();
  check('Open task targets current task', calls().includes('open:["at-409"]'));
  await settle(); pill().click(); await settle();
  window.calls = [];
  check('popover opens', q('.assistant-handoff-popover')?.getAttribute('role') === 'dialog');
  check('popover title', q('.assistant-handoff-popover-head strong')?.textContent === '20 of 40 done');
  check('no handover', !/Hand the rest|Branch|Causal/.test(q('.assistant-handoff-popover').textContent));
  check('view only note', /View-only/.test(q('.assistant-handoff-popover').textContent));
  check('no try again while running', ![...document.querySelectorAll('.assistant-handoff-popover button')].some(button => button.textContent === 'Try again'));
  const cells = [...document.querySelectorAll('.assistant-handoff-cell')];
  check('forty cells', cells.length === 40, String(cells.length));
  cells[34].click();
  cells[34].focus();
  await settle();
  check('future step stays queued', /Step 35 · queued/.test(q('.assistant-handoff-step-title')?.textContent || '') && !/lines|done/.test(q('.assistant-handoff-step-title')?.textContent || '') && !/lines/.test(q('.assistant-handoff-step-text')?.textContent || ''), `${q('.assistant-handoff-step-title')?.textContent} / ${q('.assistant-handoff-step-text')?.textContent}`);
  check('inspect does not stop', calls().length === 0, calls().join('|'));
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
  await settle();
  check('escape closes', !q('.assistant-handoff-popover'));
  check('escape does not stop', calls().length === 0);
  check('escape restores pill focus', document.activeElement === pill());
  pill().click();
  await settle();
  document.body.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }));
  await settle();
  check('outside click closes', !q('.assistant-handoff-popover'));

  const line = q('#composer-line');
  let lineStyle = style(line);
  check('composer line is 24px', lineStyle.height === '24px' && lineStyle.minHeight === '24px', lineStyle.height);
  check('empty composer line stays blank', line.textContent === '' && lineStyle.visibility === 'hidden' && lineStyle.borderLeftWidth === '0px');
  window.setComposerLine('Tell Hyke');
  await settle();
  lineStyle = style(line);
  check('composer line keeps its height', lineStyle.height === '24px' && line.textContent === 'Tell Hyke' && lineStyle.borderLeftWidth === '0px', `${lineStyle.height} ${line.textContent}`);
  window.setComposerLine('');
  await settle();

  await use('team');
  check('team label', text('.assistant-handoff-pill') === 'Muck + Null · 20/40 ▾', text('.assistant-handoff-pill'));
  check('team stop name', stop()?.getAttribute('aria-label') === 'Stop Muck + Null · Muck leads', stop()?.getAttribute('aria-label'));

  await use('needs_ok');
  check('needs ok', text('.assistant-handoff-pill') === 'needs your OK ▾', text('.assistant-handoff-pill'));
  check('needs ok has no stop', !stop());

  await use('needs_you');
  check('needs you', text('.assistant-handoff-pill') === 'Hyke · waiting for you ▾', text('.assistant-handoff-pill'));
  check('needs you can stop', !!stop());

  await use('failed');
  check('could not finish', text('.assistant-handoff-pill') === "Hyke · couldn't finish ▾", text('.assistant-handoff-pill'));
  check('failed has no live stop', !stop());
  pill().click();
  await settle();
  check('failure cannot bypass settled Stop', ![...document.querySelectorAll('.assistant-handoff-popover button')].some(button => button.textContent === 'Try again'));
  await use('stopped');
  pill().click(); await settle();
  check('try again only after settled Stop', !!q('.assistant-handoff-popover button.primary'));
  q('.assistant-handoff-popover button.primary').click();
  check('retry uses current revision', calls().includes('retry:["at-409",7]'), calls().join('|'));

  await use('queued');
  check('queued', text('.assistant-handoff-pill') === 'Hyke · queued ▾', text('.assistant-handoff-pill'));
  await use('stopping');
  check('stopping', text('.assistant-handoff-pill') === 'Hyke · stopping ▾', text('.assistant-handoff-pill'));
  await use('done');
  check('done', text('.assistant-handoff-pill') === 'Hyke · done ▾', text('.assistant-handoff-pill'));
  check('done has no stop', !stop());
  pill().click();
  await settle();
  check('done has no try again', ![...document.querySelectorAll('button')].some(button => button.textContent === 'Try again'));

  await use('no_total');
  check('no total', text('.assistant-handoff-pill') === 'Hyke · working · ran tools/step.sh 21 ▾', text('.assistant-handoff-pill'));
  pill().click();
  await settle();
  check('no invented tape', !q('.assistant-handoff-cell'));
  check('working without a count', q('.assistant-handoff-popover-head strong')?.textContent === 'Hyke · working · ran tools/step.sh 21');

  await use('stopped_no_total');
  pill().click(); await settle();
  check('stopped details never claim working', q('.assistant-handoff-popover-head strong')?.textContent === 'Hyke · stopped');
  await use('cancelled_step');
  pill().click(); await settle();
  check('cancelled step stays cancelled', text('.assistant-handoff-step-title') === 'Step 1 · cancelled');

  window.setOffline(true);
  await settle();
  check('offline withholds controls', text('.assistant-handoff-fallback') === 'Alfred is offline. This task can’t be changed from here.' && !pill() && !stop());
  window.setCapability(false);
  window.setOffline(false);
  await settle();
  check('older host keeps a plain sentence', text('.assistant-handoff-fallback') === 'Handing this to Hyke in Watchdog QA.' && !pill() && !stop());
  window.setCapability(true);
  await settle();

  const draftCard = () => q('#draft-stage [aria-label="Confirm starting task"]');
  check('confirm card renders plan without pickers', text('#draft-stage p') === 'Start Bug #4 in apex-deck with Opussy + Methos · can edit files' && !q('#draft-stage input, #draft-stage select, #draft-stage [role="listbox"]'));
  const startBtn = () => [...(draftCard()?.querySelectorAll('button') ?? [])].find(b => b.textContent === 'Start');
  const cancelBtn = () => [...(draftCard()?.querySelectorAll('button') ?? [])].find(b => b.textContent === 'Cancel');
  window.calls = [];
  startBtn()?.click();
  await settle();
  cancelBtn()?.click();
  await settle();
  check('Start and Cancel call handoffSelect', calls().join('|') === 'handoff-select:["handoff-confirm-1","confirm"]|handoff-select:["handoff-confirm-1","cancel"]', calls().join('|'));
  window.setOffline(true);
  await settle();
  check('offline disables confirm buttons', startBtn()?.disabled === true && cancelBtn()?.disabled === true);
  window.setOffline(false);
  window.setDraftError('Draft expired.');
  await settle();
  startBtn()?.click();
  await settle();
  check('handoffSelect error renders in role=alert', text('#draft-stage [role="alert"]') === 'Draft expired.', text('#draft-stage [role="alert"]'));
  window.setDraftError('');
  for (const slot of ['project', 'thread', 'workers']) {
    window.setDraftMissing(slot);
    await settle();
    check(`non-confirm slot ${slot} renders nothing`, !draftCard() && q('#draft-stage')?.children.length === 0);
  }
  window.setDraftMissing('confirm');
  await settle();
  check('typed names keep left to right order', JSON.stringify(window.preserveTyped('Hyke and Muck')) === '["Hyke","Muck"]');
  check('start bubble renders bold title without literal asterisks', q('#start-bubble-stage strong')?.textContent === 'WDA bug 4' && !text('#start-bubble-stage').includes('**') && !q('#start-bubble-stage .assistant-handoff-sentence'), text('#start-bubble-stage'));

  const paused = q('.assistant-handoff-paused input');
  const send = async (value, init) => {
    window.calls = [];
    setValue(paused, value);
    await settle();
    paused.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, ...init }));
    await settle();
  };
  check('paused prompt', text('.assistant-handoff-paused-head') === 'Waiting for you · Hyke: Should I keep going?');
  await send('No, wait for me');
  check('wait stays paused', calls().join('|') === 'ask:["No, wait for me"]', calls().join('|'));
  await send('What did step 12 do?');
  check('question stays paused', calls().join('|') === 'ask:["What did step 12 do?"]', calls().join('|'));
  await send('hmm');
  check('unclear stays paused', calls().join('|') === 'ask:["hmm"]');
  await send("Don't give it to Muck");
  check('negation does not redirect', calls().join('|') === 'ask:["Don\'t give it to Muck"]', calls().join('|'));
  await send("Also check stderr and don't stop on warnings");
  check('stop inside a note does not stop', calls()[0]?.startsWith('ask:'), calls().join('|'));
  await send('stop?');
  check('stop question is not a stop', calls()[0]?.startsWith('ask:'));
  window.calls = [];
  setValue(paused, 'keep going');
  paused.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', shiftKey: true, bubbles: true }));
  await settle();
  check('shift enter stays in the draft', calls().length === 0 && paused.value === 'keep going');
  await send('keep going');
  check('typed continue is sent to the authenticated host', calls().join('|') === 'ask:["keep going"]', calls().join('|'));
  await send('cancel that');
  check('typed stop is sent to the authenticated host', calls().join('|') === 'ask:["cancel that"]', calls().join('|'));
  window.calls = [];
  [...document.querySelectorAll('.assistant-handoff-paused-actions button')].find(button => button.textContent === 'Keep going').click();
  [...document.querySelectorAll('.assistant-handoff-paused-actions button')].find(button => button.textContent === 'Stop here').click();
  check('paused buttons are explicit', calls().join('|') === 'continue:["q-keep",7]|pause-stop:["q-keep",7]', calls().join('|'));
  return failures;
};

createRoot(document.getElementById('root')).render(<Harness />);
requestAnimationFrame(() => { window.__handoffReady = true; });
