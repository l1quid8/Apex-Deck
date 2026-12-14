import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import electron from "electron";
import { createServer } from "vite";
import { runElectronScenario } from "./helpers/electron-test.mjs";

test(
  "phone mic controls survive thread switches and never submit the composer",
  { timeout: 150000 },
  async () => {
    const temp = fs.mkdtempSync(path.join(os.tmpdir(), "phone-voice-ui-"));
    const html = `<html><body><div id="root"></div><script type="module">
 import React,{useState} from 'react';import{createRoot}from'react-dom/client';import{VoiceCall}from'/src/phone/VoiceCall.tsx';
 let state={status:'off',voices:['am_michael','bf_emma'],muted:false};const listeners=new Set();const emit=()=>listeners.forEach(f=>f());const scope={hostId:'h',roomId:'r',participantId:'null'};let settings={silenceMs:700,look:'bar',preferences:{}};window.submits=0;window.starts=[];window.switched=[];window.saved=[];
 const voice={engine:()=>"local",refreshSettings:()=>window.held?new Promise(r=>{window.release=r;}):Promise.resolve(),startWanted:()=>{const mine=window.endings;return()=>mine===window.endings;},controller:{getState:()=>state,start:async s=>{window.starts.push(s);state={...state,status:'listening',scope:s,startedAt:Date.now()};emit();},switchAgent:async s=>{window.switched.push(s);state={...state,scope:s,status:"listening",candidates:undefined,threadQuery:undefined};emit();},mute:m=>{state={...state,muted:m};emit();},end:async()=>{state={...state,status:'off',scope:undefined};emit();},preview(){}},subscribe:f=>{listeners.add(f);return()=>listeners.delete(f);},view:()=>({weak:false,attention:false}),settings:()=>settings,settingsFor:()=>settings,look:()=>settings.look,save:(s,h)=>{window.saved.push(h);settings=s;emit();},candidates:(hostId,roomId)=>roomId==='r3'?[{hostId,roomId,participantId:'a',profileId:'a',name:'Ann',aliases:[]},{hostId,roomId,participantId:'b',profileId:'b',name:'Bo',aliases:[]}]:[{hostId,roomId,participantId:hostId==='h'?'null':'other',profileId:'null',name:hostId==='h'?'Null':'Other',aliases:[]}]};window.ambiguous=()=>{state={...state,status:'needs-attention',candidates:[{...scope,profileId:'null',name:'Null',roomTitle:'Current thread'}, {hostId:'h2',roomId:'r2',participantId:'other',profileId:'other',name:'Other',roomTitle:'Other thread'}]};emit();};window.uncertain=()=>{state={...state,status:'needs-attention',threadQuery:'voise calls',candidates:[{...scope,profileId:'null',name:'Null',aliases:[],roomTitle:'Voice calls'}]};emit();};const link={status:async()=>({installed:true,supported:true})};
 function Sheet(p){return React.createElement('section',{role:'dialog'},React.createElement('h2',null,p.title),React.createElement('button',{type:'button',onClick:p.onClose},'Close'),p.children);}
 function App(){const[room,setRoom]=useState('r');window.room=setRoom;const host=room==='r2'?'h2':'h';return React.createElement('div',{className:'ph-app'},React.createElement('form',{onSubmit:e=>{e.preventDefault();window.submits++;}},React.createElement(VoiceCall,{voice,hostId:host,roomId:room,machine:'Server',link,canSetUp:true,disabled:false,Sheet}),React.createElement('button',{type:'submit'},'Send')));}
 createRoot(document.getElementById('root')).render(React.createElement(App));window.ready=true;
 </script></body></html>`;
    const server = await createServer({
      cacheDir: path.join(temp, "cache"),
      server: { port: 0 },
      logLevel: "error",
      plugins: [
        {
          name: "voice-ui",
          configureServer(s) {
            s.middlewares.use("/__voice_ui", async (_q, r) => {
              r.setHeader("Content-Type", "text/html");
              r.end(await s.transformIndexHtml("/__voice_ui", html));
            });
          },
        },
      ],
    });
    await server.listen();
    const url = `http://localhost:${server.httpServer.address().port}/__voice_ui`;
    const main = path.join(temp, "main.cjs");
    fs.writeFileSync(
      main,
      `
 const{app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');app.whenReady().then(async()=>{const win=new BrowserWindow({show:false,width:393,height:852});const run=s=>win.webContents.executeJavaScript(s);const wait=async s=>{for(let i=0;i<100;i++){if(await run(s))return;await new Promise(r=>setTimeout(r,20));}throw Error('Timed out '+s);};try{await win.loadURL(${JSON.stringify(url)});const q=s=>run('!!document.querySelector('+JSON.stringify(s)+')');const click=async t=>assert.equal(await run('(()=>{const b=[...document.querySelectorAll("button")].find(b=>b.textContent==='+JSON.stringify(t)+'||b.getAttribute("aria-label")==='+JSON.stringify(t)+');if(!b)return document.body.innerText;b.click();return "ok"})()'),'ok','button '+t);await wait('window.ready&&document.querySelector(".ph-call-mic")');await run('window.endings=0;window.held=true;document.querySelector(".ph-call-mic").click()');await wait('!!window.release');await run('window.endings++;window.held=false;window.release()');await new Promise(r=>setTimeout(r,100));assert.equal(await run('window.starts.length'),0,'a tap cancelled while it waits never starts');await run('document.querySelector(".ph-call-mic").click()');await wait('!!document.querySelector(".ph-call-pill")');assert.equal(await run('window.starts.length'),1,'one bot starts straight away into the in-box pill regardless of saved look');assert.equal(await q('.ph-call-strip'),false);assert.equal(await q('[role=dialog]'),false);await run('document.querySelector(".ph-call-pill-mid").click()');await wait('document.querySelector("[role=dialog]")?.textContent.includes("Call with Null")');assert.equal(await q('form [role=dialog]'),false,'the sheet sits outside the composer');assert.equal(await run('document.querySelector("[role=dialog]").textContent.includes("Call controls")'),false,'call look switcher is removed on phone');await click('Close');await wait('!document.querySelector("[role=dialog]")');await run('document.querySelector(".ph-call-pill [aria-label=Mute]").click()');await wait('!!document.querySelector(".ph-call-pill.muted [aria-label=Unmute]")');await run('document.querySelector(".ph-call-pill-mid").click()');await wait('document.querySelector("[role=dialog]")?.textContent.includes("Unmute")');await click('Unmute');await wait('document.querySelector("[role=dialog]")?.textContent.includes("Mute")&&!document.querySelector(".ph-call-pill.muted")');await run('window.ambiguous()');await wait('[...document.querySelectorAll(".ph-call-seg button")].some(b=>b.textContent==="Other · Other thread")');await click('Other · Other thread');await wait('window.switched.length===1');assert.equal(await run('window.switched[0].participantId'),'other');await wait('!document.querySelector("[role=dialog]")');await run('window.room("r3")');await wait('!document.querySelector(".ph-call-pill")');await run('document.querySelector(".ph-call-mic").click()');await wait('document.querySelector("[role=dialog]")?.textContent.includes("Call who?")');await click('Bo');await wait('window.starts.length===2');assert.equal(await run('window.switched.length'),1,'a call on another machine is replaced, not moved');await run('window.room("r")');await wait('!document.querySelector(".ph-call-pill")');await run('document.querySelector(".ph-call-mic").click()');await wait('window.switched.length===2');assert.equal(await run('window.starts.length'),2,'a call elsewhere on this machine moves here instead of starting again');assert.equal(await run('window.submits'),0);await run('window.uncertain()');await wait('document.querySelector(\"[role=dialog] h2\")?.textContent===\"Which thread?\"');assert.equal(await run('document.querySelector(\"[role=dialog]\").textContent.includes(\"voise calls\")'),true,'the heard thread is visible');await wait('[...document.querySelectorAll(\".ph-call-seg button\")].some(b=>b.textContent.includes(\"Voice calls\"))');assert.equal(await run('window.switched.length'),2,'an uncertain singleton waits for a choice');await run('[...document.querySelectorAll(\".ph-call-seg button\")].find(b=>b.textContent.includes(\"Voice calls\")).click()');await wait('window.switched.length===3');assert.equal(await run('window.switched[2].roomTitle'),'Voice calls');app.exit(0);}catch(e){console.error(e.stack);app.exit(1);}});
 `,
    );
    try {
      const result = await runElectronScenario(electron, main, temp);
      assert.equal(result.code, 0, result.output);
    } finally {
      await server.close();
      fs.rmSync(temp, { recursive: true, force: true });
    }
  },
);

