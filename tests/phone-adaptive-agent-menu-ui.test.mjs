import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, writeFile, rm } from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { createServer } from 'vite';
import { runElectronScenario } from './helpers/electron-test.mjs';

const fixture = `
import React from 'react';
import { createRoot } from 'react-dom/client';
import { BotSheet } from '/src/phone/PhoneApp.tsx';
import { PhoneResets } from '/src/phone/PhoneResets.tsx';
import { botMeters, withPhoneChange } from '/src/phoneRules.ts';
import '/src/styles.css';
import '/src/phone/phone.css';
const root = createRoot(document.getElementById('root'));
const e = React.createElement;
const at = Math.floor(Date.now()/1000);
const week = {name:'seven_day',used_percent:25,window_minutes:10080,resets_at:at+400000};
const short = {name:'five_hour',used_percent:80,window_minutes:300,resets_at:at+15000};
const credits={available:2,credits:[{id:'first',title:'First reset',granted_at:at,expires_at:at+7200},{id:'second',title:'Second reset',granted_at:at,expires_at:at+100000}]};
const who={id:'opus',display_name:'Opussy',look:{seed:'null',color:'#ff8200'}};
const calls=[];
let variant='full', config, reported, apiModels, windows, provider, offline=false, working=true;
function select(next){
  variant=next; offline=false;
  if(next==='full'){
    provider='claude_code'; reported=[{id:'opus',label:'Opus',efforts:['low','medium','high','xhigh','max']},{id:'haiku',label:'Haiku',efforts:[]}]; apiModels=[];
    config={id:who.id,display_name:who.display_name,backend:{kind:'agent',tool:provider,model:'opus'},access:'ask',effort:'xhigh'};
    windows=[short,week];
  }else if(next==='reduced'){
    provider='gemini'; reported=[{id:'pro',label:'Pro',efforts:['low','xhigh']}]; apiModels=[];
    config={id:who.id,display_name:who.display_name,backend:{kind:'agent',tool:provider,model:'pro'},access:'read',effort:'low'}; windows=[week];
  }else if(next==='codex'){
    provider='codex'; reported=[{id:'model',efforts:['max','ultra']}]; apiModels=[];
    config={id:who.id,display_name:who.display_name,backend:{kind:'agent',tool:provider,model:'model'},access:'read',effort:'max'}; windows=[];
  }else{
    provider=null; reported=[]; apiModels=[{id:'plain',label:'Plain API',efforts:[]}];
    config={id:who.id,display_name:who.display_name,backend:{kind:'open_ai_compatible',base_url:'https://example.test/v1',model:'plain'},access:'read'};windows=[];
  }
  render();
}
const backend={supports:()=>false};
function render(){
  root.render(e(BotSheet,{
    key:variant, compact:true, who, config, reported, apiModels,
    pull:{anchor:document.getElementById('agent-chip')},
    status:working?'Working':'Ready',statusWarn:false,working,asking:false,
    meters:botMeters(provider,{used:64000,window:200000},windows,new Date()),shared:'',tokens:'12k in · 3k out · 4 turns in this thread',
    resets:variant==='full'?e(PhoneResets,{compact:true,credits,windows,provider:'Claude',tool:provider,backend,offline:offline?'Offline':'',use:async credit=>{calls.push(['reset',credit?.id]);return 'reset';}}):null,
    offline:offline?'Offline':'',accessEditable:true,
    onSave:async change=>{calls.push(change);config=withPhoneChange(config,change,reported,apiModels);render();},onMention(){calls.push('mention');},onStop(){calls.push('stop');},kick:{word:'Kick',blocked:working?'Stop this agent’s reply before removing it.':'',run(){calls.push('kick');}},onClose(){}
  }));
}
const $=s=>document.querySelector(s);
const all=s=>[...document.querySelectorAll(s)];
const check=(ok,what)=>{if(!ok)throw Error(what)};
const wait=async (fn,what)=>{for(let i=0;i<100;i++){if(fn())return;await new Promise(r=>setTimeout(r,20));}throw Error('Timed out: '+what)};
const button=(text,within=document)=>[...within.querySelectorAll('button')].find(b=>b.textContent.trim()===text);
const key=(el,name)=>el.dispatchEvent(new KeyboardEvent('keydown',{key:name,bubbles:true,cancelable:true}));
window.runMenuTest=async()=>{
  select('full');
  await wait(()=>$('.ph-sheet-agent-compact'),'compact agent sheet');
  const panel=$('.ph-sheet-agent-compact');
  const firstHeight=panel.getBoundingClientRect().height;
  const meters=$('.ph-agent-meters'), bank=$('.ph-reset-bank-summary');
  check(bank.parentElement===meters.parentElement,'usage and banks share a section');
  check(bank.getBoundingClientRect().left>meters.getBoundingClientRect().right,'bank beside meters');
  check(all('.ph-agent-meter').length===3,'context, five hour, seven day');
  check(all('.ph-agent-meter time').length===2,'both actual reset times');
  check(all('.ph-agent-bolt').length===1,'one fast bolt');
  check($('.ph-agent-bolt').parentElement.classList.contains('effort-value'),'fast beside selected reasoning');
  const reasoning=$('[aria-label=Reasoning]');
  check(reasoning.max==='5','five reported effort choices and Default');
  const icon=()=>$('.effort-thumb svg[aria-hidden=true]');
  const piece=()=>icon()?.dataset.piece;
  check(piece()==='queen','saved xHigh opens on the queen');
  check(calls.length===0,'no inherited speed write on open');
  const accessNames=all('[role=radio] .ph-agent-access-value').map(n=>n.textContent);
  check(accessNames.join()==='Read,Ask,Edit,Full','every access choice shows its name: '+accessNames);
  for(const n of all('[role=radio] .ph-agent-access-value'))check(n.getBoundingClientRect().height>0&&n.scrollWidth<=n.parentElement.clientWidth,'access name fits: '+n.textContent);
  check(bank.getAttribute('aria-label').startsWith('Banked resets, 2 left, next expires '),'VoiceOver reads the count and the next expiry');
  check($('.ph-agent-save-note').textContent.includes('Fast may cost more'),'the Fast cost shows before it is on');
  for(const s of ['.ph-agent-model','.ph-agent-bolt','.ph-agent-menu-actions button','[role=radio]','.effort-control input'])for(const el of all(s))check(el.getBoundingClientRect().height>=44,'44px touch target: '+s);
  check(!$('.ph-agent-speed-default'),'nothing to undo while the speed follows the default');
  $('.ph-agent-bolt').click();
  await wait(()=>$('.ph-agent-bolt').getAttribute('aria-pressed')==='true','fast on');
  check(calls.at(-1).speed==='fast','explicit fast');
  $('.ph-agent-bolt').click();
  await wait(()=>$('.ph-agent-bolt').getAttribute('aria-pressed')==='false','fast off');
  check(calls.at(-1).speed==='standard','explicit standard');
  $('.ph-agent-speed-default').click();
  await wait(()=>!$('.ph-agent-speed-default'),'speed follows the default again');
  check(calls.at(-1).speed===''&&!config.speed,'default speed saved');
  for(const [level,expected] of [['','pawn'],['low','rook'],['medium','knight'],['high','bishop'],['xhigh','queen'],['max','king']]){
    key(reasoning,level?'ArrowRight':'Home');
    await wait(()=>piece()===expected&&calls.at(-1).effort===level,'reasoning piece and saved level for '+expected);
  }
  bank.click();
  await wait(()=>$('.ph-bank-details .ph-reset'),'credit rows expand');
  check(all('.ph-bank-details .ph-reset').length===2,'individual credits preserved');
  check(all('.ph-bank-details time').length===2,'each credit has live timer');
  check($('.ph-bank-details').getBoundingClientRect().width>meters.getBoundingClientRect().width,'details span both columns');
  button('Use',$('.ph-bank-details')).click();
  await wait(()=>$('.ph-reset-confirm'),'reset confirmation');
  check(!calls.some(c=>Array.isArray(c)&&c[0]==='reset'),'no spending before confirmation');
  button('Cancel',$('.ph-reset-confirm')).click();
  await wait(()=>$('.ph-bank-details .ph-reset'),'cancel returns to credit rows');
  button('Use',$('.ph-bank-details')).click();
  await wait(()=>$('.ph-reset-confirm'),'second confirmation');
  button('Use reset',$('.ph-reset-confirm')).click();
  await wait(()=>calls.some(c=>Array.isArray(c)&&c[0]==='reset'),'confirmed use');
  check(calls.filter(c=>Array.isArray(c)&&c[0]==='reset').length===1,'exactly one reset');
  $('[role=radio][aria-label=Full]').click();
  await wait(()=>$('[role=radio][aria-label=Full]').getAttribute('aria-checked')==='true','Full selected');
  check(calls.at(-1).access==='full','one access change');
  check(document.body.innerText.includes('Applies after this reply'),'access wait preserved');
  $('.ph-agent-model').click();
  await wait(()=>$('[role=menuitemradio]'),'real model picker');
  all('[role=menuitemradio]').find(b=>b.textContent.includes('Haiku')).click();
  await wait(()=>$('.ph-sheet-agent-compact')&&!$('[aria-label=Reasoning]'),'model without reasoning');
  check(!$('.ph-agent-bolt'),'non-Opus speed hidden');
  check(button('Kick Opussy').disabled&&button('Kick Opussy').title.startsWith('Stop'),'no kick mid-reply');
  working=false;render();
  await wait(()=>!button('Kick Opussy').disabled,'kick once idle');
  const mention=button('Mention Opussy').getBoundingClientRect(), kick=button('Kick Opussy').getBoundingClientRect();
  check(kick.top===mention.top&&kick.left>mention.right&&kick.right<=innerWidth,'Kick sits beside Mention');
  button('Kick Opussy').click();
  check(calls.at(-1)==='kick','kick asked once');
  working=true;
  select('reduced');
  await wait(()=>$('.ph-sheet-agent-compact')&&!$('.ph-reset-bank-summary')&&$('[aria-label=Reasoning]')?.max==='2','reduced capability variant');
  check(all('.ph-agent-meter').length===2,'no phantom five hour meter');
  check(!$('.ph-agent-bolt'),'provider has no speed');
  check(Math.abs($('.ph-agent-usage').getBoundingClientRect().width-$('.ph-agent-meters').getBoundingClientRect().width)<2,'usage takes full width');
  check($('.ph-sheet-agent-compact').getBoundingClientRect().height<firstHeight,'reduced layout contracts');
  const slider=$('[aria-label=Reasoning]'), thumb=$('.effort-thumb');
  check(piece()==='rook','Low stays a rook on a model with fewer levels');
  for(const [command,label,expected] of [['Home','Default','pawn'],['End','xHigh','queen']]){
    key(slider,command);
    await wait(()=>slider.getAttribute('aria-valuetext')===label,'reasoning at '+label);
    check(piece()===expected,'reasoning piece at '+label);
    await Promise.all(thumb.getAnimations().map(animation=>animation.finished));
    const bounds=slider.getBoundingClientRect(), box=thumb.getBoundingClientRect();
    check(box.width>0&&box.left>=bounds.left&&box.right<=bounds.right,'whole reasoning thumb fits at '+label);
    const edge=command==='Home'?'left':'right';
    check(Math.abs(box[edge]-bounds[edge])<1,'reasoning thumb reaches '+label);
  }
  check(calls.at(-1).effort==='xhigh','saves actual provider level');
  offline=true;render();
  await wait(()=>$('.ph-agent-settings').disabled,'offline controls disabled');
  select('codex');
  await wait(()=>piece()==='king'&&icon().getAttribute('fill')==='none','Max has an outlined king');
  key($('[aria-label=Reasoning]'),'End');
  await wait(()=>calls.at(-1).effort==='ultra','Ultra saved');
  check(piece()==='king'&&icon().getAttribute('fill')==='currentColor','Ultra fills the king');
  select('plain');
  await wait(()=>!$('[aria-label=Reasoning]')&&$('.ph-agent-meter'),'no reasoning or provider usage');
  check(all('.ph-agent-meter').length===1,'context only');
  check(!$('.ph-agent-bolt')&&!$('.ph-reset-bank-summary'),'no unsupported features');
  check(document.querySelector('.ph-agent-menu-actions').textContent.includes('Mention Opussy'),'mention preserved');
  document.documentElement.dataset.menuTest='pass';
  return 'pass';
};
window.runMenuTest().catch(error=>{document.documentElement.dataset.menuTest='fail';document.documentElement.dataset.menuError=error.message;console.error(error);});
`;

