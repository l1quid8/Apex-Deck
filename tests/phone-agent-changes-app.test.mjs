import test from 'node:test';
import { withPhoneApp } from './helpers/electron-phone-app.mjs';

const look = { seed: 'one', color: '#80ceca' };
const claude = { id: 'claude', display_name: 'Claude', persona: '', backend: { kind: 'agent', tool: 'claude_code', model: 'opus' }, appearance: look, access: 'edits', effort: null, speed: null };
const painter = { id: 'painter', display_name: 'Painter', persona: 'Paints.', appearance: look, access: 'full', effort: null, media: { aspect_ratio: '16:9' },
  backend: { kind: 'open_ai_compatible', base_url: 'https://api.venice.ai/api/v1', model: 'flux', api_key_env: 'MY_API_KEY' } };
const machine = {
  capabilities: ['chat_rooms'],
  session: { version: 1, workspaces: [{ id: 'w', name: 'Sample', path: '/sample' }], panes: [{ id: 'room', workspaceId: 'w', kind: 'chat', title: 'My thread' }], profiles: [claude, painter], profileRevision: 1 },
  rooms: { room: { participants: [claude], options: { policy: 'mention', max_bot_hops: 2 }, transcript: [], pins: [], compaction: null, usage: {} } },
  folder: '/sample',
};

/** Runs in the page: one machine that saves agents, and switches a thread's folder, as the daemon does. */
const commands = (host) => {
  const room = host.rooms.room;
  host.setAgent = (change) => { room.participants = room.participants.map((agent) => ({ ...agent, ...change })); host.emit('room-event', { room: 'room', event: { type: 'participant_changed', participant: room.participants[0] } }); };
  host.desktopSaves = (profiles) => { host.session = { ...host.session, profiles, profileRevision: host.session.profileRevision + 1 }; };
  const tree = (path, branch, main) => ({ path, branch, main, head: 'abc', locked: false, prunable: false, changes: 0, task: false, copy: null });
  return {
    room_state: () => ({ snapshot: room, active: [], approvals: [], questions: [], plan: false, cwd: host.folder }),
    room_create: () => room,
    room_update_participant: async ({ participant, folder }) => {
      host.calls.push([participant.access, participant.speed ?? null, folder ?? null]);
      if (participant.access === 'full' && folder !== host.folder) throw new Error('This phone may not raise access in that folder.');
      host.setAgent(participant);
      await host.gate;
      return participant;
    },
    room_mount: ({ cwd }) => { host.folder = cwd; return { cwd }; },
    worktree_list: () => ({ root: '/sample', items: [tree('/sample', 'main', true), tree('/sample-worktrees/fix', 'fix', false)] }),
    // The talk-only list turns picture agents away and leaves out key names.
    chat_profiles: () => ({ profiles: host.session.profiles.map((profile) => ({ profile: { ...profile, media: null, access: 'read' }, chatOk: !profile.media, reason: null })) }),
    session_save: ({ session }) => { host.session = { ...session, profileRevision: host.session.profileRevision + 1, profileSavedBy: session.savedBy }; },
    detect_agents: () => [], agent_models: () => [], agent_bot_models: () => [], room_bot_models: () => [],
  };
};

test('phone: restored and live departures use the last thread name without reviving former members', { timeout: 90000 }, async () => {
  const old = 'claude-copy2-123abc';
  const missing = 'agent-aaa-copy2-456def';
  const transcript = [old, missing, claude.id].map((id, seq) => ({ seq, speaker: { kind: 'bot', id }, text: 'Reply ' + seq }));
  const room = { ...machine.rooms.room, transcript, formerParticipants: [{ id: old, display_name: 'Nova', mention: 'nova' }] };
  await withPhoneApp('phone-former-names', { ...machine, rooms: { room } }, commands, String.raw`
    await open('My thread');
    const labels = '[...document.querySelectorAll(".ph-said .ph-by-name")].map(el=>el.textContent)';
    await until(labels+'.length===3','three replies');
    assert.deepEqual(await run(labels),['Nova','Former agent','Claude']);
    await run('window.host.setAgent({display_name:"Atlas"});window.host.emit("room-event",{room:"room",event:{type:"participants_changed",participants:[]}});0');
    await until('!document.querySelector(".ph-crew-pill")','no live agents');
    assert.deepEqual(await run(labels),['Nova','Former agent','Atlas']);
  `);
});

