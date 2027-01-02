import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';
import * as agentEdit from '../src/phone/agentEdit.ts';

test('draft agents keep explicit picks and never replace an empty or deleted selection with the default', () => {
  assert.equal(typeof agentEdit.draftAgents, 'function', 'draft roster resolver exists');
  const profiles = [{id:'null'}, {id:'jigga'}];
  assert.deepEqual(agentEdit.draftAgents(profiles), [profiles[0]]);
  assert.deepEqual(agentEdit.draftAgents(profiles, ['jigga','null']), [profiles[1],profiles[0]]);
  assert.deepEqual(agentEdit.draftAgents(profiles, []), []);
  assert.deepEqual(agentEdit.draftAgents(profiles, ['deleted']), []);
  assert.deepEqual(agentEdit.draftAgents(profiles, ['jigga','jigga']), [profiles[1]]);
});

// Exercise PhoneApp's draft creation branch with a stand-in host, through the same room-open and
// session-save boundary as the first Send. No model is started by this fixture.
test('the first Send creates the room with the chosen agents and an empty selection creates nothing', async () => {
  const { transform } = createRequire(import.meta.url)('sucrase');
  const source = fs.readFileSync(new URL('../src/phone/PhoneApp.tsx', import.meta.url), 'utf8');
  const start = source.indexOf('      if (viewingPending && pending) {', source.indexOf('  async function send()'));
  const end = source.indexOf('      } else if (pane && ', start);
  assert.ok(start >= 0 && end > start);
  const code = transform(source.slice(start, end) + '\n}', { transforms: ['typescript'] }).code;
  const create = new Function('env', `with(env){return (async()=>{${code}})()}`);
  for (const [machine, picked] of [['mac', ['jigga']], ['vps', ['jigga','null']], ['mac', []], ['old-vps', ['jigga']]]) {
    const profiles = [{id:'null',backend:{kind:'agent'}}, {id:'jigga',backend:{kind:'open_ai_compatible',api_key_env:null}}];
    const cachedMac = profiles.map(profile => ({ ...profile, backend: { ...profile.backend, api_key_env: 'MAC_ONLY_KEY' } }));
    const hostId = machine === 'mac' ? 'local' : machine;
    const { profileHostId, profiles: draftProfiles } = agentEdit.resolveDraftRoster(hostId, cachedMac, { hostId, profiles });
    const opened = [];
    const env = {
    activeBox: { current: 'draft' }, lock: { reserve: () => true },
      openWorkspace:{id:"ws",path:"/project"}, canStartOn:()=>({ok:true}), viewingPending:true, pending:{id:'draft',workspaceId:'ws',agents:picked},
      pendingAgents:agentEdit.draftAgents(draftProfiles,picked), pendingRoomIds:{current:{}},
      pane:null, participants:[], transcriptLength:0, serverCatalog:machine === 'vps', profileHostId,
      host:{supports:cap => machine === 'vps' && cap === 'work_profile_ids_v1', backend:{call:async (method,args)=>{
        if (method === 'room_create') {
          assert.deepEqual(args.participants,{profiles:picked});
          const selected = picked.map(id => profiles.find(profile => profile.id === id));
          opened.push(selected);
          return {participants:selected,transcript:[]};
        }
        assert.equal(method,'chat_update_meta'); env.registered=args;
      }},machine:{id:machine}},
      NEW_THREAD:{}, async machineNewThread() { return { ...env.NEW_THREAD }; }, pendingDraftPlans:{}, movedRef:{current:{}}, shareDrafts:{move(){}},
      draft:{text:'hello',files:[]}, saved:{panes:[]}, drafts:{draft:{text:'hello',files:[]}},
      async loadRoomState(_backend,id,agents) { opened.push(agents); return {snapshot:{participants:agents,transcript:[]}}; },
      async setPlanBeforeContinuation(_id,_enabled,_set,save) { await save(); },
      async saveSession(update) { assert.equal(machine,'mac','Mac session unavailable on VPS'); env.saved=update(env.saved); },
      async refreshChats(id) { assert.equal(id,'vps'); return [{id:env.registered.id,kind:'work'}]; },
      threadTitleFromMessage:text=>text,
      toPerson:config=>config, threadKey:(pane,host)=>`${host}:${pane.id}`,
      setDrafts:update=>{env.drafts=update(env.drafts);}, tldrOf:()=>false,
      setPending:value=>{env.nextPending=value(env.pending);}, setPendingDraftPlans:()=>{},
      setOpenHost:id=>{env.openHost=id;}, setOpenId:id=>{env.openId=id;},
      setNotice:text=>{env.notice=text;}, setMenu:value=>{env.menu=value;},
    };
    if (machine === 'old-vps') {
      await assert.rejects(create(env), /Update the VPS helper/);
      assert.deepEqual(opened, []);
      assert.equal(env.drafts.draft.text, 'hello');
      continue;
    }
    await create(env);
    assert.deepEqual(opened.map(agents=>agents.map(agent=>agent.id)), picked.length ? [picked] : []);
    if (picked.length) {
      assert.equal(env.saved.panes.length,machine === 'mac' ? 1 : 0);
      assert.equal(env.openHost,null);
      assert.equal(env.nextPending,null);
      assert.equal(env.drafts[`${machine}:${env.openId}`].text,'hello');
      assert.equal(env.drafts.draft,undefined);
    } else {
      assert.equal(env.saved.panes.length,0);
      assert.equal(env.pending.id,'draft');
      assert.equal(env.menu.kind,'draft-bots');
    }
  }
});

