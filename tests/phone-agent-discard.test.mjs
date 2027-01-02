import test from 'node:test';
import { withPhoneApp } from './helpers/electron-phone-app.mjs';

// Closing the agent editor must not throw away unsaved work: it asks first, by every way of closing.
const look = { seed: 'one', color: '#80ceca' };
const claude = { id: 'claude', display_name: 'Claude', persona: 'Writes.', backend: { kind: 'agent', tool: 'claude_code', model: 'opus' }, appearance: look, access: 'edits', effort: null, speed: null };
const painter = { id: 'painter', display_name: 'Painter', persona: 'Paints.', appearance: look, access: 'full', effort: null,
  backend: { kind: 'agent', tool: 'codex', model: null } };
const machine = {
  capabilities: ['chat_rooms'],
  session: { version: 1, workspaces: [{ id: 'w', name: 'Sample', path: '/sample' }], panes: [], profiles: [claude, painter], profileRevision: 1 },
  rooms: {},
};

/** Runs in the page: a machine that saves agents and writes briefs, each able to wait or fail on cue. */
const commands = (host) => {
  const held = () => new Promise((resolve, reject) => { host.release = resolve; host.refuse = (why) => reject(new Error(why)); });
  host.desktopSaves = (profiles) => {
    host.session = { ...host.session, profiles, profileRevision: host.session.profileRevision + 1 };
    host.emit('session-changed', host.session);
  };
  return {
    session_save: async ({ session }) => {
      host.calls.push('save');
      const apply = () => { host.session = { ...session, profileRevision: host.session.profileRevision + 1, profileSavedBy: session.savedBy }; };
      // 'done-unheard': the machine saves, and the answer never arrives.
      if (host.mode === 'done-unheard') { apply(); return new Promise(() => {}); }
      if (host.mode === 'hold') await held();
      if (host.mode === 'fail') throw new Error('Disk is full.');
      apply();
    },
    persona_draft: () => { host.calls.push('write'); return held(); },
    chat_profiles: () => ({ profiles: [], backends: [{ tool: 'claude_code', chatOk: true }, { tool: 'codex', chatOk: true }] }),
    detect_agents: () => [], agent_models: () => [], agent_bot_models: () => [], room_bot_models: () => [],
  };
};

/** Scenario helpers, in the test's own process. */
const helpers = String.raw`
  const exists=(selector)=>run('!!document.querySelector('+JSON.stringify(selector)+')');
  const gone=(selector,what)=>until('!document.querySelector('+JSON.stringify(selector)+')',what);
  const there=(selector,what)=>until('!!document.querySelector('+JSON.stringify(selector)+')',what);
  const closed=async()=>{ await gone('.ph-sheet','the editor to close'); await until('!document.querySelector(".ph-content").inert','the page behind to work again'); };
  const asked=()=>there('.ph-discard','the question');
  const kept=async()=>{ await gone('.ph-discard','the question to go'); assert.ok(await exists('.ph-sheet'),'the editor stays'); };
  const row=(text)=>'[...document.querySelectorAll("button")].find(b=>!b.disabled&&b.innerText.includes('+JSON.stringify(text)+'))';
  const tap=async(text)=>{ await until('!!'+row(text),text); await run(row(text)+'.click()'); };
  const nameBox='document.querySelector(".ph-sheet .ph-label input")';
  const briefBox='document.querySelector(".ph-sheet textarea")';
  const fill=async(box,proto,text)=>{ await until('!!'+box,'the box'); await run('(()=>{const i='+box+';Object.getOwnPropertyDescriptor('+proto+'.prototype,"value").set.call(i,'+JSON.stringify(text)+');i.dispatchEvent(new Event("input",{bubbles:true}));})()'); };
  const name=(text)=>fill(nameBox,'HTMLInputElement',text);
  const brief=(text)=>fill(briefBox,'HTMLTextAreaElement',text);
  const value=(box)=>run(box+'.value');
  const ways={
    outside:()=>run('document.querySelector(".ph-sheet-back").click()'),
    x:()=>run('document.querySelector(".ph-sheet [aria-label=Close]").click()'),
    escape:()=>run('document.querySelector(".ph-sheet").dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))'),
    back:()=>run('import("/src/backLayers.ts").then(m=>{m.backLayers.closeTop();})'),
  };
  const key=async(code)=>{ win.webContents.sendInputEvent({type:'keyDown',keyCode:code}); win.webContents.sendInputEvent({type:'keyUp',keyCode:code}); await sleep(80); };
  const touch=async(x,y)=>{ for(const type of ['mouseDown','mouseUp']) win.webContents.sendInputEvent({type,x,y,button:'left',clickCount:1}); await sleep(80); };
  const agents=async()=>{ await until('!!document.querySelector(".ph-tabs [aria-label=More]")','the tabs'); await run('document.querySelector(".ph-tabs [aria-label=More]").click()'); await tap('Agents'); };
  const edit=async(who='Claude')=>{ await tap(who); await there('.ph-sheet .ph-label input','the editor'); };
  const writes=()=>until('window.host.calls.includes("write")','AI to be asked');
  const writing=async()=>{ await until('!!document.querySelector(".ph-ai:not(:disabled)")','Write with AI'); await until('!!document.querySelector(".ph-writer")','the writers'); await run('window.host.calls.length=0;document.querySelector(".ph-ai").click()'); await writes(); await there('.ph-ai-busy','Writing'); };
`;
const run = (name, scenario) => withPhoneApp(name, machine, commands, helpers + scenario.replace('__PROFILES__', JSON.stringify([claude, painter])), { timeoutMs: 120000 });