test('phone: an agent change keeps to what the person saw, wherever the thread now works', { timeout: 150000 }, async () => {
  await withPhoneApp('phone-agent-changes', machine, commands, String.raw`
    const agent=()=>run('window.host.rooms.room.participants[0]');
    const radio=(name)=>'[...document.querySelectorAll(".ph-sheet [role=radio]")].find(b=>b.textContent.trim()==='+JSON.stringify(name)+')';
    const pick=async(name)=>{ await until('!!'+radio(name),name); await run(radio(name)+'.click()'); };
    const sheet=async()=>{ await until('!!document.querySelector(".ph-crew-pill[aria-label^=Claude]")','the agent chip'); await run('document.querySelector(".ph-crew-pill[aria-label^=Claude]").dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true}))'); await until('!!'+radio('Full'),'the agent sheet'); };
    await open('My thread');
    await sheet();
    await shot('agent-sheet');

    // Full, then Speed before Full has finished saving. In between, the desktop takes access away.
    await run('window.host.gate=new Promise(r=>{window.host.open=r;});0');
    await pick('Full');
    await until('window.host.calls.length===1','Full to be sent');
    await pick('Fast');
    await run('window.host.setAgent({access:"read"});window.host.gate=null;window.host.open();0');
    await until('window.host.calls.length===2','Speed to be sent');
    await until(radio('Read-only')+'.getAttribute("aria-checked")==="true"','the sheet to show the level set on the desktop');
    assert.deepEqual(await calls(),[['full',null,'/sample'],['read','fast','/sample']]);
    assert.equal((await agent()).access,'read');
    await run('document.querySelector(".ph-sheet [aria-label=Close]").click()');

    // Switch the thread to a worktree, then raise access straight away.
    await run('document.querySelector(".ph-menu-btn").click()');
    const row=(text)=>'[...document.querySelectorAll(".ph-sheet button, .ph-wt-pane button")].find(b=>!b.disabled&&b.innerText.includes('+JSON.stringify(text)+'))';
    const tap=async(text)=>{ await until('!!'+row(text),text); await run(row(text)+'.click()'); };
    await tap('Worktrees');await until('!!document.querySelector(".ph-wt-row")','the worktrees');
    await run('[...document.querySelectorAll(".ph-wt-row")].find(b=>b.getAttribute("aria-label").startsWith("fix")).click()');
    await tap('Mount in this thread');
    await until('window.host.folder==="/sample-worktrees/fix"&&!document.querySelector(".ph-wt-over")','the switch');
    await run('document.querySelector(".ph-wt-head [aria-label^=Close]").click()');
    await sheet();await pick('Full');
    await until('window.host.rooms.room.participants[0].access==="full"','Full in the new folder');
    assert.deepEqual(await calls(),[['full','fast','/sample-worktrees/fix']]);
  `);
});

test('phone: a picture agent can be copied, but not after its provider changed underneath', { timeout: 150000 }, async () => {
  await withPhoneApp('phone-agent-copy', machine, commands, String.raw`
    const saved=()=>run('window.host.session.profiles');
    const button=(scope,text)=>'[...document.querySelectorAll('+JSON.stringify(scope+' button')+')].find(b=>!b.disabled&&b.innerText.includes('+JSON.stringify(text)+'))';
    const tap=async(scope,text)=>{ await until('!!'+button(scope,text),text); await run(button(scope,text)+'.click()'); };
    const name=async(text)=>{ const input='document.querySelector(".ph-sheet .ph-label input")'; await until('!!'+input,'the name box'); await run('(()=>{const i='+input+';Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(i,'+JSON.stringify(text)+');i.dispatchEvent(new Event("input",{bubbles:true}));})()'); };
    await until('!!document.querySelector(".ph-tabs [aria-label=More]")','the tabs'); await run('document.querySelector(".ph-tabs [aria-label=More]").click()');
    await tap('body','Agents');
    await tap('body','+ New agent');
    await tap('.ph-sheet','Painter');
    await name('Second painter');
    await shot('agent-copy');
    await tap('.ph-sheet','Create agent');
    await until('window.host.session.profiles.length===3','the copy to be saved');
    const copy=(await saved())[2];
    assert.equal(copy.display_name,'Second painter');
    assert.deepEqual(copy.media,{aspect_ratio:'16:9'});
    assert.equal(copy.backend.api_key_env,'MY_API_KEY');
    assert.equal(copy.access,'read');

    // With the sheet open again, the desktop moves Painter to another provider under the same key name.
    await until('!document.querySelector(".ph-sheet")','the sheet to close');
    await tap('body','+ New agent');
    await tap('.ph-sheet','Painter');
    await name('Third painter');
    await run('window.host.desktopSaves(window.host.session.profiles.map(p=>p.id==="painter"?{...p,backend:{...p.backend,base_url:"https://api.example.com/v1"}}:p));0');
    await tap('.ph-sheet','Create agent');
    await until('document.querySelector(".ph-sheet")?.innerText.includes("another provider or key")','the reason');
    assert.equal((await saved()).length,3);
  `);
});