test('real iOS quick menu follows provider and model capabilities and retains resets, access, and saving', {timeout:120000}, async()=>{
  const temp=await mkdtemp(path.join(os.tmpdir(),'deck-ios-menu-'));
  const html='<html><head><meta name="viewport" content="width=device-width,initial-scale=1"></head><body><div class="ph-app"><div class="phone-frame"><button id="agent-chip" style="align-self:flex-start;--who:#ff8200">OPUSSY</button><div id="root" style="position:absolute;inset:0"></div></div></div><script type="module" src="/menu-fixture.js"></script></body></html>';
  const server=await createServer({cacheDir:path.join(temp,'cache'),server:{host:'127.0.0.1',port:0},logLevel:'error',plugins:[{
    name:'ios-agent-menu-fixture',enforce:'pre',
    resolveId:id=>id==='/menu-fixture.js'?id:undefined,
    load:id=>id==='/menu-fixture.js'?fixture:undefined,
    // Not '/menu-fixture': a mounted path also answers '/menu-fixture.js', so the script would get this page.
    configureServer(s){s.middlewares.use('/ios-agent-menu',async(_req,res)=>{res.setHeader('content-type','text/html');res.end(await s.transformIndexHtml('/ios-agent-menu',html));});},
    transform(code,id){if(id.endsWith('/src/phone/PhoneApp.tsx'))return code.replace('function BotSheet(props:', 'export function BotSheet(props:');}
  }]});
  try{
    await server.listen();const url='http://127.0.0.1:'+server.httpServer.address().port+'/ios-agent-menu';
    const {default:electron}=await import('electron');
    const main=path.join(temp,'main.cjs');
    await writeFile(main,`const {app,BrowserWindow}=require('electron');
app.whenReady().then(async()=>{try{
const win=new BrowserWindow({show:false,width:393,height:852,webPreferences:{backgroundThrottling:false}});
await win.loadURL(${JSON.stringify(url)});
for(let i=0;i<400;i++){const result=await win.webContents.executeJavaScript("JSON.stringify(document.documentElement.dataset)");const status=JSON.parse(result);if(status.menuTest==='pass'){win.destroy();app.exit(0);return;}if(status.menuTest==='fail')throw Error(status.menuError);await new Promise(r=>setTimeout(r,25));}
throw Error('Menu scenario did not finish');
}catch(error){console.error(error.stack);app.exit(1);}});`);
    const result=await runElectronScenario(electron,main,temp,{attempts:1});assert.equal(result.code,0,result.output);
  }finally{await server.close();await rm(temp,{recursive:true,force:true});}
});
