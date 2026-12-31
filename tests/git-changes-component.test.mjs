import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { transform } from 'sucrase';
import { gitButton } from '../src/replyDecision.ts';
import { gitGates, reconcileSelection, selectTurnFiles } from '../src/gitChanges.ts';
const source = fs.readFileSync(new URL('../src/GitChangesMenu.tsx', import.meta.url), 'utf8');
const compiled = transform(source.replace(/^import .*;\n/gm, '').replace(/^import '\.\/gitChanges.css';\n/m, '').replace('export function GitChangesMenu', 'function GitChangesMenu'), {transforms:['typescript','jsx'], jsxRuntime:'classic'}).code;
const tick = () => new Promise(resolve => setImmediate(resolve));
const state = () => ({root:'/repo',originRepo:'test/repo',head:'abc',tree:'tree',branch:'feat/test',target:'main',targetHead:'base',ahead:2,behind:0,checksPassed:false,clean:false,files:[{path:'a.ts',added:2,removed:1,patch:'+a',stagedOnly:false},{path:'b.ts',added:1,removed:0,patch:'+b',stagedOnly:false}]});
function harness(backend) {
  const slots=[]; let cursor=0; const effects=[]; const timers=new Map(); const listeners=new Map(); let timer=0;
  const fakeWindow={innerWidth:360,innerHeight:500,setInterval(fn){timers.set(++timer,fn);return timer;},clearInterval(id){timers.delete(id);},addEventListener(name,fn){listeners.set(name,fn);},removeEventListener(name,fn){if(listeners.get(name)===fn)listeners.delete(name);}};
  const effect=(fn,deps)=>{const i=cursor++;const old=slots[i];const changed=!old||!deps||deps.some((v,k)=>v!==old.deps[k]);slots[i]={deps,cleanup:old?.cleanup};if(changed)effects.push(()=>{old?.cleanup?.();slots[i].cleanup=fn();});};
  const hooks={
    useState(initial){const i=cursor++;if(!(i in slots))slots[i]=initial;return[slots[i],v=>{slots[i]=typeof v==='function'?v(slots[i]):v;}];},
    useRef(initial){const i=cursor++;return slots[i]??=( {current:initial} );},
    useId(){cursor++;return 'git-menu';},
    useCallback(fn,deps){const i=cursor++;const old=slots[i];if(!old||deps.some((v,k)=>v!==old.deps[k]))slots[i]={fn,deps};return slots[i].fn;},
    useEffect:effect,useLayoutEffect:effect,
  };
  const fakeDocument={body:{},activeElement:null};
  const React={Fragment:'fragment',createElement(type,props,...children){if(typeof type==='function')return type(props);const node={type,props:props??{},children:children.flat(Infinity),style:{},focus(){this.focused=true;fakeDocument.activeElement=this;},contains(node){return node===this||Boolean(node?.props.id&&node.props.id===this.props.id);},getBoundingClientRect(){return{left:0,right:350,top:25,bottom:50,width:320,height:300};}};if(props?.ref&&typeof props.ref==='object')props.ref.current=node;return node;}};
  const component = new Function('React',...Object.keys(hooks),'createPortal','Diff','popoverTop','gitGates','reconcileSelection','selectTurnFiles','gitButton','window','document','ResizeObserver','HTMLElement',compiled+'; return GitChangesMenu;')(React,...Object.values(hooks),(child)=>child,'Diff',()=>55,gitGates,reconcileSelection,selectTurnFiles,gitButton,fakeWindow,fakeDocument,class{observe(){}disconnect(){}},Object);
  let props={backend,room:'room',cwd:'/repo',active:true,ready:true,revision:0,request:null,target:{},canOpen:true,onOpen(){props={...props,request:{paths:null,nonce:Date.now()}};},onClose(){props={...props,request:null};},onReview(){},onChanged(){}};
  return {render(){cursor=0;const tree=component(props);while(effects.length)effects.shift()();return tree;},setProps(next){props={...props,...next};},poll(){for(const fn of timers.values())fn();},key(e){listeners.get('keydown')?.(e);},unmount(){for(const slot of slots)slot?.cleanup?.();}};
}
function findAll(node, predicate){if(!node||typeof node!=='object')return[];return[...(predicate(node)?[node]:[]),...(node.children??[]).flatMap(child=>findAll(child,predicate))];}
function find(node,predicate){return findAll(node,predicate)[0];}
function text(node){if(typeof node==='string'||typeof node==='number')return String(node);return(node?.children??[]).map(text).join('');}
const button=(tree,label)=>find(tree,n=>n.type==='button'&&text(n)===label);
const checkboxes=tree=>findAll(tree,n=>n.type==='input'&&n.props.type==='checkbox');
const listed=tree=>findAll(tree,n=>n.props.className==='git-file-name').map(text);
async function loaded(h){h.render();await tick();return h.render();}

