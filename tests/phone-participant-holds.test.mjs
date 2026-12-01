import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

// Run the phone entry point with a paired Host which already holds Maya.
const html = `<div id="root"></div><script type="module">
import React from "react";
import { createRoot } from "react-dom/client";
import { PhoneApp } from "/src/phone/PhoneApp.tsx";
import { machinesKey } from "/src/phoneRules.ts";
const maya = {id:"maya",display_name:"Maya",persona:"",access:"read",backend:{kind:"scripted",lines:["[pass]"]}};
const sam = {...maya,id:"sam",display_name:"Sam"};
const session = {version:1,workspaces:[{id:"w",name:"Project",path:"/tmp/p"}],panes:[{id:"r",workspaceId:"w",kind:"chat",title:"Held work",activeAt:Date.now()}],profiles:[maya,sam],activeWorkspace:"w",focusedPane:"r",section:"threads",layout:"top"};
let seq = 0;
const holds = {participants:{maya:{pauseId:"pause-from-mac",queue:[]}},requests:{old:{participant:"maya",keepDefault:true}},receipts:{earlier:["old"]}};
const snapshot = {participants:[maya,sam],options:{policy:"mention",max_bot_hops:0},transcript:[{speaker:{kind:"human"},text:"original work",seq:0}],pins:[],usage:{},changes:[],participantHolds:holds,clientMessages:{old:{humanSeq:0,state:"interrupted",replySeqs:[]}}};
window.calls = [];
let loseRetryReply = true;
window.WebSocket = class {
  listeners = {};
  constructor(){window.socket=this; setTimeout(()=>this.emit("open",{}),0);}
  addEventListener(name,fn){(this.listeners[name]??=[]).push(fn);}
  emit(name,event){for(const fn of this.listeners[name]??[]) fn(event);}
  close(){this.emit("close",{});}
  send(line) {
    const frame=JSON.parse(line), args=frame.args; window.calls.push(frame); let ok=null, changed=false;
    switch(frame.cmd) {
      case "hello": ok={protocol:1,host_id:"h",boot_id:"boot",last_seq:seq,resumed:false,capabilities:["participant_holds_v1"]};break;
      case "session_load": ok=session;break;
      case "room_state": ok={snapshot,active:[],approvals:[],questions:[]};break;
      case "room_targets": ok=args.text.includes("@maya")?["maya"]:["sam"];break;
      case "room_hold_post":
        if(args.text==="original work" && loseRetryReply) {
          loseRetryReply=false;
          setTimeout(()=>this.close(),0);
          return;
        }
        if(holds.participants[args.participant]) holds.participants[args.participant].queue.push({id:args.messageId,text:args.text});
        ok={state:holds.participants[args.participant]?"held":"running"}; changed=true;break;
      case "room_hold_edit": holds.participants.maya.queue.find(r=>r.id===args.messageId).text=args.text;changed=true;break;
      case "room_hold_remove": holds.participants.maya.queue=holds.participants.maya.queue.filter(r=>r.id!==args.messageId);changed=true;break;
      case "room_hold_resume": delete holds.participants.maya;changed=true;break;
      case "library_list":case "personal_list":case "monitor_list":case "agents_detect":case "agent_models":case "room_bot_models": ok=[];break;
    }
    setTimeout(()=>{this.emit("message",{data:JSON.stringify({id:frame.id,ok})});
      if(changed)this.emit("message",{data:JSON.stringify({seq:++seq,event:"room-event",payload:{room:"r",event:{type:"state_changed"}}})});
    },0);
  }
};
localStorage.clear();sessionStorage.clear();
localStorage.setItem(machinesKey(),JSON.stringify([{id:"local",name:"Test Mac",kind:"mac",url:"ws://fixture",token:"token"}]));
localStorage.setItem("apex-deck.phone.session.v1",JSON.stringify(session));
createRoot(document.querySelector("#root")).render(React.createElement(PhoneApp));
</script>`;