test('a new Work thread can choose its agents and its worktree before its first message', { timeout: 120000 }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'phone-draft-agents-'));
  const html = `<style>*{transition:none!important}</style><div class="ph-app"><div id="root" class="phone-frame"></div></div><script type="module">
    import React from 'react';
    import {createRoot} from 'react-dom/client';
    import '/src/styles.css';
    import '/src/glass-theme.css';
    import '/src/clay-theme.css';
    import {ThreadView} from '/src/phone/PhoneApp.tsx';
    import {WorktreeSheet} from '/src/phone/WorktreesPane.tsx';
    import '/src/phone/phone.css';
    window.opens = 0; window.reads = 0;
    const root = createRoot(document.getElementById('root'));
    window.render = (participants, more = {}) => root.render(React.createElement(ThreadView, {
      paneId:'draft', link:{id:'mac',status:'online'}, messages:[], draft:{text:'hello',files:[]},
      title:'New thread', project:'Project', machine:'Mac', path:'', kind:'mac', started:false, draftThread:true,
      callSlot:{live:false,look:'pill',hint:''}, participants, crewShut:false,
      working:{}, cut:{}, approvals:[], meters:{}, pins:[], quotes:[], queued:[],
      gate:{enabled:true,reason:''}, endRef:{current:null}, runner:null,
      swipe:{next:null,previous:null,position:''}, onSwipe(){},
      steps:null, pictures:{read:async()=>new ArrayBuffer(0),blocked:null},
      onDraft(){}, onResized(){}, onScrolled(){}, places:new Map(), onBots(){window.opens++;}, onSheet(kind){window.sheet=kind;}, ...more
    }));
    window.render([]);
    const list = createRoot(document.body.appendChild(Object.assign(document.createElement('div'), {id:'list'})));
    window.renderList = (listing, error = '') => list.render(React.createElement(WorktreeSheet, {
      backend:{async worktreeAdd(root, request){
        window.added = [root, request];
        if (window.refuse) throw Error(window.refuse);
        return {path:'/trees/actual',branch:request.branch};
      }},
      state:{listing, error, mounted:'', async load(){window.reads++}, mountedTo(){}}, choices:listing?.items ?? [],
      current:'/p', project:'/p', query:'', onQuery(){}, onPick(item){window.picked = item.path}
    }));
  </script>`;
  const server = await createServer({ cacheDir:path.join(temp,'cache'), server:{port:0}, logLevel:'error', plugins:[{
    name:'phone-draft-agents-fixture', enforce:'pre',
    transform(code,id) { if(id.endsWith('/src/phone/PhoneApp.tsx')) return code+'\nexport {ThreadView};'; },
    configureServer(s) { s.middlewares.use('/__draft_agents', async (_req,res) => {
      res.setHeader('Content-Type','text/html'); res.end(await s.transformIndexHtml('/__draft_agents',html));
    }); }
  }] });
  try {
    await server.listen();
    const main = path.join(temp,'main.cjs');
    fs.writeFileSync(main, `
      const {app,BrowserWindow}=require('electron'); const assert=require('node:assert/strict');
      app.whenReady().then(async()=>{try {
        const win=new BrowserWindow({show:false,width:393,height:852,webPreferences:{offscreen:true}});
        const run=code=>win.webContents.executeJavaScript(code);
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__draft_agents');
        for(let i=0;i<400;i++){if(await run('!!document.querySelector("textarea")'))break;await new Promise(r=>setTimeout(r,25));}
        assert.equal(await run('!!document.querySelector(".ph-crew-add")'),true,'draft has an agent picker before any room exists');
        assert.equal(await run('document.querySelector(".ph-crew-add").closest("[inert]") === null'),true,'draft picker is usable');
        await run('document.querySelector(".ph-crew-add").click()');
        assert.equal(await run('window.opens'),1,'tap opens agent selection');
        assert.equal(await run('!!document.querySelector(".ph-empty-tree")'),false,'no worktree listing yet');
        const paint=()=>new Promise(r=>setTimeout(r,60));
        const long='fix/a-worktree-name-far-too-long-to-fit-across-one-iphone-screen';
        await run('window.render([],{startIn:'+JSON.stringify(long)+'})'); await paint();
        const box=await run('(()=>{const b=document.querySelector(".ph-empty .ph-empty-tree"),r=b.getBoundingClientRect(),s=getComputedStyle(b);return{label:b.getAttribute("aria-label"),height:r.height,left:r.left,right:r.right,wide:innerWidth,border:s.borderTopWidth,fill:s.backgroundColor}})()');
        assert.equal(box.label,'Worktree '+long+'. Choose another');
        assert.ok(box.height>=44,'tall enough to tap: '+box.height);
        assert.ok(box.left>=0&&box.right<=box.wide,'a long name stays on the screen: '+JSON.stringify(box));
        assert.deepEqual([box.border,box.fill],['0px','rgba(0, 0, 0, 0)'],'plain text, not a chip');
        await run('document.querySelector(".ph-empty-tree").click()');
        assert.equal(await run('window.sheet'),'worktree','tap opens the worktree list');
        // iOS leaves the last button touched hovered, and the themes fill a hovered button.
        const debug=win.webContents.debugger; debug.attach();
        await debug.sendCommand('Emulation.setDeviceMetricsOverride',{width:393,height:852,deviceScaleFactor:1,mobile:true});
        await debug.sendCommand('Emulation.setTouchEmulationEnabled',{enabled:true});
        assert.equal(await run('matchMedia("(hover: none)").matches'),true,'a touch screen');
        await debug.sendCommand('DOM.enable'); await debug.sendCommand('CSS.enable');
        const {root:page}=await debug.sendCommand('DOM.getDocument');
        const {nodeId}=await debug.sendCommand('DOM.querySelector',{nodeId:page.nodeId,selector:'.ph-empty-tree'});
        await debug.sendCommand('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:['hover']});
        for(const theme of ['flat','clay','glass']){
          await run('document.documentElement.dataset.deckTheme='+JSON.stringify(theme)); await new Promise(r=>setTimeout(r,250));
          assert.equal(await run('getComputedStyle(document.querySelector(".ph-empty-tree")).backgroundColor'),'rgba(0, 0, 0, 0)',theme+': no box stays behind after a tap');
        }
        debug.detach();
        await run('delete document.documentElement.dataset.deckTheme');
        await run('window.render([],{startIn:"main",sending:true})'); await paint();
        assert.equal(await run('document.querySelector(".ph-empty-tree").disabled'),true,'fixed once the first message is on its way');
        await run('window.render([],{draftThread:false,title:"Scroll",worktree:"fix/scroll"})'); await paint();
        assert.equal(await run('document.querySelector(".ph-context").textContent'),'Project· Mac· scroll','an existing thread names its worktree');
        assert.equal(await run('!!document.querySelector(".ph-empty-tree")'),false,'and no longer offers a choice');
        const listed=async(...args)=>{await run('window.renderList(...'+JSON.stringify(args)+')');await paint();return run('document.querySelector("#list").textContent');};
        assert.equal(await listed(null),'Loading worktrees…');
        assert.equal(await listed({root:'/p',items:[]}),'No worktrees found.','an empty answer is not still loading');
        assert.equal(await listed(null,'The Mac is offline.'),'The Mac is offline.');
        await listed({root:'/p',items:[{path:'/p',branch:'main',main:true}]});
        assert.equal(await run('document.querySelector("#list button").textContent'),'Add new worktree');
        await run('document.querySelector("#list button").click()'); await paint();
        assert.equal(await run('document.querySelector("#list button[type=submit]").disabled'),true);
        await run('window.reads=0;window.refuse="Could not fetch before creating";const input=document.querySelector("#list input");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input," feat/new ");input.dispatchEvent(new Event("input",{bubbles:true}))');
        await paint();
        const submit=async()=>{await run('document.querySelector("#list button[type=submit]").click()');await paint();};
        await submit();
        assert.match(await run('document.querySelector("#list [role=alert]").textContent'),/fetch from the remote/);
        assert.equal(await run('window.picked'),undefined);
        await run('window.refuse="fatal: Needed a single revision"'); await submit();
        assert.match(await run('document.querySelector("#list [role=alert]").textContent'),/starting point wasn’t found/);
        assert.deepEqual(await run('[...document.querySelectorAll("#list input")].slice(0,2).map(el=>el.value)'),[' feat/new ','main'],'the form keeps what was typed');
        await run('window.refuse=false'); await submit();
        assert.deepEqual(await run('window.added'),['/p',{branch:'feat/new',newBranch:true,base:'main',folder:null}]);
        assert.equal(await run('window.picked'),'/trees/actual');
        assert.equal(await run('window.reads'),1);
        win.destroy(); app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}});
    `);
    const result = await runElectronScenario(electron,main,temp,{attempts:1});
    assert.equal(result.code,0,result.output);
  } finally { await server.close(); fs.rmSync(temp,{recursive:true,force:true}); }
});
