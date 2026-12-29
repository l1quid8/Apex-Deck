import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {createRequire} from 'node:module';
const require=createRequire(import.meta.url);const {transform}=require('sucrase');
const source=fs.readFileSync(new URL('../src/PersonalApprovalActions.tsx',import.meta.url),'utf8');
const code=transform(source.replace(/^import .*;\n/gm,'').replace(/^export /gm,''),{transforms:['typescript','jsx','imports'],jsxRuntime:'automatic',production:true}).code;
const tick=()=>new Promise(resolve=>setImmediate(resolve));
const nodes=tree=>{const out=[];const walk=n=>{if(Array.isArray(n))return n.forEach(walk);if(!n||typeof n!=='object')return;out.push(n);walk(n.props?.children);};walk(tree);return out;};
const text=n=>Array.isArray(n)?n.map(text).join(''):n&&typeof n==='object'?text(n.props?.children):n??'';
const button=(tree,label)=>nodes(tree).find(n=>n.type==='button'&&text(n)===label);
function harness(){const state=[],effects=[];let cursor=0,props;const useState=initial=>{const i=cursor++;if(!(i in state))state[i]=typeof initial==='function'?initial():initial;return[state[i],value=>state[i]=typeof value==='function'?value(state[i]):value];};const useEffect=(work,deps)=>{const i=cursor++;if(!effects[i]||deps.some((v,j)=>v!==effects[i].deps[j])){effects[i]?.cleanup?.();effects[i]={deps,cleanup:work()};}};const Component=new Function('require','useState','useEffect',`${code};return PersonalAlwaysPermission;`)(require,useState,useEffect);return{render(next=props){props=next;cursor=0;return Component(props);}};}
const options={decisionId:'pd-1',paramsHash:'hash',permissionRevision:7,capability:'threadDelete',label:'Permanently delete threads',scopes:[{scope:{kind:'thread',host:'h',cwd:'/p',thread:'t'},label:'This thread: Review'},{scope:{kind:'project',host:'h',cwd:'/p'},label:'This project: /p'}]};
function fixture(extra={}){const calls=[];return{calls,props:{task:{id:'task',decision:{id:'pd-1',paramsHash:'hash',kind:'approve',status:'open'}},lane:{assistant:{id:'a',hostId:'h',permissions:{revision:7}},offline:false,approvalOptions:async()=>options,decideAlways:async(...args)=>calls.push(args),...extra}}};}
test('Always opens a clear scoped confirmation and saves only on explicit final confirmation',async()=>{const h=harness(),f=fixture();h.render(f.props);await tick();let tree=h.render();button(tree,'Always allow…').props.onClick();tree=h.render();assert.equal(f.calls.length,0);assert.match(text(tree),/Permanently delete threads/);assert.match(text(tree),/permanently remove history/);assert.match(text(tree),/Existing.*limits/);nodes(tree).find(n=>n.type==='select').props.onChange({target:{value:'1'}});tree=h.render();await button(tree,'Always allow permanent deletion in this scope').props.onClick();assert.deepEqual(f.calls,[[options,options.scopes[1].scope]]);});
test('unsupported current requests keep Always disabled and never grant',async()=>{const h=harness(),f=fixture({approvalOptions:async()=>({...options,scopes:[],reason:'This request supports one-time approval only.'})});h.render(f.props);await tick();const tree=h.render();assert.equal(button(tree,'Always allow…').props.disabled,true);assert.match(text(tree),/one-time approval only/);assert.equal(f.calls.length,0);});
test('a late options response cannot cross assistant owners',async()=>{let resolve;const pending=new Promise(r=>resolve=r);const h=harness(),a=fixture({approvalOptions:()=>pending}),b=fixture({assistant:{id:'b',hostId:'h2',permissions:{revision:7}},approvalOptions:async()=>({...options,label:'Create threads',capability:'threadCreate'})});h.render(a.props);h.render(b.props);await tick();resolve(options);await tick();let tree=h.render();button(tree,'Always allow…').props.onClick();tree=h.render();assert.match(text(tree),/Create threads/);assert.doesNotMatch(text(tree),/Permanently delete threads/);assert.equal(a.calls.length,0);});

test('sandbox mail and the public document reader offer no standing permission', async () => {
  for (const tool of ['sandbox.draft', 'sandbox.send', 'document.read']) {
    const h = harness();
    let lookedUp = false;
    const f = fixture({ approvalOptions: async () => { lookedUp = true; return options; } });
    f.props.task.operation = { tool };
    assert.equal(h.render(f.props), null);
    await tick();
    assert.equal(lookedUp, false);
  }
});
