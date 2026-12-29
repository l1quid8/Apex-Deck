import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {createRequire} from 'node:module';
const require=createRequire(import.meta.url);const {transform}=require('sucrase');

function load(file,scope){
 const source=fs.readFileSync(new URL(`../src/alfred/parts/${file}`,import.meta.url),'utf8');
 const code=transform(source.replace(/^import .*;\n/gm,''),{transforms:['typescript','jsx','imports'],jsxRuntime:'automatic',production:true}).code;
 const exports={};new Function('require','exports',...Object.keys(scope),code)(require,exports,...Object.values(scope));return exports;
}
const nodes=tree=>{const out=[];const walk=n=>{if(Array.isArray(n))return n.forEach(walk);if(!n||typeof n!=='object')return;out.push(n);walk(n.props?.children);walk(n.props?.actions);};walk(tree);return out;};
const hooks={useState:initial=>[initial,()=>{}],useEffect:()=>{},useRef:current=>({current})};
const kit=Object.fromEntries(['Button','Chip','Confirm','Group','Row','Switch','Plus','Clock','Laptop','Limit'].map(name=>[name,name]));
const agent=tool=>({backend:{kind:'agent',tool}});

test('typed addresses are saved as the name the service compares',()=>{
 const {addressHost}=load('Advanced.tsx',{...hooks,...kit,useAlfred:null});
 assert.equal(addressHost(' https://Models.Example.com:8443/v1 '),'models.example.com');
 assert.equal(addressHost('api.anthropic.com'),'api.anthropic.com');
 assert.equal(addressHost('http://[::1]:11434'),'[::1]');
 for(const bad of ['','https://','two words'])assert.equal(addressHost(bad),'');
});

test('says when the model would be refused',()=>{
 const {blocked}=load('Advanced.tsx',{...hooks,...kit,useAlfred:null});
 const open={localOnly:false,allowedEndpoints:[]};
 assert.equal(blocked(agent('claude_code'),open),null);
 assert.equal(blocked(agent('claude_code'),{...open,localOnly:true}),'local');
 assert.equal(blocked({backend:{kind:'open_ai_compatible',base_url:'http://192.168.1.4:8000/v1'}},{...open,localOnly:true}),null);
 assert.equal(blocked(agent('codex'),{...open,allowedEndpoints:['api.anthropic.com']}),'list');
 assert.equal(blocked(agent('codex'),{...open,allowedEndpoints:['api.openai.com']}),null);
});

test('Local only sends the whole privacy object',()=>{
 const saves=[];
 const alfred={lane:{},record:{privacy:{localOnly:false,allowedEndpoints:['a.example'],later:1},schedules:[],profile:null},name:'Max',offline:false,save:async change=>saves.push(change)};
 const Advanced=load('Advanced.tsx',{...hooks,...kit,useAlfred:()=>alfred}).default;
 nodes(Advanced()).find(n=>n.type==='Switch').props.onChange(true);
 assert.deepEqual(saves,[{settings:{privacy:{localOnly:true,allowedEndpoints:['a.example'],later:1}}}]);
});

test('removing leaves the screens only after the service accepts it',async()=>{
 for(const accepted of [true,false]){
  const calls=[];let left=0;
  const alfred={lane:{archiveAssistant:async revision=>calls.push(revision)},record:{revision:7,schedules:[],profile:null},name:'Max',offline:false,
   run:async work=>{await work();return accepted;},onRemoved:()=>left++};
  // adding, draft, wrong, removing (open), busy
  const state=[false,'',false,true,false];let i=0;
  const Fresh=load('Advanced.tsx',{...hooks,useState:()=>[state[i++],()=>{}],...kit,useAlfred:()=>alfred}).default;
  nodes(Fresh()).find(n=>n.type==='Button'&&n.props.kind==='danger').props.onClick();
  await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(calls,[7]);assert.equal(left,accepted?1:0);
 }
});

test('the paused line resumes through the lane and offers no button on an older service',async()=>{
 const calls=[];
 const alfred={lane:{pause:async value=>calls.push(value)},record:{paused:true},name:'Max',offline:false,run:async work=>{await work();return true;}};
 const Banner=load('Banner.tsx',{...hooks,...kit,useAlfred:()=>alfred}).default;
 nodes(Banner()).find(n=>n.type==='button').props.onClick({currentTarget:{closest:()=>null}});
 await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(calls,[false]);
 alfred.lane={};
 assert.equal(nodes(Banner()).some(n=>n.type==='button'),false);
});