async function scenario(url) {
  const { app, BrowserWindow } = require("electron");
  const assert = require("node:assert/strict");
  await app.whenReady();
  const win = new BrowserWindow({ show: false, width: 430, height: 900, webPreferences: { backgroundThrottling: false } });
  const read = js => win.webContents.executeJavaScript(js);
  const wait = async expression => {
    for (let i = 0; i < 500; i++) {
      if (await read(expression)) return;
      await new Promise(resolve => setTimeout(resolve, 25));
    }
    throw Error(expression + " timed out. " + await read("document.body.innerText"));
  };
  const click = text => read(`[...document.querySelectorAll('button')].find(b=>b.textContent===${JSON.stringify(text)}).click()`);
  const change = (selector, value) => read(`(() => { const input = document.querySelector(${JSON.stringify(selector)}); Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(input,${JSON.stringify(value)}); input.dispatchEvent(new Event('input',{bubbles:true})); })()`);
  try {
    await win.loadURL(url);
    await wait("document.querySelector('.ph-tl-thread')");
    await read("document.querySelector('.ph-tl-thread').click()");
    await wait("document.body.innerText.includes('Maya is paused')");
    await click("Tag Maya");
    await wait("document.querySelector('textarea').value.includes('@maya')");
    await change("textarea", "@maya held from phone");
    await wait("document.querySelector('.ph-send:not(:disabled)')");
    await read("document.querySelector('.ph-send').click()");
    await wait("document.querySelector('.ph-held-row')?.innerText.includes('@maya held from phone')");
    await click("Edit");
    await wait("document.querySelector('.ph-held-row textarea')");
    await change(".ph-held-row textarea", "edited");
    await click("Save");
    await wait("document.querySelector('.ph-held-row .ph-msg')?.innerText==='edited'");
    await read("socket.close()");
    await wait("calls.filter(c=>c.cmd==='hello').length >= 2 && ![...document.querySelectorAll('button')].find(b=>b.textContent==='Resume Maya')?.disabled");
    await click("Remove");
    await wait("!document.querySelector('.ph-held-row')");
    await click("Resume Maya");
    await wait("!document.body.innerText.includes('Maya is paused')");
    await click("Retry reply");
    await wait("calls.filter(c=>c.cmd==='room_hold_post').length===2");
    await wait("calls.filter(c=>c.cmd==='hello').length >= 3 && [...document.querySelectorAll('button')].some(b=>b.textContent==='Check delivery' && !b.disabled)");
    await click("Check delivery");
    await wait("calls.filter(c=>c.cmd==='room_hold_post').length===3");
    const commands = await read("calls.filter(c=>c.cmd.startsWith('room_hold_'))");
    const [sent, edited, removed, resumed, retried, checked] = commands.map(c => c.args);
    assert.equal(sent.participant, "maya");
    assert.equal(edited.messageId, sent.messageId);
    assert.equal(removed.messageId, sent.messageId);
    for (const action of [edited, removed, resumed]) assert.equal(action.pauseId, "pause-from-mac");
    assert.equal(retried.participant, "maya", "room default points to Sam");
    assert.equal(retried.text, "original work");
    assert.equal(retried.keepDefault, true);
    assert.notEqual(retried.messageId, "old");
    assert.notEqual(retried.messageId, sent.messageId);
    assert.deepEqual(checked, retried, "checking an uncertain reply repeats the identical request");
    app.exit(0);
  } catch (error) { console.error(error); app.exit(1); }
}

test("paired phone holds typed work, edits across reconnect, resumes the observed pause and retries interrupted work", { timeout: 90000 }, async () => {
  const temp = await mkdtemp(path.join(tmpdir(), "phone-work-hold-"));
  const server = await createServer({ cacheDir: path.join(temp,"vite"), server:{port:0}, logLevel:"error", plugins:[{
    name:"phone-work-hold",
    configureServer(server) {
      server.middlewares.use("/__hold",async (_req,res) => { res.setHeader("Content-Type","text/html"); res.end(await server.transformIndexHtml("/__hold",html)); });
    },
  }] });
  try {
    await server.listen();
    const url = `http://localhost:${server.httpServer.address().port}/__hold`;
    const main = path.join(temp,"main.cjs");
    await writeFile(main, `(${scenario.toString()})(${JSON.stringify(url)})`);
    const result = await runElectronScenario(electron, main, temp, { attempts:1 });
    assert.equal(result.code,0,result.output);
  } finally {
    await server.close();
    await rm(temp,{recursive:true,force:true,maxRetries:5,retryDelay:100});
  }
});
