import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

test('desktop assistant actions fit narrow screens and the latest reply stays above the composer', async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'assistant-header-'));
  const html = `<div id="root"></div><script type="module">
    import React from 'react';
    import {createRoot} from 'react-dom/client';
    import '/src/styles.css';
    import '/src/apex-agent-panel.css';
    import '/src/assistant-tasks.css';
    import {flushSync} from 'react-dom';
    import {ApexAgentAll} from '/src/ApexAgentAll.tsx';
    import {setAssistantComposerField} from '/src/assistantComposerDrafts.ts';
    import {AssistantWorkspace} from '/src/AssistantWorkspace.tsx';
    const h = React.createElement;
    const lane = {name:'Alfred', hostName:'local', problem:'Workspace alert',
      currentThread:{title:'A long context title '.repeat(30)}};
    const chat = h('section', {className:'apex-agent assistant-conversation apex-agent-all'},
      h('div',{className:'apex-agent-error'},'Chat alert'),
      h('div',{className:'apex-agent-tabpanel'},
        h('div',{className:'assistant-chat-transcript',style:{height:2000}},'First message')));
    const root = createRoot(document.querySelector('#root'));
    root.render(h(AssistantWorkspace,
      {lane,section:'chat',onNavigate(){},chat}));
    window.measure = width => {
      const ws = document.querySelector('.assistant-workspace');
      Object.assign(ws.style,{width:width+'px',height:'480px'});
      const rect = sel => ws.querySelector(sel).getBoundingClientRect();
      const row = rect('header'), label = ws.querySelector('.assistant-context-label');
      const phone = ws.querySelector('.assistant-strip-phone')?.getBoundingClientRect();
      const menu = rect('summary'), panel = ws.querySelector('.apex-agent-tabpanel');
      ws.querySelector('details').open = true;
      const popup = rect('[role=menu]');
      panel.scrollTop = 200;
      return {width:row.width, menuWidth:menu.width, menuHeight:menu.height,
        callFits: !phone || (phone.width===28 && phone.height===28 && phone.right<=menu.left
          && label.getBoundingClientRect().right<=phone.left),
        menuFits:menu.right<=row.right && popup.right<=row.right && popup.left>=row.left,
        menuClickable:ws.querySelector('[role=menu]').contains(document.elementFromPoint(popup.left+12,popup.top+12)),
        shortened:label.scrollWidth>label.clientWidth,
        alertsFit:rect('.assistant-workspace-problem').top>=row.bottom
          && rect('.apex-agent-error').top>=rect('.assistant-workspace-problem').bottom,
        transcriptFits:panel.getBoundingClientRect().top>=rect('.apex-agent-error').bottom,
        scrolled:panel.scrollTop>0 && row.top===rect('header').top};
    };
    window.checkPin = async delayed => {
      const settle = async () => {
        const list = document.querySelector('.apex-agent-tabpanel');
        let previous, stable = 0;
        for (let i=0;i<60;i++) {
          await new Promise(r => requestAnimationFrame(r));
          const size = [list.clientHeight,list.scrollHeight,list.scrollTop].join('/');
          stable = previous === size ? stable + 1 : 0;
          if (stable === 2) return;
          previous = size;
        }
        throw new Error('The conversation did not settle');
      };
      const draftKey = delayed ? 'delayed' : 'loaded', ref = {hostId:'vps',assistantId:draftKey};
      const messages = Array.from({length:29}, (_,i) => ({
        id:'m'+i, role:i%2?'human':'assistant', kind:'chat', at:1700000000000+i, text:'Message '+i,
      }));
      const backend = { onAssistantStream: async () => () => {} };
      let online = false;
      const render = (ready, section = 'chat') => {
        const personal = {name:'Alfred',hostName:'VPS',draftKey,ref,offline:!ready||!online,home:async()=>({}),
          assistant:ready ? {id:draftKey,hostId:'vps',name:'Alfred',tasks:[],events:[],messages:[...messages]} : undefined};
        const chat = h(ApexAgentAll,{embedded:true,personal,voiceBackend:online?backend:undefined,personalLaneId:draftKey,draftKey,workspaces:[],monitors:[]});
        flushSync(() => root.render(h(AssistantWorkspace,{key:draftKey,lane:personal,section,chat})));
      };
      if (delayed) { render(false); await settle(); }
      render(true);
      await settle();
      const panel = document.querySelector('.apex-agent-tabpanel');
      const measure = () => {
        const last = panel.querySelector('[data-message-id="m28"] article').getBoundingClientRect();
        const form = document.querySelector('.assistant-thread-composer').getBoundingClientRect();
        return {gap:panel.scrollHeight-panel.clientHeight-panel.scrollTop,overlap:last.bottom-form.top,
          composer:form.height,reply:last.height,viewport:panel.clientHeight};
      };
      const initial = measure();
      const input = document.querySelector('.assistant-thread-composer textarea');
      input.focus();
      online = true;
      render(true);
      await settle();
      const connected = measure();
      const keptFocus = panel.isConnected && document.activeElement === input;
      setAssistantComposerField(draftKey,'text','New line\\n'.repeat(10));
      await settle();
      const expanded = measure();
      messages[28] = {...messages[28],text:'Updated answer.\\n\\n'.repeat(6)};
      render(true);
      await settle();
      const updated = measure();
      const workspace = panel.closest('.assistant-workspace');
      workspace.style.height = (workspace.clientHeight - 90) + 'px';
      await settle();
      const resized = measure();
      render(true, 'projects');
      await settle();
      messages[28] = {...messages[28],text:'The answer changed while away.'};
      render(true);
      await settle();
      const returned = measure();
      panel.scrollTop -= 400;
      await settle();
      const reading = panel.scrollTop;
      online = false;
      render(true);
      await settle();
      const disconnected = panel.scrollTop;
      render(true, 'projects');
      await settle();
      render(true);
      await settle();
      const reopened = panel.scrollTop;
      workspace.style.height = '';
      setAssistantComposerField(draftKey,'text','');
      await settle();
      messages.push({ ...messages[28], id:'m29', at:messages[28].at+1, text:'Another reply' });
      render(true);
      await settle();
      const after = panel.scrollTop;
      setAssistantComposerField(draftKey,'text','Keep this draft');
      render(false);
      const cleared = !workspace.style.getPropertyValue('--assistant-browser-bottom');
      render(true);
      await settle();
      return {initial,connected,keptFocus,expanded,updated,resized,returned,reading,disconnected,reopened,after,cleared,draft:workspace.querySelector('textarea').value};
    };
  </script>`;
  const server = await createServer({cacheDir:path.join(temp,'vite'),server:{port:0}, logLevel:'error',
    plugins:[{name:'assistant-header',configureServer(s){
      s.middlewares.use('/__header',async(_req,res)=>{
        res.setHeader('Content-Type','text/html');
        res.end(await s.transformIndexHtml('/__header',html));
      });
    }}]});
  try {
    await server.listen();
    const main = path.join(temp,'main.cjs');
    fs.writeFileSync(main,`const {app,BrowserWindow}=require('electron');
      const assert=require('node:assert/strict');
      app.whenReady().then(async()=>{
        const win=new BrowserWindow({show:false,width:1400,height:860,useContentSize:true,webPreferences:{backgroundThrottling:false}});
        await win.loadURL('http://localhost:${server.httpServer.address().port}/__header');
        const run=code=>win.webContents.executeJavaScript(code);
        await run("new Promise(resolve=>{function check(){document.querySelector('summary')?resolve():requestAnimationFrame(check)}check()})");
        for(const width of [640,240,320]){
          const state=await run('measure('+width+')');
          assert.deepEqual(state,{width,menuWidth:28,menuHeight:28,callFits:true,menuFits:true,
            menuClickable:true,shortened:true,alertsFit:true,transcriptFits:true,scrolled:true});
        }
        for (const delayed of [true,false]) {
          const {initial,connected,keptFocus,expanded,updated,resized,returned,reading,disconnected,reopened,after,cleared,draft} = await run('checkPin('+delayed+')');
          assert.equal(keptFocus,true,'connecting a cached desktop chat preserves keyboard focus');
          assert.ok(expanded.composer > connected.composer + 80);
          assert.ok(updated.reply > expanded.reply + 80);
          assert.ok(resized.viewport < updated.viewport);
          for (const sample of [initial,connected,expanded,updated,resized,returned]) {
            assert.ok(Math.abs(sample.gap) <= 1 && sample.overlap <= 1, JSON.stringify({delayed,sample}));
          }
          assert.ok(Math.abs(disconnected-reading) <= 1,'losing the backend keeps the same message in view');
          assert.ok(reading > 0 && Math.abs(reopened-reading) <= 1, 'returning from Projects preserves the reader’s position');
          assert.ok(Math.abs(after-reading) <= 1, 'resizing and a new reply preserve the reader’s position');
          assert.equal(cleared,true);
          assert.equal(draft,'Keep this draft');
        }
        app.exit(0);
      }).catch(error=>{console.error(error);app.exit(1)});`);
    const result = await runElectronScenario(electron,main,temp,{attempts:1, timeoutMs:process.platform==='win32'?150000:60000});
    assert.equal(result.code,0,result.output || (result.code === null ? 'Electron did not finish before the scenario timeout' : 'Electron exited without a result'));
  } finally {
    await server.close();
    fs.rmSync(temp,{recursive:true,force:true});
  }
});