test('offline says so and offers nothing to press',()=>{
 const Banner=load('Banner.tsx',{...hooks,...kit,useAlfred:()=>({lane:{},record:{paused:true},name:'Max',machineName:'Studio',offline:true})}).default;
 const all=nodes(Banner());
 assert.equal(all.some(n=>n.type==='button'),false);
 assert.ok(all.some(n=>Array.isArray(n.props.children)&&n.props.children.includes('Studio')));
});

test('the removal notice points to an available schedule destination, otherwise explains the restriction',()=>{
 for(const [phone,available,expected] of [[true,true,'under Scheduled'],[false,true,'under Watches and schedules'],[true,false,'a device with full access to Studio']]){
  const cancelSchedule=()=>{};
  const alfred={lane:{archiveAssistant(){},cancelSchedule},name:'Max',machineName:'Studio',phone,openScheduled:phone && available?()=>{}:undefined,
   record:{schedules:[{status:'proposed'},{status:'cancelled'}],profile:null}};
  const state=[false,'',false,true,false];let i=0;
  const Advanced=load('Advanced.tsx',{...hooks,useState:()=>[state[i++],()=>{}],...kit,useAlfred:()=>alfred}).default;
  const page=nodes(Advanced()),notice=page.find(row=>row.props?.note?.props?.role==='alert').props.note.props.children;
  assert.ok(notice.includes(expected),notice);
  assert.match(notice,/cancel the remaining schedule\b/);
  assert.ok(!page.some(row=>row.type==='Confirm'));
 }
});

test('phone schedule management opens only the current full-access owner via Settings',()=>{
 const assistant={hostId:'studio',assistantId:'a'}, target={hostId:'studio',routeId:'paired',assistant};
 const status={kind:'connected',hostId:'studio'}, connection={status,revision:1,seenAt:100};
 const host={machine:{id:'paired',transport:'iroh'},tier:'full',connection:{get:()=>({...connection})},backend:{}};
 const lane={routeHostId:'paired',home(){},cancelSchedule(){},assistant:{hostId:'studio',id:'a',schedules:[{status:'active'}]}};
 const collection={hosts:[{...target,routeHostId:'paired',state:'ready'}],lane:ref=>{assert.equal(ref,assistant);return lane;}};
 const state=[];let i;
 const {PhoneAssistantEditor}=load('../../phone/PhoneAssistantRoster.tsx',{...hooks,useEffect:effect=>{effect();},
  useState:initial=>{const key=i++;return [state[key]??initial,value=>{state[key]=value;}];},
  AlfredSettingsPhone:'Settings',AlfredPanelScreen:'Screen',AlfredMemory:'Memory',isPaired:m=>m.transport==='iroh'});
 const page=()=>{i=0;return nodes(PhoneAssistantEditor({target,collection,hosts:[host]}));};
 const settings=()=>page().find(n=>n.type==='Settings').props;
 const screen=()=>page().find(n=>n.type==='Screen')?.props;
 assert.equal(screen(),undefined);
 settings().openScheduled();
 assert.equal(screen().section,'scheduled');
 assert.equal(screen().lane,lane);
 lane.assistant.revision=2;
 assert.equal(screen().lane,lane,'ordinary assistant updates keep the screen open');
 for(const [obj,field,value] of [[status,'kind','reconnecting'],[status,'hostId','other'],[lane,'routeHostId','other'],[lane.assistant,'id','other'],[host,'tier','chat'],[host,'tier',undefined],
  [lane,'cancelSchedule',undefined],[lane,'offline',true],[host.machine,'transport',undefined]]){
  const old=obj[field];obj[field]=value;
  assert.equal(settings().openScheduled,undefined);
  assert.equal(screen(),undefined);
  obj[field]=old;
  assert.equal(screen(),undefined,`restoring ${field} must not reopen Scheduled`);
  settings().openScheduled();
  assert.equal(screen().lane,lane);
 }
 for(const field of ['seenAt','revision']){
  connection[field]++;
  assert.equal(screen(),undefined,`a new connection (${field}) requires a fresh tap`);
  settings().openScheduled();
 }
 lane.assistant.schedules[0].status='cancelled';
 assert.equal(screen(),undefined);
 assert.equal(settings().openScheduled,undefined);
 lane.assistant.schedules.push({status:'active'});
 assert.equal(screen(),undefined);
 settings().openScheduled();
 screen().onClose();
 assert.equal(screen(),undefined);
 settings().open('memory');
 assert.ok(page().some(n=>n.type==='Memory'));
});
