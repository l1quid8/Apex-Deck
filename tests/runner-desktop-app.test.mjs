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
  const base: any = await demoBackend();
  return Object.assign(base, {
    roomRunnerState: async (room: string) => runs[room] ?? null,
    roomRunnersList: async () => ({}),
    onRoomRunnerChanged: async (cb: any) => { heard.add(cb); return () => heard.delete(cb); },
    roomRunnerStart: async (room: string, _id: string, _rev: number, _req: string, start: any) => {
      calls.push({ start: JSON.parse(JSON.stringify({ kind: start.kind, objective: start.objective, prompt: start.prompt, intervalSeconds: start.intervalSeconds })) });
      runs[room] = { ...start, id: 'run-' + calls.length, roomId: room, revision: 1, generation: 1, phase: start.kind === 'loop' ? 'scheduled' : 'running', reason: 'none', limitKind: null,
        checkpoint: null, usage: { turns: 0, invocations: 0, costMicros: 0, unknownCostTurns: 0, elapsedMs: 0 }, startedAt: Date.now(), deadlineAt: Date.now() + 1e8, nextRunAt: Date.now() + 6e5 };
      tell(room); return { applied: runs[room] };
    },
    roomRunnerAction: async (room: string, _id: string, _rev: number, _req: string, payload: any) => {
      calls.push(payload.action);
      const change = payload.action === 'pause' ? { phase: 'paused', reason: 'human' } : payload.action === 'end' ? { phase: 'ended' } : payload.action === 'dismiss' ? { dismissed: true } : payload.action === 'update_interval' ? { intervalSeconds: payload.intervalSeconds } : {};
      (window as any).setRun(room, change); return { applied: runs[room] };
    },
  });
}
`;
  },
};

test('desktop: a loop is offered, started only by Start, and controlled from the side panel', { timeout: 150000 }, async () => {
  await withAppearanceApp('runner-desktop', String.raw`
    const ids=['run-0','run-1'];
    const session={version:1,workspaces:[{id:'w',name:'Sample',path:''}],panes:ids.map((id,i)=>({id,workspaceId:'w',kind:'chat',title:'Thread '+i,sample:true})),profiles:[],profileRevision:0,activeWorkspace:'w',focusedPane:ids[0],section:'threads',arrangements:{':threads':{mode:'grid',order:ids,zoom:1,focusShare:.58}},rightPanel:{open:false,tabs:[],active:'dashboard'},canvasVersion:1};
    await win.loadURL(new URL('/branding/mark.svg',win.webContents.getURL()).href);
    await run('localStorage.clear();localStorage.setItem("apex-deck.demo.session.v1",'+JSON.stringify(JSON.stringify(session))+')');await load();
    const box='document.querySelector(".composer-dock textarea")';
    await until('!!'+box);await sleep(200);
    const type=async text=>{await run(box+'.focus();'+box+'.select()');if(text)await win.webContents.insertText(text);else await run('document.execCommand("delete")');await frame();};
    const button=(root,label)=>'[...document.querySelectorAll('+JSON.stringify(root+' button')+')].find(b=>b.textContent==='+JSON.stringify(label)+')';
    const press=async(root,label)=>{await until('!!'+button(root,label),label);await run(button(root,label)+'.click()');await frame();};
    const slot='.right-runner-slot';

    await type('Thanks, that looks good');
    assert.equal(await run('document.querySelector(".runner-start")'),null,'ordinary chat gets no offer');
    await type('check the CI status every 10 minutes');
    await until('!!document.querySelector(".runner-start.loop")');
    assert.match(await run('document.querySelector(".runner-start").textContent'),/Loop · Check the CI status.*Every 10m/);
    assert.deepEqual(await run('window.calls'),[],'an offer starts nothing');
    await shot('runner-offer');
    await press('.runner-start','Cancel');
    assert.equal(await run('document.querySelector(".runner-start")'),null);
    assert.equal(await run(box+'.value'),'check the CI status every 10 minutes','turning it down keeps the message');
    await type('');await type('check the CI status every 10 minutes');
    await press('.runner-start','Start loop');
    await until(box+'.value===""');
    assert.deepEqual(await run('window.calls'),[{start:{kind:'loop',prompt:'Check the CI status',intervalSeconds:600}}]);

    // The header pill opens the panel on this thread's controls.
    const pill='document.querySelector("[data-pane-id=run-0] .runner-pill")';
    await until('!!'+pill);assert.equal(await run(pill+'.textContent'),'Loop · 10m');
    await run(pill+'.click()');
    await until('!!document.querySelector('+JSON.stringify(slot+' .runner-controls.loop')+')');
    assert.equal(await run('document.querySelector('+JSON.stringify(slot)+').hidden'),false);
    assert.equal(await run('document.querySelectorAll('+JSON.stringify(slot+' .runner-controls')+').length'),1);
    assert.equal(await run('!!document.querySelector(".right-panel-empty")'),false);
    assert.equal(await run('!!document.querySelector("[role=tab][aria-label=Loop]")'),true,'the tab is named for this run');
    await shot('runner-panel');

    // A new schedule is one edit and never resumes a pause.
    await press(slot,'Pause');await until(pill+'.textContent==="Loop · Paused"');
    await run('document.querySelector('+JSON.stringify(slot+' input')+').focus()');await win.webContents.insertText('90s');await frame();
    await press(slot,'Apply');
    await until('document.querySelector('+JSON.stringify(slot)+').textContent.includes("Every 90s")');
    assert.deepEqual(await run('window.calls.slice(1)'),['pause','update_interval']);
    assert.equal(await run('window.runs["run-0"].phase'),'paused');

    // No second offer while one is unfinished, and it flags itself when it needs you.
    await type('keep working until the tests pass');
    assert.equal(await run('document.querySelector(".runner-start")'),null);
    await run('window.setRun("run-0",{phase:"waiting"})');
    await until(pill+'.textContent==="Loop · Needs you"');
    await until('!!document.querySelector("[role=tab][aria-label=\\"This loop is waiting for your answer\\"]")','the tab flags the wait');

    // Another thread in front shows its own state, not this loop.
    await run('document.querySelector("[data-pane-id=run-1] .pane-head").dispatchEvent(new MouseEvent("mousedown",{bubbles:true,button:0}))');
    await until('!document.querySelector('+JSON.stringify(slot+' .runner-controls')+') && document.querySelector('+JSON.stringify(slot)+').textContent.includes("No active goal or loop")');
    await run(pill+'.click()');await until('!!document.querySelector('+JSON.stringify(slot+' .runner-controls')+')');

    await press(slot,'End loop');assert.equal(await run('window.calls.at(-1)'),'update_interval','End asks first');
    await press(slot,'End loop');await until('!'+pill);
    await press(slot,'Dismiss');await until('document.querySelector('+JSON.stringify(slot)+').textContent.includes("No active goal or loop")');
    assert.deepEqual(await run('window.calls.slice(3)'),['end','dismiss']);
  `, { width: 1400, height: 820, plugins: [runnerHost] });
});
