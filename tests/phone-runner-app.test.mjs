import test from 'node:test';
import { withPhoneApp } from './helpers/electron-phone-app.mjs';

const claude = { id: 'claude', display_name: 'Claude', persona: '', backend: { kind: 'agent', tool: 'claude', model: 'opus' }, appearance: { seed: 'claude', color: '#80ceca' }, access: 'full' };
const machine = {
  capabilities: ['room_runner_v1', 'keep_default_v1'],
  session: { version: 1, workspaces: [{ id: 'w', name: 'Sample', path: '/sample' }], panes: [{ id: 'room', workspaceId: 'w', kind: 'chat', title: 'New thread' }], profiles: [claude], profileRevision: 0 },
  rooms: { room: { participants: [claude], options: { policy: 'mention', max_bot_hops: 2 }, transcript: [], pins: [], compaction: null, usage: {} } },
  run: null,
};

/**
 * Runs in the page: one goal or loop, kept in memory. Like the daemon, it reports each change, a
 * message moves a run along while it is on, and a stale revision is a conflict.
 */
const commands = (host) => {
  const say = host.say;
  host.say = (id, speaker, text) => {
    say(id, speaker, text);
    if (speaker.kind === 'human' && host.run?.phase === 'running') host.setRun({ generation: host.run.generation + 1 });
  };
  host.setRun = (change) => {
    host.run = { ...host.run, ...change, revision: (host.run?.revision ?? 0) + 1 };
    host.emit('room-runner-changed', { room: 'room', snapshot: host.run });
  };
  return {
    room_runner_state: () => host.run,
    room_runners_list: () => ({ runners: {} }),
    room_runner_start: ({ runner }) => {
      host.calls.push(['start', runner.kind, runner.objective ?? runner.prompt]);
      host.say('room', { kind: 'bot', id: 'apex-agent' }, `Goal started: ${runner.objective}`);
      host.setRun({ ...runner, id: 'run-1', roomId: 'room', generation: 1, phase: 'running', reason: 'none', limitKind: null, checkpoint: null,
        usage: { turns: 0, invocations: 0, costMicros: 0, unknownCostTurns: 0, elapsedMs: 0 }, startedAt: Date.now(), deadlineAt: Date.now() + 1e8, nextRunAt: null });
      return { applied: host.run };
    },
    room_runner_action: ({ expectedRevision, action: { action, limits } }) => {
      if (expectedRevision !== host.run.revision) return { conflict: host.run };
      host.calls.push([action]);
      host.setRun({ pause: { phase: 'paused', reason: 'human' }, resume: { phase: 'running', reason: 'none', limitKind: null }, update_limits: { limits, limitKind: null, reason: 'human' } }[action]);
      return { applied: host.run };
    },
    post_capabilities: () => (host.old ? {} : { keep_default_v1: true }),
  };
};

test('phone: a goal is offered when you say it, and run by talking to it', { timeout: 150000 }, async () => {
  await withPhoneApp('phone-runner', machine, commands, String.raw`
    const text=selector=>run('document.querySelector('+JSON.stringify(selector)+')?.innerText.replace(/\\s+/g," ").trim()??null');
    const reads=(selector,words)=>until('document.querySelector('+JSON.stringify(selector)+')?.innerText.replace(/\\s+/g," ").includes('+JSON.stringify(words)+')',words);
    await open('New thread');

    // Only what reads like a goal or loop is offered as one, and an offer starts nothing.
    await type('Thanks, that looks good');
    assert.equal(await text('.runner-start'),null);
    await type('check the CI status every 10 minutes');
    await reads('.runner-start','Want me to do this every 10 minutes? Check the CI status');
    await press('.runner-start','Not now');
    await until('!document.querySelector(".runner-start")');
    assert.equal(await run(box+'.value'),'check the CI status every 10 minutes','turning it down keeps the message');
    await type('');await type('keep working on the login bug until it is fixed');
    await reads('.runner-start',"Want me to keep working on this until it's done?");
    await shot('phone-runner-offer');
    assert.deepEqual(await calls(),[]);
    await press('.runner-start','Start goal');
    await reads('.ph-said.mine','Keep working on the login bug until it is fixed Started as a goal');
    assert.deepEqual(await calls(),[['start','goal','Keep working on the login bug until it is fixed']]);
    await until('!document.body.innerText.includes("New thread")','the thread to take its name from the goal');
    await reads('.rs-pill','Working');

    // It asks in its agent's own voice, on screen, with answers a thumb can hit.
    const asks='.runner-asking';
    await run('window.host.setRun({phase:"paused",reason:"limit",limitKind:"check_in"})');
    await reads(asks,'Should I keep going?');
    await reads('.rs-pill','Checking in');
    await shot('phone-runner-check-in');
    const answers=await run('[...document.querySelectorAll(".runner-asking button")].map(b=>{const r=b.getBoundingClientRect();return {tall:r.height>=44,shown:document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)===b};})');
    assert.deepEqual(answers,[{tall:true,shown:true},{tall:true,shown:true}]);
    await press(asks,'Keep going');
    await until('!document.querySelector(".runner-asking")');
    assert.deepEqual(await calls(),[['post','Keep going',[]],['resume']],'said first, then done, and nobody is asked to reply');

    // Typing does the same. Stopping can't wait behind the message, so it goes first.
    await type('pause for now please');await send();
    await reads('.runner-line','Paused');
    assert.deepEqual(await calls(),[['pause'],['post','pause for now please',[]]]);
    await type('ok, keep going');await send();
    await reads('.runner-line','Working');
    assert.deepEqual(await calls(),[['post','ok, keep going',[]],['resume']]);

    // The pill opens the sheet, which asks the same thing and steps aside once answered.
    await run('window.host.setRun({phase:"paused",reason:"limit",limitKind:"cost",limits:{...window.host.run.limits,maxCostMicros:5e6}})');
    await reads('.rs-pill','Out of budget');
    await run('document.querySelector(".rs-pill").click()');
    await shot('phone-runner-sheet');
    await press('.rs-sheet','Keep going with another $5.00');
    await until('!document.querySelector(".rs-sheet")');
    await reads('.rs-pill','Working');
    assert.deepEqual(await calls(),[['post','Keep going with another $5.00',[]],['update_limits'],['resume']]);

    // A machine too old to take words nobody has to answer gets them like any other message.
    await run('window.host.old=true');
    await type('pause');await send();
    await reads('.runner-line','Paused');
    assert.deepEqual(await calls(),[['pause'],['post','pause',['claude']]]);

    await run('window.host.setRun({phase:"completed"});window.host.say("room",{kind:"bot",id:"apex-agent"},"Goal finished · 4 turns · 4 calls · $0.42.\\nThe login bug is fixed.\\nReported by the agent, not independently checked. [Runner run-1 completed]")');
    await reads('.runner-note','Goal finished after 4 turns');
    assert.equal(await text('.rs-pill'),null,'a goal that is over leaves the header');
    assert.equal(await run('window.host.session.panes[0].title'),'Keep working on the login bug until it is fixed','the thread keeps the name the goal gave it');
    assert.equal(await run('document.documentElement.scrollWidth<=innerWidth'),true,'nothing runs off the side');
  `);
});
