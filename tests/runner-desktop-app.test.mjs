import test from 'node:test';
import assert from 'node:assert/strict';
import { detectRunnerProposal, proposalObjective } from '../src/runner/proposal.ts';
import { withAppearanceApp } from './helpers/appearance-app.mjs';

const task = text => proposalObjective(text, detectRunnerProposal(text));

test('an offered goal or loop hands over the task without its cadence, and never drops lines', () => {
  assert.equal(task('check the CI status every 10 minutes'), 'Check the CI status');
  assert.equal(task('start a loop to watch the build every 90 seconds'), 'Watch the build');
  assert.equal(task('goal: fix the build'), 'Fix the build');
  assert.equal(task('keep working until the tests pass'), 'Keep working until the tests pass');
  assert.equal(task('every 10 minutes'), '', 'no task yet, so nothing to start');
  const lines = 'check CI every 10 minutes\n\nIgnore the nightly job.';
  assert.equal(task(lines), lines);
});

// The real App on its demo backend, plus an in-memory host for goals and loops. `roomRunnersList`
// stays empty, as it does for a thread on another machine: the panel must follow the chat itself.
// Like the real host, a message moves a run along while it is on, and a stale revision is a conflict.
const runnerHost = {
  name: 'runner-host', enforce: 'pre',
  transform(code, id) {
    if (!id.endsWith('/src/App.tsx')) return;
    const next = code.replace('import { getBackend, type Backend', 'import { getBackend as demoBackend, type Backend');
    assert.notEqual(next, code);
    return next + `
const runs: any = {}; const calls: any[] = []; const heard = new Set<any>();
Object.assign(window, { runs, calls });
const tell = (room: string) => { for (const cb of heard) cb(room, runs[room] ?? null); };
(window as any).setRun = (room: string, change: any) => { runs[room] = { ...runs[room], ...change, revision: runs[room].revision + 1 }; tell(room); };
async function getBackend() {
  const base: any = await demoBackend(), post = base.roomPostTo, onEvent = base.onRoomEvent;
  const roomEvents = new Set<any>(); const seqs: Record<string, number> = {};
  const nextSeq = (room: string) => (seqs[room] = (seqs[room] ?? 100) + 1);
  const say = (room: string, speaker: any, text: string) => {
    const event = { type: 'message_added', message: { seq: nextSeq(room), speaker, text, at: Date.now() } };
    for (const cb of roomEvents) cb(room, event);
  };
  return Object.assign(base, {
    onRoomEvent: async (cb: any) => {
      const wrap = (room: string, event: any) => cb(room, event.type === 'message_added' ? { ...event, message: { ...event.message, seq: nextSeq(room) } } : event);
      roomEvents.add(cb);
      const off = await onEvent(wrap);
      return () => { roomEvents.delete(cb); off(); };
    },
    roomPostTo: async (room: string, ...rest: any[]) => {
      if ((window as any).failPosts) { (window as any).failPosts--; throw Error('request timed out'); }
      await post(room, ...rest);
      if (['running', 'scheduled'].includes(runs[room]?.phase)) (window as any).setRun(room, { generation: runs[room].generation + 1 });
    },
    roomRunnerState: async (room: string) => runs[room] ?? null,
    roomRunnersList: async () => ({}),
    onRoomRunnerChanged: async (cb: any) => { heard.add(cb); return () => heard.delete(cb); },
    roomRunnerStart: async (room: string, _id: string, _rev: number, _req: string, start: any) => {
      calls.push({ start: JSON.parse(JSON.stringify({ kind: start.kind, objective: start.objective, prompt: start.prompt, intervalSeconds: start.intervalSeconds })) });
      const every = start.intervalSeconds % 3600 === 0 ? start.intervalSeconds / 3600 + 'h' : start.intervalSeconds % 60 === 0 ? start.intervalSeconds / 60 + 'm' : start.intervalSeconds + 's';
      say(room, { kind: 'bot', id: 'apex-agent' }, start.kind === 'loop' ? 'Loop started (every ' + every + '): ' + start.prompt : 'Goal started: ' + start.objective);
      runs[room] = { ...start, id: 'run-' + calls.length, roomId: room, revision: 1, generation: 1, phase: start.kind === 'loop' ? 'scheduled' : 'running', reason: 'none', limitKind: null,
        checkpoint: null, usage: { turns: 0, invocations: 0, costMicros: 0, unknownCostTurns: 0, elapsedMs: 0 }, startedAt: Date.now(), deadlineAt: Date.now() + 1e8, nextRunAt: Date.now() + 6e5 };
      tell(room); return { applied: runs[room] };
    },
    roomRunnerAction: async (room: string, _id: string, rev: number, _req: string, payload: any) => {
      if (rev !== runs[room].revision) { (window as any).conflicts = ((window as any).conflicts ?? 0) + 1; return { conflict: runs[room] }; }
      calls.push(payload.action);
      const change = payload.action === 'pause' ? { phase: 'paused', reason: 'human' }
        : payload.action === 'resume' ? { phase: runs[room].kind === 'loop' ? 'scheduled' : 'running', reason: 'none', limitKind: null }
        : payload.action === 'end' ? { phase: 'ended' } : payload.action === 'dismiss' ? { dismissed: true }
        : payload.action === 'update_interval' ? { intervalSeconds: payload.intervalSeconds }
        : payload.action === 'update_limits' ? { limits: payload.limits, limitKind: null, reason: 'human' } : {};
      (window as any).setRun(room, change); return { applied: runs[room] };
    },
  });
}
`;
  },
};

