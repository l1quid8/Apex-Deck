import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import electron from 'electron';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

// The phone once drew a sub-thread's ↳ on a line of its own above the title, indented the child less than its
// siblings, and let the parent's disclosure push the parent title right. These are measured in a real phone-width
// window with the real stylesheets, for Work threads in a project, for chats, and for the flat Recent list.
test('phone sub-thread rows: one line, stepped in past siblings, parent title stays in line', {timeout:120000}, async () => {
  const temp=fs.mkdtempSync(path.join(os.tmpdir(),'phone-sub-thread-rows-'));
  const html=`<html><meta name="viewport" content="width=device-width,initial-scale=1"><body><div id="root"></div><script type="module">
    import React from 'react';import {createRoot} from 'react-dom/client';
    import '/src/styles.css';import '/src/phone/phone.css';
    import {ThreadList} from '/src/phone/ThreadList.tsx';import {ChatRows} from '/src/phone/ChatSheets.tsx';
    const now=Date.now();
    const f=window.fixture={folded:{},toggled:[],opened:[]};
    const workspace={id:'w1',name:'apex-deck',path:'/work/apex-deck',hostId:'mac'};
    const panes=[
      {id:'p1',kind:'chat',title:'Code Review',workspaceId:'w1',activeAt:now-3600000},
      {id:'c1',kind:'chat',title:'Can you read the parent',workspaceId:'w1',parentId:'p1',activeAt:now-1000},
      {id:'s1',kind:'chat',title:'Mobile UI Updates',workspaceId:'w1',activeAt:now-1209600000},
    ];
    const chat=(id,title,parentId)=>({hostId:'mac',id,kind:'chat',title,bots:[{id:'b1',name:'Opussy'}],updatedAt:now-60000,archived:false,cwd:null,folderName:null,promotedFrom:null,promotedTo:null,movedTo:null,...(parentId?{parentId}:{})});
    const chats=[chat('r1','Weekend plans'),chat('r2','Packing list','r1'),chat('r3','Recipes')];
    const machines=[{id:'mac',name:'MacBook Pro',status:'online',chats:true,why:''}];
    const root=createRoot(document.getElementById('root'));
    f.render=()=>root.render(React.createElement('div',{className:'ph-app'},React.createElement('div',{className:'phone-frame'},React.createElement(ThreadList,{
      sections:{pinned:[],projects:[{workspace,panes}],recents:[],archived:[]},workspaces:[workspace],
      links:[{id:'mac',name:'MacBook Pro',kind:'mac',status:'online'}],folded:f.folded,draft:null,waiting:{},busy:{},nameOf:id=>id,
      loaded:true,covered:false,now,machineIcon:()=>null,
      onToggle:key=>{f.toggled.push(key);f.folded={...f.folded,[key]:!f.folded[key]};f.render();},
      onOpen:id=>f.opened.push(id),onThreadMenu(){},onProjectMenu(){},onMachines(){},onRetry(){},archived:0,
      chats:React.createElement(ChatRows,{rows:chats,archivedCount:0,showArchived:false,folded:false,now,machines,machineIcon:()=>null,
        waiting:()=>0,working:()=>0,onFold(){},onOpen:row=>f.opened.push(row.id),onMenu(){},onArchived(){}}),
    }))));
    f.render();
  </script></body></html>`;
  const server=await createServer({cacheDir:path.join(temp,'cache'),logLevel:'error',server:{port:0},plugins:[{name:'sub-thread-rows-fixture',configureServer(server){server.middlewares.use('/sub-thread-rows',async(_req,res)=>{res.setHeader('Content-Type','text/html');res.end(await server.transformIndexHtml('/sub-thread-rows',html));});}}]});
  try {
    await server.listen();
    const main=path.join(temp,'main.cjs');
    fs.writeFileSync(main,`
      const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');
      app.whenReady().then(async()=>{try{
        const win=new BrowserWindow({show:false,width:393,height:852,webPreferences:{backgroundThrottling:false}});
        const run=fn=>win.webContents.executeJavaScript('('+fn.toString()+')()');
        const wait=async fn=>{for(let i=0;i<400;i++){if(await run(fn))return;await new Promise(r=>setTimeout(r,25));}throw Error('Timed out '+fn);};
        await win.loadURL('http://localhost:${server.httpServer.address().port}/sub-thread-rows');
        await wait(()=>!!document.querySelector('.ph-tl-in .ph-tl-fold') && !!document.querySelector('.ph-chats .ph-tl-sub'));
        await run(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
        const measure=()=>run(()=>{
          const box=el=>{const b=el.getBoundingClientRect();return {l:b.left,t:b.top,r:b.right,b:b.bottom,h:b.height};};
          const rowIn=(scope,title)=>[...document.querySelectorAll(scope+' .ph-tl-thread')].find(row=>row.querySelector('.ph-tl-name').textContent===title);
          const read=(scope,parent,child,sibling)=>{
            const p=rowIn(scope,parent),c=rowIn(scope,child),s=rowIn(scope,sibling);
            return {parentName:box(p.querySelector('.ph-tl-name')),childName:box(c.querySelector('.ph-tl-name')),siblingName:box(s.querySelector('.ph-tl-name')),
              childRow:box(c),siblingRow:box(s),mark:box(c.querySelector('.ph-tl-sub-mark')),inlineStyle:c.getAttribute('style')};
          };
          const fold=document.querySelector('.ph-tl-in .ph-tl-fold');
          return {work:read('.ph-tl-in','Code Review','Can you read the parent','Mobile UI Updates'),chats:read('.ph-chats','Weekend plans','Packing list','Recipes'),
            fold:box(fold),foldIcon:box(fold.querySelector('svg'))};
        });
        const g=await measure();
        for(const [where,m] of [['Work threads',g.work],['Chats',g.chats]]){
          assert.equal(m.inlineStyle,null,where+': no inline padding overrides the stylesheet');
          assert.ok(Math.abs(m.parentName.l-m.siblingName.l)<0.5,where+': the parent title lines up with its siblings '+JSON.stringify(m));
          assert.ok(m.childName.l>=m.siblingName.l+12,where+': a sub-thread title steps in past its siblings '+JSON.stringify(m));
          assert.ok(Math.abs(m.childRow.h-m.siblingRow.h)<0.5,where+': a sub-thread row is as tall as its siblings '+JSON.stringify(m));
          assert.ok(m.mark.t>=m.childName.t&&m.mark.b<=m.childName.b,where+': ↳ sits on the title line '+JSON.stringify(m));
          assert.ok(m.mark.r<=m.childName.l&&m.mark.l>=m.siblingName.l-0.5,where+': ↳ sits where sibling titles start, before its own '+JSON.stringify(m));
        }
        assert.ok(g.fold.r<=g.work.parentName.l,'the disclosure stays in the margin '+JSON.stringify(g));
        assert.ok(g.foldIcon.t>=g.work.parentName.t&&g.foldIcon.b<=g.work.parentName.b,'the disclosure lines up with the parent title '+JSON.stringify(g));

        // Recent is flat and sorted by activity, so a sub-thread isn't under its parent: its ↳ rides inline before its title.
        const recent=await run(()=>{
          const box=el=>{const b=el.getBoundingClientRect();return {l:b.left,t:b.top,r:b.right,b:b.bottom,h:b.height};};
          const row=title=>[...document.querySelectorAll('.ph-tl > .ph-tl-thread')].find(r=>r.querySelector('.ph-tl-name').textContent===title);
          const c=row('Can you read the parent'),p=row('Code Review');
          const mark=c.querySelector('.ph-tl-sub-inline');
          const text=document.createRange();text.selectNodeContents(c.querySelector('.ph-tl-name').lastChild);
          return {hasMark:!!mark,parentMarks:p.querySelectorAll('svg').length,hanging:c.querySelectorAll('.ph-tl-sub-mark').length,
            mark:mark&&box(mark),text:box(text),childName:box(c.querySelector('.ph-tl-name')),parentName:box(p.querySelector('.ph-tl-name')),
            childRow:box(c),parentRow:box(p)};
        });
        assert.ok(recent.hasMark,'Recent: a sub-thread shows the ↳ '+JSON.stringify(recent));
        assert.equal(recent.parentMarks,0,'Recent: a top-level thread has no ↳');
        assert.equal(recent.hanging,0,'Recent: no hanging ↳ from the project layout');
        assert.ok(recent.mark.r<=recent.text.l&&recent.mark.l>=recent.childName.l-0.5,'Recent: ↳ sits left of the title text '+JSON.stringify(recent));
        assert.ok(recent.mark.t>=recent.childName.t&&recent.mark.b<=recent.childName.b,'Recent: ↳ sits on the title line '+JSON.stringify(recent));
        assert.ok(Math.abs(recent.childName.l-recent.parentName.l)<0.5,'Recent: the row itself is not stepped in '+JSON.stringify(recent));
        assert.ok(Math.abs(recent.childRow.h-recent.parentRow.h)<0.5,'Recent: the row stays one line '+JSON.stringify(recent));

        await run(()=>document.querySelector('.ph-tl-in .ph-tl-fold').click());
        await wait(()=>!document.querySelector('.ph-tl-in [data-sub-thread]'));
        assert.deepEqual(await run(()=>window.fixture.toggled),['sub:mac:p1']);
        assert.deepEqual(await run(()=>window.fixture.opened),[],'folding does not open the parent');
        assert.equal(await run(()=>document.querySelector('.ph-tl-in .ph-tl-fold').getAttribute('aria-expanded')),'false');
        const folded=await measure().catch(()=>null);
        assert.equal(folded,null,'the folded child is gone from the project');
        assert.ok(Math.abs(await run(()=>{const names=[...document.querySelectorAll('.ph-tl-in .ph-tl-name')];return names[0].getBoundingClientRect().left-names[1].getBoundingClientRect().left;}))<0.5,'folded, the parent still lines up');
        win.destroy();app.exit(0);
      }catch(error){console.error(error.stack);app.exit(1);}});
    `);
    const result=await runElectronScenario(electron,main,temp,{attempts:1});
    assert.equal(result.code,0,result.output);
  }finally{await server.close();fs.rmSync(temp,{recursive:true,force:true});}
});