/** Runs in the page: a machine that adds and removes agents, in a Work thread and in a talk-only chat. */
const rosterCommands = (host) => {
  host.watchUndo = () => {
    const start = window.setTimeout, stop = window.clearTimeout;
    host.timers = new Map();
    window.setTimeout = (fn, ms, ...args) => {
      const id = start(fn, ms, ...args);
      if (ms === 8000) host.timers.set(id, fn);
      return id;
    };
    window.clearTimeout = (id) => { host.timers.delete(id); stop(id); };
    host.expireUndo = () => {
      const [[id, expire]] = host.timers;
      clearTimeout(id);
      expire();
    };
  };
  const change = (id, next) => { const room = host.rooms[id]; room.participants = next(room.participants); host.emit('room-event', { room: id, event: { type: 'participants_changed', participants: room.participants } }); };
  const without = (participant) => (list) => list.filter((agent) => agent.id !== participant);
  return {
    room_state: ({ id }) => ({ snapshot: host.rooms[id], active: [], approvals: [], questions: [], plan: false, cwd: '/sample' }),
    room_remove_participant: ({ id, participant }) => {
      host.calls.push(['remove', id, participant]);
      if (host.refuse) throw new Error('Deliver or remove held messages first.');
      change(id, without(participant));
    },
    room_add_participant: async ({ id, participant }) => {
      host.calls.push(['add', id, participant]);
      if (host.holdRestore) await new Promise((_, reject) => { host.failRestore = () => reject(new Error('Try again.')); });
      change(id, (list) => [...list, participant]);
    },
    room_dismiss_agent_copy: ({ id, participant }) => { host.calls.push(['dismiss', id, participant]); change(id, without(participant)); },
    chat_list: () => ({ rooms: [{ id: 'talk', kind: 'chat', title: 'My chat', updatedAt: 1, archived: false, participants: host.rooms.talk.participants, profiles: { claude: 'claude', nova: 'saved-nova' } }] }),
    chat_remove_participant: ({ id, participant }) => { host.calls.push(['chat remove', id, participant]); change(id, without(participant)); },
    chat_add_participant: ({ id, participant }) => { host.calls.push(['chat add', id, participant]); change(id, (list) => [...list, { ...host.nova, id: participant.id }]); },
    detect_agents: () => [], agent_models: () => [], agent_bot_models: () => [], room_bot_models: () => [],
  };
};