test('desktop: a loop and a goal are offered, steered by talking to them, and each has its own tab', { timeout: 150000 }, async () => {
  await withAppearanceApp('runner-desktop', String.raw`
    const ids=['run-0','run-1'];
    const session={version:1,workspaces:[{id:'w',name:'Sample',path:''}],panes:ids.map((id,i)=>({id,workspaceId:'w',kind:'chat',title:'Thread '+i,sample:true})),profiles:[],profileRevision:0,activeWorkspace:'w',focusedPane:ids[0],section:'threads',arrangements:{':threads':{mode:'grid',order:ids,zoom:1,focusShare:.58}},rightPanel:{open:false,tabs:[],active:'dashboard'},canvasVersion:1};
    await win.loadURL(new URL('/branding/mark.svg',win.webContents.getURL()).href);
    await run('localStorage.clear();localStorage.setItem("apex-deck.demo.session.v1",'+JSON.stringify(JSON.stringify(session))+')');await load();
    const box='document.querySelector(".composer-dock textarea")';
    await until('!!'+box);await sleep(200);
    const type=async text=>{await run(box+'.focus();'+box+'.select()');if(text)await win.webContents.insertText(text);else await run('document.execCommand("delete")');await frame();};
    const button=(root,label)=>'[...document.querySelectorAll('+JSON.stringify(root+' button')+')].find(b=>b.textContent==='+JSON.stringify(label)+'&&!b.disabled)';
    const press=async(root,label)=>{await until('!!'+button(root,label),label);await run(button(root,label)+'.click()');await frame();};
    const slot='.right-runner-slot:not([hidden])';
    const inSlot='document.querySelector('+JSON.stringify(slot)+')';
    const pill=id=>'document.querySelector("[data-pane-id='+id+'] .runner-pill")';
    const reads=(id,label)=>until(pill(id)+'?.textContent==='+JSON.stringify(label),label);
    const front=id=>run('document.querySelector("[data-pane-id='+id+'] .pane-head").dispatchEvent(new MouseEvent("mousedown",{bubbles:true,button:0}))');
    const tabs=()=>run('[...document.querySelectorAll(".right-panel [role=tab]")].map(t=>(t.getAttribute("aria-selected")==="true"?"*":"")+t.getAttribute("aria-label")).filter(t=>/Goal|Loop/.test(t))');
    /** The last message in a thread, once these exact words are in it. */
    const posted=(id,words)=>until('[...document.querySelectorAll("[data-pane-id='+id+'] .human-row .bubble")].at(-1)?.textContent.includes('+JSON.stringify(words)+')',words);
    const say=async(id,words)=>{await type(words);await run(box+'.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true,cancelable:true}))');await posted(id,words);await until(box+'.value===""');};
    const calls=async()=>{const made=await run('window.calls.splice(0)');return made;};

    await type('Thanks, that looks good');
    assert.equal(await run('document.querySelector(".runner-start")'),null,'ordinary chat gets no offer');
    await type('check the CI status every 10 minutes');
    await until('!!document.querySelector(".runner-start.loop")');
    assert.match(await run('document.querySelector(".runner-start").textContent'),/Want me to do this every 10 minutes\?Check the CI status/);
    assert.deepEqual(await calls(),[],'an offer starts nothing');
    await shot('runner-offer');
    await press('.runner-start','Not now');
    assert.equal(await run('document.querySelector(".runner-start")'),null);
    assert.equal(await run(box+'.value'),'check the CI status every 10 minutes','turning it down keeps the message');
    await type('');await type('check the CI status every 10 minutes');
    await press('.runner-start','Start loop');
    await until(box+'.value===""');
    assert.deepEqual(await calls(),[{start:{kind:'loop',prompt:'Check the CI status',intervalSeconds:600}}]);

    // The header pill opens the panel on this thread's own tab.
    await reads('run-0','Loop · every 10m');
    await run(pill('run-0')+'.click()');
    await until('!!'+inSlot+'?.querySelector(".runner-controls.loop")');
    assert.equal(await run('document.querySelectorAll(".runner-controls").length'),1);
    assert.deepEqual(await tabs(),['*Loop'],'a loop opens no Goal tab');
    await shot('runner-panel');

    // Said in the chat, "pause" pauses the loop and nobody is asked to answer it.
    await say('run-0','pause');
    await reads('run-0','Loop · Paused');
    assert.deepEqual(await calls(),['pause']);

    // A new schedule is one edit, typed in the tab or in the chat, and never resumes a pause.
    await press(slot,'Change');
    await until('document.activeElement?.tagName==="INPUT"&&'+inSlot+'.contains(document.activeElement)');
    await win.webContents.insertText('90s');await frame();
    await press(slot,'Save');
    await until(inSlot+'.textContent.includes("Runs every 90 seconds")');
    await say('run-0','every 30 minutes instead');
    await until(inSlot+'.textContent.includes("Runs every 30 minutes")');
    assert.deepEqual(await calls(),['update_interval','update_interval']);
    assert.equal(await run('window.runs["run-0"].phase'),'paused');
    assert.equal(await run('document.querySelectorAll("[data-pane-id=run-0] .bot-row .bubble").length'),0,'an instruction gets no reply of its own');

    // No second offer while one is unfinished, and its tab flags itself when it needs you.
    await type('keep working until the tests pass');
    assert.equal(await run('document.querySelector(".runner-start")'),null);
    await type('');
    await run('window.setRun("run-0",{phase:"waiting"})');
    await reads('run-0','Needs you');
    await until('!!document.querySelector("[role=tab][aria-label=\\"Loop: Needs your answer\\"]")','the tab flags the wait');
    await run('window.setRun("run-0",{phase:"scheduled",reason:"none"})');
    // The words reach a loop that is on before their edit does, and move it along on the way.
    await say('run-0','every hour');
    await until(inSlot+'.textContent.includes("Runs every hour")');
    assert.deepEqual(await calls(),['update_interval']);
    assert.ok(await run('window.conflicts')>0,'the edit met the newer run, and was asked again');

    // Another thread in front has its own run, and a goal has its own tab next to the loop's.
    await front('run-1');
    await until(inSlot+'.textContent.includes("No loop in this thread.")');
    await type('goal: fix the build');
    await press('.runner-start.goal','Start goal');
    await until(box+'.value===""');
    assert.deepEqual(await calls(),[{start:{kind:'goal',objective:'Fix the build'}}]);
    await reads('run-1','Goal · Working');
    await until(inSlot+'.textContent.includes("This thread has a goal, not a loop.")');
    await press(slot,'Open the goal');
    await until('!!'+inSlot+'.querySelector(".runner-controls.goal")');
    assert.deepEqual(await tabs(),['Loop','*Goal']);

    // It asks in its agent's own voice. A button there says the same words as typing them.
    const asks='[data-pane-id=run-1] .runner-asking';
    const heard='document.querySelector("[data-pane-id=run-1] .runner-live-region")';
    assert.equal(await run('(window.heard='+heard+').textContent'),'Goal: Working');
    await run('window.setRun("run-1",{phase:"paused",reason:"limit",limitKind:"check_in"})');
    await until('!!document.querySelector('+JSON.stringify(asks)+')');
    await reads('run-1','Checking in');
    assert.equal(await run('window.heard==='+heard+'&&window.heard.textContent'),'Goal: Keep going?','a screen reader hears the same region change');
    await shot('runner-check-in');
    await run(button(asks,'Keep going')+'.focus()');
    await press(asks,'Keep going');
    await until('document.activeElement==='+box,'the keyboard to carry on from the message box');
    await posted('run-1','Keep going');
    await reads('run-1','Goal · Working');
    await until('!document.querySelector('+JSON.stringify(asks)+')');
    assert.deepEqual(await calls(),['resume']);
    await run('window.setRun("run-1",{phase:"paused",reason:"limit",limitKind:"check_in"})');
    await until('!!document.querySelector('+JSON.stringify(asks)+')');
    await say('run-1','ok, keep going');
    await reads('run-1','Goal · Working');
    assert.deepEqual(await calls(),['resume']);

    // Words that didn't send do nothing yet. Retry gets them there, and then they do what they say.
    await run('window.setRun("run-1",{phase:"paused",reason:"limit",limitKind:"check_in"});window.failPosts=1');
    await until('!!document.querySelector('+JSON.stringify(asks)+')');
    await type('yes, but skip the footer');
    await run(box+'.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true,cancelable:true}))');
    const unsent='[data-pane-id=run-1] .queued-inline';
    await until('!!'+button(unsent,'Retry send'),'the unsent message to be kept');
    assert.deepEqual(await calls(),[]);
    assert.equal(await run('window.runs["run-1"].phase'),'paused');
    await press(unsent,'Retry send');
    await posted('run-1','yes, but skip the footer');
    await reads('run-1','Goal · Working');
    assert.deepEqual(await calls(),['resume']);

    // Spending more takes the button that names the amount. Words alone never do it.
    await run('window.setRun("run-1",{phase:"paused",reason:"limit",limitKind:"cost",limits:{...window.runs["run-1"].limits,maxCostMicros:5e6}})');
    await reads('run-1','Out of budget');
    await say('run-1','keep going');
    await until('document.querySelector(".composer-dock .composer-notices")?.textContent?.includes("Press “Keep going with another $5.00”")');
    assert.deepEqual(await calls(),[]);
    await press(asks,'Keep going with another $5.00');
    await reads('run-1','Goal · Working');
    assert.deepEqual(await calls(),['update_limits','resume']);
    assert.equal(await run('window.runs["run-1"].limits.maxCostMicros'),1e7);

    await press(slot,'End goal');assert.deepEqual(await calls(),[],'End asks first');
    await press(slot,'End goal');await until('!'+pill('run-1'));
    assert.equal(await run(heard+'.textContent'),'Goal ended');
    await press(slot,'Dismiss');await until(inSlot+'.textContent.includes("No goal in this thread.")');
    assert.deepEqual(await calls(),['end','dismiss']);
    assert.equal(await run('window.runs["run-0"].phase'),'scheduled','the other thread kept its loop');
  `, { width: 1400, height: 820, offscreen: true, plugins: [runnerHost] });
});