test('phone agent editor: unchanged closes at once, changed asks, by every way of closing', { timeout: 260000 }, async () => {
  await run('phone-discard-ways', String.raw`
    await agents();
    for(const [way,close] of Object.entries(ways)){
      await edit(); await close(); await closed();

      await edit(); await name('Claude two'); await name('Claude'); await close(); await closed();

      await edit(); await name('Renamed'); await close(); await asked();
      assert.equal(await run('document.querySelector(".ph-discard h3").textContent'),'Discard your changes?',way);
      await press('.ph-discard','Keep editing'); await kept();
      assert.equal(await value(nameBox),'Renamed',way);
      await close(); await asked();
      await press('.ph-discard','Discard'); await closed();
      await edit(); assert.equal(await value(nameBox),'Claude','the draft is gone'); await ways.x(); await closed();
    }

    // Back or Escape closes only the question.
    await edit(); await brief('Reviews.'); await ways.x(); await asked();
    await ways.back(); await kept();
    await ways.x(); await asked(); await key('Escape'); await kept();
    assert.equal(await value(briefBox),'Reviews.');
    assert.equal(await run('document.activeElement.getAttribute("role")'),'dialog');

    // Each of the other fields counts.
    await run('[...document.querySelectorAll(".ph-sheet [role=radio]")].find(b=>b.textContent.trim()==="Read-only").click()');
    await brief('Writes.'); await ways.x(); await asked();
    await press('.ph-discard','Discard'); await closed();

    // In the Glass theme the question still covers the whole screen, and a tap outside it does nothing.
    await run('document.documentElement.dataset.deckTheme="glass";document.documentElement.style.setProperty("--deck-blur","20px");0');
    await edit(); await name('Glass'); await ways.outside(); await asked();
    await sleep(300);
    assert.equal(await run('getComputedStyle(document.querySelector(".ph-sheet")).backdropFilter!=="none"'),true,'the theme is on');
    assert.equal(await run('document.elementFromPoint(20,20).className'),'ph-discard-back');
    await shot('agent-discard');
    await touch(20,20); await asked();
    assert.equal(await value(nameBox),'Glass');
    // A tap off the buttons leaves Escape working.
    await key('Escape'); await kept();
    await ways.x(); await asked();
    const at=await run('(()=>{const r=document.querySelector(".ph-discard h3").getBoundingClientRect();return [Math.round(r.x+r.width/2),Math.round(r.y+r.height/2)];})()');
    await touch(at[0],at[1]); await key('Escape'); await kept();
    await ways.x(); await asked(); await press('.ph-discard','Discard'); await closed();

    // A new agent: nothing picked and a picked start are not changes. A copy of a Full access agent starts Read-only.
    await tap('+ New agent'); await there('.ph-sheet','the picker'); await ways.x(); await closed();
    await tap('+ New agent');
    await until('!!document.querySelector(".ph-sheet .ph-project-assistant")','the starting agents');
    await run('[...document.querySelectorAll(".ph-sheet .ph-project-assistant")].find(b=>b.innerText.includes("Painter")).click()');
    await there('.ph-sheet .ph-label input','the form');
    assert.equal(await run('document.querySelector(".ph-sheet [aria-label=Access] [aria-checked=true]").textContent.trim()'),'Read-only');
    await ways.outside(); await closed();
  `);
});