test(
  "header-banner VoiceCall stays out of the composer, reports connecting state, and clears stale scope when setup/error sheet closes",
  { timeout: 150000 },
  async () => {
    const temp = fs.mkdtempSync(path.join(os.tmpdir(), "phone-voice-banner-"));
    const html = `<html><body><div id="root"></div><script type="module">
 import React, { useState } from 'react';
 import { createRoot } from 'react-dom/client';
 import { VoiceCall } from '/src/phone/VoiceCall.tsx';
 let state = { status: 'off', voices: ['am_michael'], muted: false };
 const listeners = new Set();
 const emit = () => listeners.forEach(f => f());
 const scope = { hostId: 'h', roomId: 'assistant:alfred', participantId: 'alfred' };
 let settings = { silenceMs: 700, look: 'pill', preferences: {} };
 window.ends = 0;
 window.starts = 0;
 window.held = false;
 window.installed = true;
 const voice = {
   engine: () => 'local',
   refreshSettings: () => window.held ? new Promise(r => { window.release = r; }) : Promise.resolve(),
   startWanted: () => () => true,
   controller: {
     getState: () => state,
     start: async s => {
       window.starts++;
       state = { ...state, status: 'listening', scope: s, startedAt: Date.now(), muted: false, error: undefined };
       emit();
     },
     switchAgent: async s => { state = { ...state, scope: s, status: 'listening' }; emit(); },
     mute: m => { state = { ...state, muted: m }; emit(); },
     end: async () => {
       window.ends++;
       state = { ...state, status: 'off', scope: undefined, startedAt: undefined, muted: false, error: undefined };
       emit();
     },
     preview() {},
   },
   subscribe: f => { listeners.add(f); return () => listeners.delete(f); },
   view: () => ({ weak: false, attention: false }),
   settings: () => settings,
   settingsFor: () => settings,
   look: () => settings.look,
   save: s => { settings = s; emit(); },
   candidates: (hostId, roomId) => [{ hostId, roomId, participantId: 'alfred', profileId: roomId, name: 'Alfred', aliases: [] }],
 };
 window.failCall = () => {
   state = { ...state, status: 'error', scope, error: 'Connection lost' };
   emit();
 };
 window.needSetup = () => {
   window.installed = false;
   state = { ...state, status: 'setup', scope };
   emit();
 };
 window.voiceState = () => state;
 const link = { status: async () => ({ installed: window.installed, supported: true, downloadBytes: 1000 }) };
 function Sheet(p) {
   return React.createElement('section', { role: 'dialog' },
     React.createElement('h2', null, p.title),
     React.createElement('button', { type: 'button', onClick: p.onClose }, 'Close'),
     p.children,
   );
 }
 function App() {
   const [headerTarget, setHeaderTarget] = useState(null);
   const [bannerTarget, setBannerTarget] = useState(null);
   return React.createElement('div', { className: 'ph-app' },
     React.createElement('header', { className: 'test-header' },
       React.createElement('span', { ref: setHeaderTarget }),
     ),
     React.createElement('div', { className: 'test-banner-slot', ref: setBannerTarget }),
     React.createElement('form', { className: 'test-composer' },
       React.createElement(VoiceCall, {
         voice,
         hostId: 'h',
         roomId: 'assistant:alfred',
         machine: 'Mac',
         link,
         canSetUp: true,
         disabled: false,
         button: false,
         header: headerTarget ? {
           target: headerTarget,
           render: (onClick, live, connecting) => React.createElement('button', {
             type: 'button',
             className: 'test-call-btn',
             'data-live': String(live),
             'data-connecting': String(Boolean(connecting)),
             onClick,
           }, live ? 'In call' : connecting ? 'Connecting' : 'Call'),
         } : undefined,
         banner: bannerTarget,
         inHeaderBanner: true,
         Sheet,
       }),
     ),
   );
 }
 createRoot(document.getElementById('root')).render(React.createElement(App));
 window.ready = true;
 </script></body></html>`;
    const server = await createServer({
      cacheDir: path.join(temp, "cache"),
      server: { port: 0 },
      logLevel: "error",
      plugins: [
        {
          name: "voice-banner-ui",
          configureServer(s) {
            s.middlewares.use("/__voice_banner", async (_q, r) => {
              r.setHeader("Content-Type", "text/html");
              r.end(await s.transformIndexHtml("/__voice_banner", html));
            });
          },
        },
      ],
    });
    await server.listen();
    const url = `http://localhost:${server.httpServer.address().port}/__voice_banner`;
    const main = path.join(temp, "main.cjs");
    fs.writeFileSync(
      main,
      `
 const { app, BrowserWindow } = require('electron');
 const assert = require('node:assert/strict');
 app.whenReady().then(async () => {
   const win = new BrowserWindow({ show: false, width: 393, height: 852 });
   const run = s => win.webContents.executeJavaScript(s);
   const wait = async s => {
     for (let i = 0; i < 100; i++) {
       if (await run(s)) return;
       await new Promise(r => setTimeout(r, 20));
     }
     throw Error('Timed out ' + s);
   };
   try {
     await win.loadURL(${JSON.stringify(url)});
     await wait('window.ready && !!document.querySelector(".test-call-btn")');
     assert.equal(await run('document.querySelector(".test-composer").children.length'), 0, 'no composer pill or mic when idle');
     assert.equal(await run('document.querySelector(".test-call-btn").dataset.live'), 'false');
     assert.equal(await run('document.querySelector(".test-call-btn").dataset.connecting'), 'false');
     assert.equal(await run('!!document.querySelector(".ph-call-dot-banner")'), false);

     // Connecting state is forwarded while tap() awaits refreshSettings.
     await run('window.held = true; document.querySelector(".test-call-btn").click()');
     await wait('!!window.release && document.querySelector(".test-call-btn").dataset.connecting === "true"');
     assert.equal(await run('document.querySelector(".test-call-btn").dataset.live'), 'false');
     assert.equal(await run('document.querySelector(".test-composer").children.length'), 0);

     // Release -> call goes live in the header banner, never inside the composer.
     await run('window.held = false; window.release()');
     await wait('!!document.querySelector(".test-banner-slot .ph-call-dot-banner")');
     assert.equal(await run('document.querySelector(".test-call-btn").dataset.live'), 'true');
     assert.equal(await run('document.querySelector(".test-call-btn").dataset.connecting'), 'false');
     assert.equal(await run('!!document.querySelector(".ph-call-pill")'), false, 'never renders in-composer call pill');
     assert.equal(await run('!!document.querySelector(".ph-call-mic")'), false, 'never renders in-composer call mic');
     assert.equal(await run('document.querySelector(".test-composer").children.length'), 0, 'composer stays empty of voice controls');

     // Banner Mute toggles muted state and styling.
     await run('document.querySelector(".ph-call-dot-banner [aria-label=Mute]").click()');
     await wait('!!document.querySelector(".ph-call-dot-banner.muted [aria-label=Unmute]")');

     // Banner middle opens Call settings and hides Call controls look selector.
     await run('document.querySelector(".ph-call-dot-banner-tap").click()');
     await wait('document.querySelector("[role=dialog]")?.textContent.includes("Call with Alfred")');
     assert.equal(await run('document.querySelector("[role=dialog]").textContent.includes("Call controls")'), false, 'look selector hidden when inHeaderBanner');
     await run('[...document.querySelectorAll("[role=dialog] button")].find(b => b.textContent === "Close").click()');
     await wait('!document.querySelector("[role=dialog]")');

     // Banner End call ends the call and unmounts the banner.
     await run('document.querySelector(".ph-call-dot-banner [aria-label=\\'End call\\']").click()');
     await wait('!document.querySelector(".ph-call-dot-banner") && document.querySelector(".test-call-btn").dataset.live === "false"');
     assert.equal(await run('window.ends'), 1);

     // Dismissing the error sheet calls voice.controller.end() to clear stale scope.
     await run('window.failCall()');
     await wait('document.querySelector("[role=dialog]")?.textContent.includes("Connection lost")');
     await run('[...document.querySelectorAll("[role=dialog] button")].find(b => b.textContent === "Close").click()');
     await wait('!document.querySelector("[role=dialog]") && window.ends === 2');
     assert.equal(await run('window.voiceState().status'), 'off');
     assert.equal(await run('window.voiceState().scope'), undefined);

     // Dismissing the setup sheet also calls voice.controller.end() to clear stale scope.
     await run('window.needSetup()');
     await wait('document.querySelector("[role=dialog]")?.textContent.includes("Voice calls on Mac")');
     await run('[...document.querySelectorAll("[role=dialog] button")].find(b => b.textContent === "Close").click()');
     await wait('!document.querySelector("[role=dialog]") && window.ends === 3');
     assert.equal(await run('window.voiceState().status'), 'off');
     assert.equal(await run('window.voiceState().scope'), undefined);

     app.exit(0);
   } catch (e) {
     console.error(e.stack);
     app.exit(1);
   }
 });
 `,
    );
    try {
      const result = await runElectronScenario(electron, main, temp);
      assert.equal(result.code, 0, result.output);
    } finally {
      await server.close();
      fs.rmSync(temp, { recursive: true, force: true });
    }
  },
);