test('phone: an agent is kicked from its own card, and Undo brings it back as it was', { timeout: 150000 }, async () => {
  const nova = { ...claude, id: 'nova', display_name: 'Nova', effort: 'high' };
  const copy = { ...claude, id: 'claude-copy2-abc123', display_name: 'Claude 2' };
  const room = (participants) => ({ participants, options: { policy: 'mention', max_bot_hops: 2 }, transcript: [], pins: [], compaction: null, usage: {} });
  const roster = { ...machine, capabilities: ['chat_rooms', 'chat_delivery_v1'], nova, rooms: { room: room([claude, nova, copy]), talk: { ...room([claude, nova]), kind: 'chat' } } };
  await withPhoneApp('phone-kick', roster, rosterCommands, String.raw`
    const here=(name)=>'[...document.querySelectorAll(".ph-crew-pill")].some(b=>b.innerText.includes('+JSON.stringify(name)+'))';
    const card=async(name)=>{ await until(here(name),name); await run('[...document.querySelectorAll(".ph-crew-pill")].find(b=>b.innerText.split("\\n").some(t=>t.trim()==='+JSON.stringify(name)+')).dispatchEvent(new MouseEvent("contextmenu",{bubbles:true,cancelable:true}))'); await until('!!document.querySelector(".ph-sheet")','the card'); };
    await open('My thread');
    await run('window.host.watchUndo()');
    await card('Nova');
    await shot('kick-card');
    await press('.ph-sheet','Kick Nova');
    await until('!'+here('Nova'),'Nova to leave');
    assert.deepEqual(await calls(),[['remove','room','nova']]);
    assert.ok(!await run('!!document.querySelector(".ph-sheet")'),'the card closes');
    await shot('kick-undo');
    await until('window.host.timers.size===1','the eight-second undo window');
    const timer=await run('[...window.host.timers.keys()][0]');
    await run('window.host.holdRestore=true');
    await press('.ph-undo','Undo');
    await until('!!window.host.failRestore','restore to reach the host');
    assert.ok(await run('!!document.querySelector(".ph-undo button:disabled")'),'no second restore while waiting');
    await run('window.host.holdRestore=false;window.host.failRestore();0');
    await until('document.body.innerText.includes("Could not bring Nova back")','restore refusal');
    assert.ok(await run('!!document.querySelector(".ph-undo button:not(:disabled)")'),'a failed restore leaves Undo available');
    assert.deepEqual(await run('[...window.host.timers.keys()]'),[timer],'retry never extends the window');
    assert.deepEqual(await calls(),[['add','room',await run('window.host.nova')]]);
    await press('.ph-undo','Undo');
    await until(here('Nova'),'Nova to come back');
    await until('!document.querySelector(".ph-undo") && !window.host.timers.size','successful restore to retire Undo');
    assert.ok(!await run('document.body.innerText.includes("Could not bring Nova back")'));
    assert.deepEqual(await calls(),[['add','room',await run('window.host.nova')]]);
    assert.ok(!await run('!!document.querySelector(".ph-undo")'),'Undo is used once');

    // Refused: the agent stays and the reason shows, with nothing to undo.
    await run('window.host.refuse=true;0');
    await card('Nova'); await press('.ph-sheet','Kick Nova');
    await until('document.body.innerText.includes("Could not kick Nova")','the reason');
    assert.ok(await run(here('Nova')));
    assert.ok(!await run('!!document.querySelector(".ph-undo")'));
    await calls();

    // A copy is dismissed, not kicked, and can't be undone.
    await card('Claude 2'); await press('.ph-sheet','Dismiss Claude 2');
    await until('!'+here('Claude 2'),'the copy to leave');
    assert.deepEqual(await calls(),[['dismiss','room','claude-copy2-abc123']]);
    assert.ok(!await run('!!document.querySelector(".ph-undo")'));

    await run('window.host.refuse=false;window.host.holdRestore=true;window.host.failRestore=null');
    await card('Nova'); await press('.ph-sheet','Kick Nova');
    await press('.ph-undo','Undo');
    await until('!!window.host.failRestore','the second restore to reach the host');
    await run('window.host.expireUndo();window.host.failRestore();0');
    await until('document.body.innerText.includes("Could not bring Nova back")','the late refusal');
    assert.ok(!await run('!!document.querySelector(".ph-undo")'),'late failures never restart Undo');
    assert.deepEqual((await calls()).map(c=>c[0]),['remove','add']);

    // A talk-only chat has its own commands, takes the agent back from its saved profile, and keeps its last agent.
    await run('document.querySelector(".ph-back, [aria-label^=Back]").click()');
    await open('My chat');
    await card('Nova'); await press('.ph-sheet','Kick Nova');
    await until('!'+here('Nova'),'Nova to leave the chat');
    await card('Claude');
    assert.ok(await run('[...document.querySelectorAll(".ph-sheet button")].find(b=>b.textContent.trim()==="Kick Claude").disabled'),'the last agent stays');
    await run('document.querySelector(".ph-sheet [aria-label=Close]").click()');
    await press('.ph-undo','Undo');
    await until(here('Nova'),'Nova back in the chat');
    const asked=await calls();
    assert.deepEqual(asked.map(c=>c[0]),['chat remove','chat add']);
    assert.equal(asked[1][2].profile,'saved-nova'); assert.equal(asked[1][2].id,'nova'); assert.equal(asked[1][2].effort,'high');
    await card('Nova'); await press('.ph-sheet','Kick Nova');
    await until('!!document.querySelector(".ph-undo") && window.host.timers.size===1','another undo window');
    await run('document.querySelector(".ph-back, [aria-label^=Back]").click()');
    await until('!window.host.timers.size','leaving the thread to cancel its timer');
    await open('My chat');
    await until(here('Claude'),'the remaining agent');
    assert.ok(!await run('!!document.querySelector(".ph-undo")'),'returning to the thread cannot revive an old Undo');
  `);
});