test('phone agent editor: closing while AI writes asks, and a late answer never comes back', { timeout: 260000 }, async () => {
  await run('phone-discard-ai', String.raw`
    await agents();
    const text='document.querySelector(".ph-discard p").textContent';

    // Keep editing leaves AI writing; its answer still arrives.
    await edit(); await writing(); await ways.outside(); await asked();
    assert.match(await run(text),/AI is still writing/);
    await press('.ph-discard','Keep editing'); await kept();
    assert.ok(await exists('.ph-ai-busy'));
    await run('window.host.release({name:"",persona:"Writes well."});0');
    await until(briefBox+'.value==="Writes well."','the brief');
    await ways.x(); await asked(); await press('.ph-discard','Discard'); await closed();

    // AI finishes with a change while asking: the wording follows.
    await edit(); await writing(); await ways.x(); await asked();
    await run('window.host.release({name:"",persona:"Writes better."});0');
    await until(text+'.includes("isn\'t saved")','the new wording');
    await press('.ph-discard','Keep editing'); await kept();
    await ways.x(); await asked(); await press('.ph-discard','Discard'); await closed();

    // Nothing left to lose, by failure or by the same words: the question goes, and Escape still closes.
    for(const finish of ['window.host.refuse("No.");0','window.host.release({name:"",persona:"Writes."});0']){
      await edit(); await writing(); await ways.x(); await asked();
      await run(finish);
      await gone('.ph-discard','the question to go');
      assert.equal(await run('document.querySelector(".ph-sheet").inert'),false);
      assert.equal(await run('document.activeElement.getAttribute("role")'),'dialog');
      await key('Escape'); await closed();
    }

    // Discarded while writing: the late answer reaches nothing.
    await edit(); await writing(); await ways.back(); await asked();
    await press('.ph-discard','Discard'); await closed();
    await edit();
    await run('window.host.release({name:"",persona:"Too late."});0'); await sleep(300);
    assert.equal(await value(briefBox),'Writes.');
    assert.ok(!await exists('.ph-ai-busy'));
    await ways.x(); await closed();
  `);
});

test('phone agent editor: save and delete close without asking, and keep the draft when they fail', { timeout: 260000 }, async () => {
  await run('phone-discard-save', String.raw`
    await agents();
    const says=(words)=>until('document.querySelector(".ph-sheet")?.innerText.includes('+JSON.stringify(words)+')',words);
    const sent=()=>until('window.host.calls.includes("save")','the save to be sent');
    const mode=(m)=>run('window.host.mode='+JSON.stringify(m)+';window.host.calls.length=0;0');
    const save=()=>press('.ph-sheet','Save agent');
    const remove=async()=>{ await press('.ph-sheet','Delete agent…'); await press('.ph-sheet','Delete agent'); };
    const dropWhileSending=async()=>{ await sent(); await run('window.host.drop();0'); };
    const deleteElsewhere=()=>run('window.host.desktopSaves(window.host.session.profiles.filter(p=>p.id!=="claude"));0');
    const restore=()=>run('window.host.desktopSaves(__PROFILES__);0');

    // While a save is going, no way of closing does anything; success closes without asking.
    await edit(); await name('Saved'); await mode('hold'); await save(); await sent();
    for(const close of Object.values(ways)){ await close(); await sleep(50); await kept(); }
    await run('window.host.release();0'); await closed();

    // A failed save and a failed delete keep the draft, and closing it still asks.
    await edit('Saved'); await name('Mine'); await mode('fail'); await save(); await says('Disk is full.');
    assert.equal(await value(nameBox),'Mine');
    await remove(); await says('Disk is full.'); assert.equal(await value(nameBox),'Mine');
    await ways.x(); await asked(); await press('.ph-discard','Discard'); await closed();

    // A lost connection ends the wait with an error; the draft survives and saves once reconnected.
    await edit('Saved'); await name('Reconnected'); await mode('hold'); await save(); await dropWhileSending();
    await says('connection to the host was lost');
    assert.equal(await value(nameBox),'Reconnected');
    await mode('ok'); await sleep(2500);
    await save(); await closed();
    assert.equal(await run('window.host.session.profiles[0].display_name'),'Reconnected');
    await restore();

    // A lost connection during a delete that did not happen keeps the editor too.
    await edit(); await name('Still here'); await mode('hold'); await remove(); await dropWhileSending();
    await says('connection to the host was lost');
    assert.equal(await value(nameBox),'Still here');
    await ways.x(); await asked(); await press('.ph-discard','Discard'); await closed();
    await sleep(2500);

    // A delete that happened, unheard: an unchanged editor goes, and the page behind works again.
    await edit(); await mode('done-unheard'); await remove(); await dropWhileSending();
    await closed();
    await restore();

    // After a failed delete, an agent removed elsewhere doesn't take newer edits with it.
    await edit(); await mode('fail'); await remove(); await says('Disk is full.');
    await press('.ph-sheet','Keep it'); await name('Newer words');
    await deleteElsewhere(); await sleep(300);
    assert.equal(await value(nameBox),'Newer words');
    await mode('ok'); await save(); await says('was deleted');
    await ways.x(); await asked(); await press('.ph-discard','Discard'); await closed();
    await restore();

    // Removed elsewhere with nothing changed: the editor closes.
    await edit(); await deleteElsewhere(); await closed();
    await restore();

    // A successful delete closes without asking, changed or not.
    await edit(); await name('Bye'); await mode('ok'); await remove(); await closed();
    assert.deepEqual(await run('window.host.session.profiles.map(p=>p.id)'),['painter']);
  `);
});
