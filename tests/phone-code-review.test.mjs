import assert from "node:assert/strict";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

test("phone More filters tiles and opens an attention PR on the selected machine", { timeout: 120000 }, async () => {
  const temp = await fs.mkdtemp(path.join(os.tmpdir(), "apex-phone-review-"));
  const fixture = `<html><meta name="viewport" content="width=device-width,initial-scale=1"><div id="root"></div>
    <script type="module">
    import React from 'react'; import {createRoot} from 'react-dom/client';
    import {PhoneMore} from '/src/phone/PhoneMore.tsx';
    import {PhoneCodeReview} from '/src/phone/PhoneCodeReview.tsx';
    import '/src/styles.css'; import '/src/phone/phone.css';
    const projects = ['local', 'server', 'empty', 'notes'].map(hostId => ({id:hostId, hostId, name:'Repo', path:'/repo'}));
    const hosts = ['local', 'server', 'empty', 'notes'].map(id => ({machine:{id, name:id}, backend:{onRoomEvent:async () => () => {},call:async (cmd, args) => {
      if(cmd === 'project_triage_reviewers') return {reviewers:[{id:'p2',name:'Negron',provider:'Claude Code',model:'Sonnet',access:'full',linked:false,eligible:true,destination:'PR #2 · Negron'}]};
      if(cmd === 'project_triage_dispatch_review') {
        window.dispatched = {id,...args};
        return {roomId:'review-2',reviewerName:'Negron',status:'requested'};
      }
      if(cmd === 'project_triage_merge') {
        window.merged = {id,...args};
        return {number:args.number,base:'main',sha:'12345678'.repeat(5),message:'Merged PR #'+args.number+' into main at 12345678.'};
      }
      if(cmd === 'project_triage_diff') return { text:'diff --git a/a.ts b/a.ts\\nindex 1..2\\n--- a/a.ts\\n+++ b/a.ts\\n@@ -1 +1 @@\\n-before\\n+after'+('\\n unchanged').repeat(6)+'\\n@@ -25 +25 @@'+('\\n unchanged').repeat(5), comments:[{author:'sam',body:'Looks good'}], truncated:false };
      if(cmd !== 'project_triage_queue') throw new Error(cmd);
      if(id==='notes') throw new Error('fatal: not a git repository');
      const passing = {checks:'passed', mergeReady:true, checkDetails:{total:4, passed:4, failed:0, firstFailedName:null}};
      const failing = {checks:'failed', mergeReady:false, checkDetails:{total:4, passed:2, failed:2, firstFailedName:'menu-pos.test'}};
      return {repository:'owner/repo',items:(id==='empty'?[]:[1,2]).map(number => ({
        ...(id==='local' && number===2 ? failing : passing),
        number, title:id+' PR '+number, needsAttention:number===2, head:'abc', baseHead:'def', branch:'feature/'+'long-branch-name-'.repeat(8), base:'main',
        description:'Explain the change.',review:'',mergeState:'CLEAN',roomId:number===1?'room':null,
        workflow:number===1?{head:'abc',branch:'feature/'+'long-branch-name-'.repeat(8),repo:'owner/repo',pr:1,phase:'ready'}:null,builderName:number===1?'Asstra':null,viewerIsAuthor:true,author:'tester',additions:1,deletions:1
      }))};
    }}}));
    function App(){
      const [screen, setScreen] = React.useState(location.search ? 'review' : 'more');
      const [single,setSingle] = React.useState(location.search === "?cold-single"); window.single=()=>{setScreen("more");setSingle(true);};
      const props = { hosts:single?hosts.slice(0,1):hosts, workspaces:projects, covered:false };
      const page=screen==='review' ? React.createElement(PhoneCodeReview,{...props,onClose:()=>setScreen('more'),onOpenRoom:(host,room)=>{window.opened=[host,room]}})
        : React.createElement(PhoneMore,{...props,onOpen:setScreen});
      return React.createElement('div',{className:'ph-app'},React.createElement('div',{className:'phone-frame'},page));
    }
    createRoot(document.getElementById('root')).render(React.createElement(App));
    </script></html>`;
  const server = await createServer({ cacheDir: path.join(temp, "cache"), logLevel: "error", server: { port: 0 }, plugins: [{
    name: "phone-review-fixture",
    configureServer(server) {
      server.middlewares.use("/fixture", async (_, res) => {
        res.setHeader("Content-Type", "text/html");
        res.end(await server.transformIndexHtml("/fixture", fixture));
      });
    },
  }] });
  try {
    await server.listen();
    const main = path.join(temp, "main.cjs");
    await fs.writeFile(main, `
      const {app,BrowserWindow}=require('electron'); const assert=require('node:assert/strict');
      app.whenReady().then(async()=>{
        try {
          const win=new BrowserWindow({width:393,height:852,show:false,webPreferences:{backgroundThrottling:false}});
          const run=fn=>win.webContents.executeJavaScript('('+fn.toString()+')()');
          const wait=async fn=>{for(let i=0;i<400;i++){if(await run(fn))return;await new Promise(r=>setTimeout(r,25));}throw Error(String(fn))};
          await win.loadURL(${JSON.stringify(server.resolvedUrls.local[0] + "fixture")});
          await wait(()=>document.querySelector('[aria-label="Code Review. 1 awaiting review"]'));
          const checkMore = async () => {
            await wait(()=>document.querySelector('.ph-more-grid button[aria-label^="Code Review."]'));
            assert.deepEqual(await run(()=>[...document.querySelectorAll('.ph-more-grid button strong')].map(el=>el.textContent).sort()),
              ['Agents','Code','Code Review','Finance','Library','Usage']);
          };
          await checkMore();
          await run(()=>document.querySelector('input').focus());
          await win.webContents.insertText('awaiting');
          await wait(()=>document.querySelectorAll('.ph-more-grid button').length===1);
          await run(()=>document.querySelector('.ph-more-grid button').click());
          await wait(()=>document.querySelector('.cr-content h2')?.textContent==='local PR 2');
          assert.equal(await run(()=>document.querySelector('.cr-state').textContent),'Open');
          assert.equal(await run(()=>document.querySelector('.cr-check').textContent),'2 checks failing');
          assert.equal(await run(()=>getComputedStyle(document.querySelector('.cr-content h2')).fontSize),'18px');
          await wait(()=>document.querySelector('.cr-file .diff')?.textContent.startsWith('@@'));
          assert.equal(await run(()=>document.querySelectorAll('.cr-file .diff-line').length),9);
          assert.equal(await run(()=>getComputedStyle(document.querySelector('.cr-expand')).borderRadius),'0px');
          assert.ok(await run(()=>{
            const branch=document.querySelector('.cr-revision code');
            return branch.scrollWidth>branch.clientWidth && branch.nextElementSibling.getBoundingClientRect().top<branch.getBoundingClientRect().bottom;
          }));
          await run(()=>document.querySelector('.cr-expand').click());
          await wait(()=>document.querySelectorAll('.cr-file .diff-line').length===15);
          await run(()=>document.querySelector('.cr-expand').click());
          await wait(()=>document.querySelectorAll('.cr-file .diff-line').length===9);
          assert.equal(await run(()=>document.querySelector('.cr-file .cr-stats').textContent),'+1 −1');
          assert.ok(await run(()=>document.querySelector('.cr-feedback p').getBoundingClientRect().height > 0));
          assert.ok(await run(()=>document.querySelector('.cr-note-row button').disabled));
          await run(()=>document.querySelector('[aria-label="Choose pull request"]').click());
          assert.equal(await run(()=>document.querySelector('.cr-picker section strong').textContent),'Ready to merge · 1');
          assert.equal(await run(()=>document.querySelectorAll('.cr-picker section strong')[1].textContent),'Other open PRs · 1');
          assert.ok(await run(()=>document.querySelectorAll('.cr-picker section')[1].textContent.includes('Your PR')));
          assert.equal(await run(()=>document.querySelector('.cr-description').textContent),'Explain the change.');
          assert.ok(await run(()=>document.querySelector('.cr-pick-card').textContent.includes('owner/repo #1')));
          await run(()=>Array.from(document.querySelectorAll('button')).find(el=>el.textContent==='Switch project').click());
          await wait(()=>document.querySelectorAll('button.ph-srow').length===4);
          await wait(()=>document.querySelector('section[aria-label="empty"] button')?.textContent.includes('No open pull requests'));
          await wait(()=>document.querySelector('section[aria-label="notes"] button')?.disabled);
          await run(()=>document.querySelector('section[aria-label="server"] button').click());
          await wait(()=>document.querySelector('.cr-content h2')?.textContent==='server PR 2');
          assert.equal(await run(()=>document.querySelector('.cr-state').textContent),'Ready to merge');
          assert.ok(await run(()=>document.documentElement.scrollWidth<=innerWidth));
          await wait(()=>document.querySelector('.cr-actions .git-primary:not(:disabled)')?.textContent==='Merge to main');
          await run(()=>document.querySelector('.cr-actions .git-primary').click());
          await wait(()=>window.merged?.number===2 && document.querySelector('.cr-notice')?.textContent.includes('Merged PR #2 into main at 12345678.'));
          assert.deepEqual(await run(()=>window.merged),{id:'server',root:'/repo',repository:'owner/repo',number:2,baseHead:'def',head:'abc'});
          await run(()=>document.querySelector('.cr-note').focus());
          await win.webContents.insertText('Review the locking');
          await run(()=>document.querySelector('.cr-ask-review').click());
          await wait(()=>document.querySelector('.cr-reviewer-row'));
          assert.equal(await run(()=>document.querySelector('dialog textarea').value),'Review the locking');
          assert.ok(await run(()=>Math.abs(document.querySelector('dialog').getBoundingClientRect().bottom-innerHeight)<2));
          await run(()=>document.querySelector('.cr-reviewer-row').click());
          assert.equal(await run(()=>document.querySelector('.cr-review-destination').textContent),'Project thread · PR #2 · Negron · Full access');
          await run(()=>document.querySelector('.cr-review-send').click());
          await wait(()=>document.querySelector('.cr-review-receipt button'));
          assert.deepEqual(await run(()=>window.dispatched),{id:'server',root:'/repo',repository:'owner/repo',number:2,baseHead:'def',head:'abc',reviewer:'p2',body:'Review the locking'});
          await run(()=>document.querySelector('.cr-review-receipt button').click());
          assert.deepEqual(await run(()=>window.opened),['server','review-2']);
          await run(()=>document.querySelector('[aria-label="Choose pull request"]').click());
          assert.equal(await run(()=>document.querySelector('.cr-picker section strong').textContent),'Ready to merge · 2');
          assert.ok(await run(()=>document.querySelector('.cr-picker section').textContent.includes('server PR 2')));
          await run(()=>Array.from(document.querySelectorAll('.cr-picker button')).find(el=>el.textContent.includes('server PR 1')).click());
          await wait(()=>document.querySelector('.cr-content h2')?.textContent==='server PR 1');
          assert.equal(await run(()=>document.querySelector('.cr-check').textContent),'Checks 4/4');
          assert.equal(await run(()=>!!document.querySelector('.cr-reference .cr-author')), false);
          assert.ok(await run(()=>document.querySelector('.cr-actions').textContent.includes('Ask @Asstra to fix')));
          assert.ok(await run(()=>{
            const buttons=[...document.querySelectorAll('.cr-actions > button')];
            const dock=document.querySelector('.cr-dock').getBoundingClientRect();
            return buttons.length===3 && document.documentElement.scrollWidth<=innerWidth && buttons.every(b=>{
              const rect=b.getBoundingClientRect();
              return rect.height>=44 && rect.height<=48 && rect.right<=dock.right+1 && b.scrollWidth<=b.clientWidth+1;
            });
          }));
          assert.ok(await run(()=>{
            const link=document.querySelector('.cr-reference .cr-thread-link').getBoundingClientRect();
            const pr=document.querySelector('.cr-reference button').getBoundingClientRect();
            return link.top<pr.bottom && pr.top<link.bottom;
          }));
          await run(()=>document.querySelector('[aria-label="Close Code Review"]').click());
          await checkMore();
          await run(()=>window.single());
          await checkMore();
          assert.equal(await run(()=>document.querySelector('input').value),'');
          await run(()=>Array.from(document.querySelectorAll('.ph-more-grid button')).find(el=>el.textContent.includes('Code Review')).click());
          await wait(()=>document.querySelector('.cr-content h2')?.textContent==='local PR 2');
          await run(()=>document.querySelector('[aria-label="Close Code Review"]').click());
          await checkMore();
          await win.loadURL(${JSON.stringify(server.resolvedUrls.local[0] + "fixture?cold-single")});
          await wait(()=>document.querySelector('.cr-content h2')?.textContent==='local PR 2');
          await win.loadURL(${JSON.stringify(server.resolvedUrls.local[0] + "fixture?cold-multi")});
          await wait(()=>document.querySelectorAll('button.ph-srow').length===4 && document.body.textContent.includes('needs attention'));
          assert.equal(await run(()=>document.querySelector('.cr-content')),null);
          win.destroy();app.exit(0);
        }catch(error){console.error(error);app.exit(1);}
      });
    `);
    const result = await runElectronScenario(electron, main, temp, { attempts: 1 });
    assert.equal(result.code, 0, result.output);
  } finally {
    await server.close();
    await fs.rm(temp, { recursive: true, force: true });
  }
});