test('a turn can show a scoped diff, with Commit removed and direct Push',async()=>{
  const live=state();const actions=[];
  const h=harness({call:async(cmd,args)=>cmd==='room_git_status'?live:(actions.push(args.action),{state:live,message:'Pushed abc to origin.'})});
  await loaded(h);h.setProps({request:{paths:['/repo/a.ts'],nonce:1}});let tree=await loaded(h);
  assert.deepEqual(listed(tree),['a.ts']);button(tree,'▶ 1 unselected file').props.onClick();tree=h.render();
  assert.deepEqual(listed(tree),['a.ts','b.ts']);assert.equal(find(tree,n=>n.type==='form'),undefined);
  assert.equal(button(tree,'Waiting for review'),undefined);
  button(tree,'Push').props.onClick();button(tree,'Push').props.onClick();await tick();
  assert.deepEqual(actions.map(a=>a.kind),['push']);assert.equal(actions[0].expected.originRepo,'test/repo');
  h.unmount();
});

test('a file whose diff was left out says so instead of showing an empty diff',async()=>{
  const live={...state(),files:[{path:'a.ts',added:9000,removed:0,patch:'',stagedOnly:false,patchOmitted:true},{path:'b.ts',added:1,removed:0,patch:'+b',stagedOnly:false,patchOmitted:false}]};
  const h=harness({call:async()=>live});
  await loaded(h);h.setProps({request:{paths:null,nonce:1}});let tree=await loaded(h);
  const name=path=>find(tree,n=>n.props.className==='git-file-name'&&text(n)===path);
  name('a.ts').props.onClick();tree=h.render();
  assert.equal(text(find(tree,n=>n.props.className==='git-empty')),'This change is too large to show here.');
  assert.equal(find(tree,n=>n.props.className==='git-file-patch'),undefined);
  name('b.ts').props.onClick();tree=h.render();
  assert.notEqual(find(tree,n=>n.props.className==='git-file-patch'),undefined);
  assert.equal(find(tree,n=>n.props.className==='git-empty'),undefined);
  h.unmount();
});

test('slow status polls are coalesced and still populate the open menu', async()=>{
  const pending=[];let calls=0;
  const h=harness({call:()=>{calls++;return new Promise(resolve=>pending.push(resolve));}});
  h.render();h.setProps({request:{paths:['/repo/b.ts'],nonce:1}});h.render();h.poll();h.poll();
  assert.equal(calls,1,'polling must not starve the original slow request');
  pending[0](state());await tick();const tree=h.render();
  assert.deepEqual(listed(tree),['b.ts']);h.unmount();
});

test('a disconnected host disables actions on an already-open menu', async()=>{
  const actions=[];const live={...state(),files:[],clean:true,checksPassed:true};
  const h=harness({call:async(cmd,args)=>cmd==='room_git_status'?live:(actions.push(args.action),{state:live,message:'done'})});
  await loaded(h);h.setProps({request:{paths:null,nonce:1}});let tree=await loaded(h);
  h.setProps({ready:false});tree=h.render();
  assert.equal(button(tree,'Push').props.disabled,true);assert.equal(button(tree,'Waiting for review'),undefined);h.unmount();
});

test('read errors remove actionable state and Escape closes the inline card', async()=>{
  let fail=false;const h=harness({call:async()=>{if(fail)throw Error('offline');return state();}});
  await loaded(h);h.setProps({request:{paths:null,nonce:1}});let tree=await loaded(h);fail=true;h.poll();await tick();tree=h.render();
  assert.equal(button(tree,'Merge'),undefined);assert.match(text(tree),/offline/);assert.ok(button(tree,'Thread diff'));
  h.key({key:'Escape',preventDefault(){},stopPropagation(){}});tree=h.render();assert.equal(find(tree,n=>n.props.role==='region'),undefined);h.unmount();
});


test('top-bar opening clears turn markers and renders a closable live inline card', async()=>{
  const h=harness({call:async()=>state()});
  await loaded(h);h.setProps({request:{paths:['/repo/a.ts'],nonce:1}});let tree=await loaded(h);
  assert.equal(findAll(tree,n=>n.props.className==='git-turn-mark').length,1);
  assert.ok(find(tree,n=>n.props.role==='region'));
  assert.match(text(tree),/live now/);
  find(tree,n=>n.props['aria-label']==='Close changes').props.onClick();tree=h.render();
  assert.equal(find(tree,n=>n.props.role==='region'),undefined);
  find(tree,n=>n.props.className?.includes('git-changes-trigger')).props.onClick();tree=await loaded(h);
  assert.equal(findAll(tree,n=>n.props.className==='git-turn-mark').length,0);
  assert.deepEqual(listed(tree),['a.ts','b.ts']);h.unmount();
});


test('/diff opens the latest eligible reply or falls back to Thread diff without a chip', ()=>{
  const chat=fs.readFileSync(new URL('../src/ChatPane.tsx',import.meta.url),'utf8');
  const body=chat.slice(chat.indexOf('case "diff":')+'case "diff":'.length,chat.indexOf('case "plan":'));
  const run=new Function('latestGitSeq','setText','openGitCard','setTurnPaths','setFocusPath','details','loadDiff',body);
  for(const seq of [42,null]){
    const calls=[];run(seq,()=>{},(...args)=>calls.push(['card',...args]),()=>{},()=>{},{show:name=>calls.push(['panel',name])},()=>calls.push(['diff']));
    assert.deepEqual(calls,seq===null?[['panel','changes'],['diff']]:[['card',42,null]]);
  }
});
