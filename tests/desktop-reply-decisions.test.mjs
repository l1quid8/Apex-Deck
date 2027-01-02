import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { actOnDecision, decisionPlace, suggestionsMode, visibleReply } from '../src/replyDecision.ts';
import { gitCardBranchActions, gitCardReply } from '../src/gitChanges.ts';
import { withAppearanceApp } from './helpers/appearance-app.mjs';

const fixture = {
  name: 'desktop-reply-decisions',
  enforce: 'pre',
  transform(_code, id) {
    if (!id.endsWith('/src/App.tsx')) return;
    return `import React from 'react';
import {ChatPane} from './ChatPane';
import {getBackend} from './backend';
import {ReplySuggestionsSetting} from './ReplySuggestionsSetting';
import {recordQuestion} from './questions';
import {ShipOfferCard} from './ShipOfferCard';
let mode = 'decision_card', kind = 'merge', generation = 1;
const bot = {id:'bot',display_name:'Builder',persona:'',access:'read',backend:{kind:'scripted',lines:[]}};
const head = 'a'.repeat(40);
const checkout = {repo:'example/deck',branch:'fix/alert',root:'/repo',generation};
const snapshot = {participants:[bot],options:{policy:'mention',max_bot_hops:0},changes:[],transcript:[
  {seq:0,speaker:{kind:'bot',id:'bot'},text:'Earlier reply.'},
  {seq:1,speaker:{kind:'bot',id:'bot'},text:'I traced the delay.\\nDeck asks: Add a timestamp to the trace? | Add logging'}]};
const rows = (required, conflicts) => [{label:'Checks',text:'26 passed',state:'ok'},{label:'Required checks',...required},{label:'Conflicts',...conflicts},{label:'Review',text:'not required',state:'ok'}];
const passed = {text:'passed',state:'ok'}, clean = {text:'none',state:'ok'};
const cards = {
  merge:{question:'Merge into main?',context:'PR #84 · checks passed',primary:'Merge',pr:84,status:rows(passed,clean)},
  ship_blocked:{kind:'merge',question:"This can't merge yet.",context:'PR #84 · main has no required checks on GitHub',primary:'Merge',pr:84,blocked:'main has no required checks on GitHub',status:rows({text:'main has none set on GitHub',state:'bad'},clean)},
  ship_conflict:{kind:'merge',question:"This can't merge yet.",context:'PR #84 · It conflicts with main',primary:'Merge',pr:84,blocked:'It conflicts with main',status:rows(passed,{text:'conflicts with main',state:'bad'})},
  ship_waiting:{kind:'merge',question:'Merge into main once the checks pass?',context:'PR #84 · 3 checks are still running',primary:'Merge when checks pass',pr:84,status:[{label:'Checks',text:'3 still running, 23 passed',state:'wait'},{label:'Required checks',text:'waiting for all-checks-passed',state:'wait'},{label:'Conflicts',...clean},{label:'Review',text:'not required',state:'ok'}]},
  merging:{question:'Merging…',cancellable:true,context:'Waiting for checks on PR #84…'},
  question:{question:'Add a timestamp to the trace?',primary:'Add logging',to:'bot',prompt:'Add logging'},
  pick:{kind:'question',question:'Which layout should the phone card use?',primary:'Stacked rows (Recommended)',to:'bot',prompt:'Stacked rows (Recommended)',choices:['Stacked rows (Recommended)','Two columns','Keep current'],turns:1},
  fix_checks:{question:'Send the failed check to the builder?',primary:'Ask agent to fix',detail:'Windows failed'}
};
const listeners = new Set();
function changed(){ for (const cb of listeners) cb({replySuggestions:mode}); }
window.scene = next => {kind=next;changed();};
window.actions=[];window.expected=[];
window.askForm=()=>recordQuestion('r',{type:'question_requested',id:'bot',request:'q-1',questions:[
  {header:'Latency',question:'What latency should we aim for?',multi_select:false,options:[{label:'50 ms (Recommended)',description:'Matches desktop today.'},{label:'80 ms',description:'Easier over busy Wi-Fi.'}]},
  {header:'Devices',question:'Which devices must pass?',multi_select:true,options:[{label:'iPhone'},{label:'iPad'}]}]});
window.askOne=()=>recordQuestion('r',{type:'question_requested',id:'bot',request:'q-2',questions:[
  {header:'Latency',question:'What latency should we aim for?',multi_select:false,options:[{label:'50 ms'},{label:'80 ms'}]}]});
window.steps=()=>recordQuestion('r',{type:'next_steps',id:'bot',steps:[{label:'Measure',prompt:'Measure again'},{label:'Blue',prompt:'I prefer blue'},{label:'Red',prompt:'I prefer red'}],pending:false});
const backend = {...await getBackend(),demo:false,
  roomState:async()=>({snapshot,active:[],approvals:[],questions:[],mounts:[]}),roomClose:async()=>{},
  roomAnswer:async(id,request,answers)=>{window.actions.push({request,answers});recordQuestion('r',{type:'question_resolved',id:'bot',request});},
  onSettingsChanged:async cb=>{listeners.add(cb);return ()=>listeners.delete(cb);},
  call:async(cmd,args)=>{
    if(cmd==='settings_load') return {replySuggestions:mode};
    if(cmd==='settings_reply_suggestions_set'){mode=args.mode;changed();return {mode};}
    if(cmd==='room_reply_decision') return {mode,replySeq:1,...(window.acceptedSeq!==undefined?{decisionSeq:window.acceptedSeq}:{}),checkout,decision:cards[kind] && (mode!=='off'||kind==='merging') ?
      {kind,key:kind+'-1',head,turns:['question','fix_checks'].includes(kind)?1:0,dismissible:kind!=='merging',cancellable:false,...cards[kind]} : null};
    if(cmd==='room_git_status') return {head,files:[],workflow:{head,...checkout}};
    if(cmd==='room_thread_git_action'){window.actions.push(args.action.kind);window.expected.push(args.action.expected);kind=args.action.kind==='merge_ready'?'merging':'none';return {message:'Action recorded'};}
    if(cmd==='room_post_to'){window.actions.push(args);kind='none';return {};}
    if(cmd==='room_reply_decision_dismiss'){window.actions.push(args.key);kind='none';return {};}
  }};
// Alfred's conversation: the same pull request under a reply that names it.
window.shipped=[];
const lane = {offline:false,
  ship:async(pr,head,repo)=>{window.shipped.push({pr,head,repo});if(window.refuse)throw new Error("Couldn't ship PR #84: main has no required checks on GitHub. Nothing was merged.");return {message:'Deck is merging PR #84 (commit aaaaaaaa on fix/alert). The result will be posted here.'};},
  cancelShip:async(room,expected)=>{window.shipped.push({room,expected});return {message:'Confirming cancellation with GitHub…'};}};
const offer = (state, card, extra={}) => ({pr:84,messageId:'pm-1',state,room:'r',checkout,card:card&&{key:state,kind:'merge',head,turns:0,dismissible:true,cancellable:false,...card},...extra});
const offers = [
  offer('ready',cards.merge),
  offer('blocked',cards.ship_blocked),
  offer('merging',{kind:'merging',question:'Merging when checks pass…',context:'Waiting for checks on PR #84…',cancellable:true,dismissible:false}),
  offer('merged',null,{message:"Merged PR #84 into main at 1a2b3c4d. Your Mac's main is updated and your 3 local changes there were kept. Awaiting your test."}),
];
function Alfred(){
  const [on,setOn]=React.useState(false);
  React.useEffect(()=>{window.alfred=()=>setOn(true);},[]);
  return on ? <div id="alfred" style={{maxWidth:520,padding:12}}>{offers.map(o=><ShipOfferCard key={o.state} offer={o} lane={lane} refresh={()=>{}}/>)}</div> : null;
}
export function App(){return <main className="rail" style={{display:'block',width:'100%'}}>
  <ReplySuggestionsSetting backend={backend}/>
  <Alfred/>
  <ChatPane pane={{id:'r',workspaceId:'w',kind:'chat',title:'Thread'}} backend={backend} agents={[]} focused onActivity={()=>{}} profiles={[]} onProfilesChange={()=>{}} disabledProviders={[]}/>
</main>;}`;
  },
};

test('Next steps preferences round trip and Tab fills the draft through the suggestion handler', () => {
  assert.equal(suggestionsMode({ replySuggestions: 'next_steps' }), 'next_steps');
  const source = fs.readFileSync('src/ChatPane.tsx', 'utf8');
  assert.match(source, /formKey\(key, text === "", form, highlighted\)/);
  assert.match(source, /act\.act === "fill" && form\.kind === "steps"\) fillStep\(/);
});

test('Deck asks and the trailing Git receipt are both hidden', () => {
  const sha = 'e'.repeat(40);
  const asks = 'Done.\nDeck asks: Show the setting on the phone too? | Show it on the phone';
  const withContext = 'Done.\nDeck asks: Stop the old Claude session? It still loads the trading keys. | Stop session';
  const noQuestionMark = 'Done.\nDeck asks: No question mark here | Yes';
  assert.equal(visibleReply(`${asks}\nDeck ship ${sha}`), 'Done.');
  assert.equal(visibleReply(`${asks}\nDeck built ${sha}`), 'Done.');
  assert.equal(visibleReply(asks), 'Done.');
  assert.equal(visibleReply(withContext), 'Done.');
  assert.equal(visibleReply(`${withContext}\nDeck built ${sha}`), 'Done.');
  assert.equal(visibleReply(noQuestionMark), noQuestionMark);
  assert.equal(visibleReply(`${noQuestionMark}\nDeck built ${sha}`), noQuestionMark);
  const several = 'Done.\nDeck asks: Which layout should the phone card use? | Stacked rows | Two columns | Keep current';
  assert.equal(visibleReply(several), 'Done.');
  assert.equal(visibleReply(`${several}\nDeck built ${sha}`), 'Done.');
});

test('a typed answer goes as the person\'s own message, and only an offered label carries the decision key', async () => {
  const decision = {key:'k',kind:'question',question:'Which?',to:'bot',prompt:'Rows',choices:['Rows','Columns'],turns:1,dismissible:true,cancellable:false};
  const calls = [];
  let live = decision;
  const backend = {call:async(cmd,args)=>{ if(cmd==='room_reply_decision') return {decision:live}; calls.push(args); return {}; }};
  const act = answer => actOnDecision(backend,'r',{decision},false,answer);
  assert.equal(await act({choice:'Columns'}), '', 'the posted answer is its own confirmation');
  assert.deepEqual(calls.pop(),{id:'r',targets:['bot'],text:'Columns',decisionKey:'k'});
  assert.equal(await act({typed:'  Rows, but tighter '}), '', 'the posted answer is its own confirmation');
  const {clientMessageId,...typed} = calls.pop();
  assert.ok(clientMessageId);
  assert.deepEqual(typed,{id:'r',targets:['bot'],text:'Rows, but tighter',maxBotHops:0,keepDefault:true});
  await assert.rejects(act({choice:'Neither'}),/not offered/);
  await assert.rejects(act({typed:'  '}),/Type an answer/);
  live = {...decision,key:'newer'};
  await assert.rejects(act({typed:'Too late'}),/changed/);
  assert.equal(calls.length,0);
});

test('receipts with a short or uppercase id or a closing period are hidden, others stay', () => {
  assert.equal(visibleReply('why do apex deck say this? Deck built 45e28cc.'), 'why do apex deck say this? Deck built 45e28cc.', 'not on its own line');
  assert.equal(visibleReply('Fixed it.\nDeck built 45e28cc.'), 'Fixed it.');
  assert.equal(visibleReply('Fixed it.\nDeck built 45E28CC\n'), 'Fixed it.');
  assert.equal(visibleReply(`Reviewed.\nDeck review passed ${'a'.repeat(40)}`), 'Reviewed.');
  assert.equal(visibleReply(`Deck ship ${'b'.repeat(12)}`), '');
  for (const kept of ['Fixed.\nDeck built 45e28c', 'Fixed.\nDeck built 45e28cg', `Fixed.\nDeck built ${'a'.repeat(41)}`, 'Deck built 45e28cc\nThen more text.'])
    assert.equal(visibleReply(kept), kept, kept);
  assert.equal(visibleReply('No receipt here.'), 'No receipt here.');
});

test('the Git card goes on the reply the host accepted, never a newer one', () => {
  const human = {seq:0, bot:false, files:false};
  const accepted = {seq:1, bot:true, files:true};
  const newer = {seq:2, bot:true, files:true}; // its own changes, or a rejected receipt
  assert.equal(gitCardReply([human, accepted, newer], 1), 1, 'a newer reply with files does not take the card');
  assert.equal(gitCardReply([human, {...accepted, files:false}, newer], 1), 1, 'the accepted reply needs no changed files');
  assert.equal(gitCardReply([human, newer], 1), null, 'an accepted reply not shown gives the standalone card');
  assert.equal(gitCardReply([{seq:1, bot:false, files:false}], 1), null, 'only an agent reply');
  assert.equal(gitCardReply([human, accepted, newer], null), null, 'no accepted receipt: a rejected reply with changed files does not take the card');
  assert.equal(gitCardBranchActions(2, gitCardReply([human, accepted, newer], null)), false, 'so its changed-files strip offers no Push');
  assert.equal(gitCardReply([human, accepted, newer, {seq:3, bot:true, files:false}], undefined), 2, 'an older host without receipts: newest reply with files');
  assert.equal(gitCardReply([human], undefined), null);
  assert.match(fs.readFileSync('src/GitChangesMenu.tsx', 'utf8'), /const receiptSeq = state\?\.workflow \? state\.workflow\.receipt_seq : null;/);
  const source = fs.readFileSync('src/ChatPane.tsx', 'utf8');
  assert.match(source, /const latestGitSeq = gitCardReply\(/);
  assert.match(source, /onReceipt=\{setReceiptSeq\}/);
});

test('a newer reply\'s changed files open its diff without branch actions', () => {
  assert.equal(gitCardBranchActions(1, 1), true, 'the accepted reply\'s card offers Push');
  assert.equal(gitCardBranchActions(-1, 1), true, 'the standalone card offers Push');
  assert.equal(gitCardBranchActions(2, 1), false, 'a newer reply\'s strip does not');
  assert.equal(gitCardBranchActions(2, null), false, 'nor any reply when the accepted one is not shown');
  assert.equal(gitCardBranchActions(null, 1), false);
  assert.match(fs.readFileSync('src/ChatPane.tsx', 'utf8'), /branchActions=\{gitCardBranchActions\(gitCardSeq, latestGitSeq\)\}/);
  assert.match(fs.readFileSync('src/GitChangesMenu.tsx', 'utf8'), /\{branchActions && state\.branch && /);
});

test('the decision card sits under the accepted reply on desktop and phone', () => {
  const replies = [{seq:0, bot:false}, {seq:1, bot:true}, {seq:2, bot:true}];
  assert.deepEqual(decisionPlace({replySeq:2, decisionSeq:1}, replies), {fresh:true, at:1}, 'a newer rejected reply does not take the merge card');
  assert.deepEqual(decisionPlace({replySeq:2, decisionSeq:2}, replies), {fresh:true, at:2});
  assert.deepEqual(decisionPlace({replySeq:2}, replies), {fresh:true, at:2}, 'an older host places it under the newest reply');
  assert.deepEqual(decisionPlace({replySeq:2, decisionSeq:null}, replies), {fresh:true, at:null}, 'no accepted receipt: standalone, never the newest rejected reply');
  assert.deepEqual(decisionPlace({replySeq:1, decisionSeq:1}, replies), {fresh:false, at:1}, 'an offer for an older newest reply is stale');
  assert.deepEqual(decisionPlace({replySeq:2, decisionSeq:9}, replies), {fresh:true, at:null}, 'accepted reply not shown: after the thread');
  assert.deepEqual(decisionPlace(null, replies), {fresh:false, at:null});
  for (const file of ['src/ChatPane.tsx', 'src/phone/PhoneApp.tsx']) {
    const source = fs.readFileSync(file, 'utf8');
    assert.match(source, /const decisionAt = decisionPlace\(offer, /, file);
    assert.match(source, /\(!busy && decisionAt\.fresh\)/, file);
  }
});

test('Copy matches the reply on screen, on desktop and phone', () => {
  assert.match(fs.readFileSync('src/ChatPane.tsx', 'utf8'), /copyText\(plainCopy\(message\.speaker\.kind === "bot" \? visibleReply\(message\.text\)/);
  assert.match(fs.readFileSync('src/phone/PhoneApp.tsx', 'utf8'), /actionsFor\(message, visibleReply\(message\.text\)\)/);
});

test('desktop switches suggestion modes, dispatches once and keeps Cancel accessible', { timeout: 150000 }, async () => {
  await withAppearanceApp('reply-decisions-desktop', String.raw`
    const card = '.bubble.bot.completed[data-seq="1"] .reply-decision';
    const click = selector => run('document.querySelector('+JSON.stringify(selector)+').click()');
    const choose = async mode => { await run('(()=>{const s=document.getElementsByTagName("select")[0];s.value='+JSON.stringify(mode)+';s.dispatchEvent(new Event("change",{bubbles:true}));})()');await frame(); };
    await until('!!document.querySelector('+JSON.stringify(card)+')');
    assert.equal(await run('document.querySelectorAll(".reply-decision").length'),1);
    assert.equal(await run('document.body.textContent.includes("Deck asks:")'),false);
    await shot('desktop-merge-ready');
    await run('(()=>{const b=document.querySelector(".reply-decision .primary");b.click();b.click();})()');
    await until('document.querySelector(".reply-decision .primary")?.textContent==="Cancel"');
    assert.deepEqual(await run('window.actions'),['merge_ready']);
    // The card names the merge request it showed: no Git status read first.
    const shownKey = {repo:'example/deck',branch:'fix/alert',root:'/repo',generation:1,head:'a'.repeat(40)};
    assert.deepEqual(await run('window.expected[0]'),shownKey);
    await choose('off');
    await click(card+' .primary');
    await until('!document.querySelector(".reply-decision")');
    assert.deepEqual(await run('window.actions'),['merge_ready','cancel_merge']);
    assert.deepEqual(await run('window.expected[1]'),shownKey);
    const input = 'document.querySelector(".composer textarea")';
    const hint = input + '.placeholder.includes("Measure · Tab to use")';
    const key = key => run(input + '.dispatchEvent(new KeyboardEvent("keydown",{key:'+JSON.stringify(key)+',bubbles:true,cancelable:true}))');
    await choose('decision_card');
    await run('window.scene("merge");window.steps()');
    await until('!!document.querySelector(".reply-decision")');
    assert.equal(await run(hint),false);
    await run('window.scene("none")');
    await until(hint);
    await choose('next_steps');
    await until('document.querySelectorAll(".reply-next-step").length===3');
    assert.equal(await run(hint),false);
    await key('Tab');
    assert.equal(await run(input+'.value'),'');
    assert.equal(await run('document.querySelector(".usage-credit-chip").textContent'),'Usage credits');
    await shot('desktop-three-suggestions');
    await choose('decision_card');
    await until(hint);
    assert.equal(await run('document.querySelectorAll(".reply-next-step").length'),0);
    await shot('desktop-suggestion-hint');
    await key('Tab');await until(input+'.value==="Measure again"');
    await shot('desktop-suggestion-filled');
    await run('(()=>{const el='+input+';Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set.call(el,"");el.dispatchEvent(new Event("input",{bubbles:true}));})()');
    await until(input+'.value===""');
    assert.equal(await run(hint),false,'clearing the filled draft keeps the hint dismissed');
    await run('window.steps()');await until(hint);
    await key('Escape');await until('!'+hint);
    await shot('desktop-suggestion-dismissed');
    await run('window.steps()');await until(hint);
    await choose('off');await until('!'+hint);
    await choose('decision_card');
    await run('window.scene("fix_checks")');
    await until('document.querySelector(".reply-decision small")?.textContent==="1 model turn"');
    await click(card+' summary');
    assert.match(await run('document.querySelector(".reply-decision pre").innerText'),/Windows failed/);
    await click(card+' .primary');await until('!document.querySelector(".reply-decision")');
    assert.equal(await run('window.actions.at(-1)'),'fix_checks');
    assert.deepEqual(await run('window.expected.at(-1)'),shownKey);
    // What GitHub would refuse is on the card before any tap: the button is off and says why.
    for (const [scene, why] of [['ship_blocked','main has no required checks on GitHub'],['ship_conflict','It conflicts with main']]) {
      await run('window.scene('+JSON.stringify(scene)+')');
      await until('document.querySelector(".reply-decision .primary")?.disabled===true');
      assert.equal(await run('document.querySelector(".reply-decision small").textContent'),why);
      assert.equal(await run('document.querySelectorAll(".reply-decision .pull-status li").length'),4);
      assert.equal(await run('document.querySelectorAll(".reply-decision .pull-status li.bad").length'),1);
      const before = await run('window.actions.length');
      await click(card+' .primary');await frame();
      assert.equal(await run('window.actions.length'),before,'a disabled Merge sends nothing');
      await shot('desktop-'+scene.replace('_','-'));
    }
    await run('window.scene("ship_waiting")');
    await until('document.querySelector(".reply-decision .primary")?.textContent==="Merge when checks pass"');
    assert.equal(await run('document.querySelector(".reply-decision .primary").disabled'),false);
    await shot('desktop-ship-waiting');
    await click(card+' .primary');
    await until('document.querySelector(".reply-decision .primary")?.textContent==="Cancel"');
    assert.equal(await run('window.actions.at(-1)'),'merge_ready');
    await click(card+' .primary');await until('!document.querySelector(".reply-decision")');
    await run('window.scene("question")');
    await until('document.querySelector(".reply-decision .primary")?.textContent==="Add logging"');
    await click(card+' .primary');await until('!document.querySelector(".reply-decision")');
    assert.deepEqual(await run('window.actions.at(-1)'),{id:'r',text:'Add logging',targets:['bot'],decisionKey:'question-1'});
    await run('window.scene("question")');await until('!!document.querySelector(".reply-decision .dismiss")');
    await click(card+' .dismiss');await until('!document.querySelector(".reply-decision")');
    assert.equal(await run('window.actions.at(-1)'),'question-1');
    // Several answers: the question form's look, one tap or your own words, and nothing sent by Not yet.
    const ask = '.bubble.bot.completed[data-seq="1"] .reply-question';
    await run('window.scene("pick")');await until('!!document.querySelector('+JSON.stringify(ask)+')');
    assert.equal(await run('document.querySelector(".reply-decision")'),null);
    assert.deepEqual(await run('[...document.querySelectorAll(".reply-question [role=radio] .qform-text")].map(e=>e.firstChild.textContent)'),['Stacked rows','Two columns','Keep current']);
    assert.equal(await run('document.querySelectorAll(".reply-question .qform-rec").length'),1);
    assert.match(await run('document.querySelector(".reply-question").textContent'),/Builder asksQuestionNot yet.*Turn ended · answer anytime/);
    await shot('desktop-reply-question');
    await run('(()=>{const b=document.querySelectorAll(".reply-question [role=radio]")[1];b.click();b.click();})()');
    await until('!document.querySelector(".reply-question")');
    assert.deepEqual(await run('window.actions.at(-1)'),{id:'r',text:'Two columns',targets:['bot'],decisionKey:'pick-1'});
    await run('window.scene("pick")');await until('!!document.querySelector(".reply-question")');
    await run('(()=>{const el=document.querySelector(".reply-question input");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(el,"Rows, but tighter");el.dispatchEvent(new Event("input",{bubbles:true}));})()');
    await until('!!document.querySelector(".reply-question .qform-other button")');
    assert.ok(await run('(()=>{const row=document.querySelector(".reply-question .qform-other");return row.querySelector("input").offsetWidth>row.querySelector("button").offsetWidth*2;})()'),'what you type stays readable beside Send');
    await shot('desktop-reply-question-typed');
    await click(ask+' .qform-other button');await until('!document.querySelector(".reply-question")');
    assert.deepEqual(await run('(({clientMessageId,...rest})=>rest)(window.actions.at(-1))'),{id:'r',text:'Rows, but tighter',targets:['bot'],maxBotHops:0,keepDefault:true});
    await run('window.scene("pick")');await until('!!document.querySelector(".reply-question")');
    await click(ask+' .qform-skip');await until('!document.querySelector(".reply-question")');
    assert.equal(await run('window.actions.at(-1)'),'pick-1');
    // Deck accepted reply 0's receipt; the newer reply 1 never takes the merge card.
    await run('window.acceptedSeq=0;window.scene("merge")');
    await until('!!document.querySelector(\'.bubble.bot.completed[data-seq="0"] .reply-decision\')');
    assert.equal(await run('document.querySelectorAll(".reply-decision").length'),1);
    assert.equal(await run('!!document.querySelector('+JSON.stringify(card)+')'),false,'the newer reply has no merge card');
  `, { plugins: [fixture] });
});

test('the mid-turn question form takes a pick, several picks and typed answers, and Skip', { timeout: 150000 }, async () => {
  await withAppearanceApp('question-form-desktop', String.raw`
    const type = async text => { await run('(()=>{const el=document.querySelector(".qform-ask input");Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(el,'+JSON.stringify(text)+');el.dispatchEvent(new Event("input",{bubbles:true}));})()');await until('!!document.querySelector(".qform-ask .qform-other button")'); };
    const click = selector => run('document.querySelector('+JSON.stringify(selector)+').click()');
    await run('window.scene("none");window.askForm()');
    await until('!!document.querySelector(".composer .qform-ask, .composer-input .qform-ask")');
    assert.deepEqual(await run('[...document.querySelectorAll(".qform-ask .qform-mark")].map(e=>e.textContent)'),['',''],'number keys cannot answer several questions, so none are shown');
    await shot('desktop-question-form');
    await click('.qform-ask .qform-option');
    await until('document.querySelector(".qform-ask .qform-q").textContent==="Which devices must pass?"');
    await click('.qform-ask .qform-option');
    await type('Older iPhones');
    assert.ok(await run('(()=>{const row=document.querySelector(".qform-ask .qform-other");return row.querySelector("input").offsetWidth>row.querySelector("button").offsetWidth*2;})()'));
    await shot('desktop-question-form-several');
    await click('.qform-ask .qform-other button');
    await until('document.querySelector(".qform-ask .qform-so-far").textContent.includes("Older iPhones")');
    await click('.qform-ask .qform-foot .primary');
    await until('!document.querySelector(".qform-ask")');
    assert.deepEqual(await run('window.actions.at(-1)'),{request:'q-1',answers:[['50 ms (Recommended)'],['iPhone','Older iPhones']]});
    await run('window.askForm()');await until('!!document.querySelector(".qform-ask")');
    await click('.qform-ask .qform-skip');await until('!document.querySelector(".qform-ask")');
    assert.deepEqual(await run('window.actions.at(-1)'),{request:'q-1',answers:null});
    // Folded by Esc, the question leaves the keys to the message box.
    const press = key => run('document.querySelector(\'textarea[aria-label="Message the room"]\').dispatchEvent(new KeyboardEvent("keydown",{key:'+JSON.stringify(key)+',bubbles:true,cancelable:true}))');
    await run('window.askOne()');await until('!!document.querySelector(".qform-ask")');
    assert.deepEqual(await run('[...document.querySelectorAll(".qform-ask .qform-mark")].map(e=>e.textContent)'),['1','2'],'single answers show their number key');
    const sent = await run('window.actions.length');
    await press('Escape');await until('!!document.querySelector(".qform-collapsed")');
    assert.equal(await press('Escape'),true,'a second Esc is not taken by the folded question');
    assert.equal(await press('1'),true,'a digit is typed, not sent as an answer');
    await press('ArrowDown');
    assert.equal(await run('window.actions.length'),sent);
    await click('.qform-collapsed');await until('!!document.querySelector(".qform-ask")');
    assert.equal(await run('document.querySelectorAll(".qform-option.on").length'),0,'arrows did not move the hidden highlight');
  `, { plugins: [fixture] });
});

test('the pull request card in the assistant conversation ships, cancels and reports', { timeout: 150000 }, async () => {
  await withAppearanceApp('ship-offers-desktop', String.raw`
    await run('window.scene("none");window.alfred()');
    await until('document.querySelectorAll("#alfred .ship-offer").length===4');
    const cardAt = n => '#alfred .ship-offer:nth-child('+n+')';
    const text = selector => run('document.querySelector('+JSON.stringify(selector)+')?.textContent');
    const click = selector => run('document.querySelector('+JSON.stringify(selector)+').click()');
    await shot('assistant-ship-cards');
    // Ready: one tap, for the commit the card showed.
    assert.equal(await text(cardAt(1)+' .primary'),'Merge');
    // What the Mac itself says this pull request is, beside the assistant's words.
    assert.equal(await text(cardAt(1)+' .source'),'example/deck · fix/alert · commit aaaaaaaa');
    assert.equal(await run('document.querySelectorAll('+JSON.stringify(cardAt(1)+' .pull-status li')+').length'),4);
    await run('(()=>{const b=document.querySelector('+JSON.stringify(cardAt(1)+' .primary')+');b.click();b.click();})()');
    await until('!!document.querySelector('+JSON.stringify(cardAt(1)+' .result')+')');
    assert.deepEqual(await run('window.shipped'),[{pr:84,head:'a'.repeat(40),repo:'example/deck'}]);
    assert.match(await text(cardAt(1)+' .result'),/^Deck is merging PR #84/);
    // Blocked: off, with the reason beside it.
    assert.equal(await run('document.querySelector('+JSON.stringify(cardAt(2)+' .primary')+').disabled'),true);
    assert.equal(await text(cardAt(2)+' small'),'main has no required checks on GitHub');
    await click(cardAt(2)+' .primary');
    assert.equal(await run('window.shipped.length'),1);
    // In flight: Cancel names the merge request the card showed.
    assert.equal(await text(cardAt(3)+' button'),'Cancel');
    await click(cardAt(3)+' button');
    await until('window.shipped.length===2');
    assert.deepEqual(await run('window.shipped[1]'),{room:'r',expected:{repo:'example/deck',branch:'fix/alert',root:'/repo',generation:1,head:'a'.repeat(40)}});
    // Merged: the result, and nothing to press.
    assert.match(await text(cardAt(4)+' strong'),/^Merged PR #84 into main at 1a2b3c4d\. Your Mac's main is updated and your 3 local changes there were kept\./);
    assert.equal(await run('document.querySelectorAll('+JSON.stringify(cardAt(4)+' button')+').length'),0);
    // A refusal from the Mac is shown on the card.
    await run('window.refuse=true');
    await click(cardAt(1)+' .primary');
    await until('document.querySelector('+JSON.stringify(cardAt(1)+' .result.error')+')?.textContent.includes("Nothing was merged")');
    await shot('assistant-ship-refused');
  `, { plugins: [fixture] });
});

const delegatedPrFixture = {
  name: 'delegated-pr-decision', enforce: 'pre',
  transform(_code, id) {
    if (!id.endsWith('/src/App.tsx')) return;
    return `import React from 'react';
import { HandoffPullRequestDecision } from './HandoffPullRequestDecision';
const head='a'.repeat(40);
const checkout={repo:'example/deck',branch:'fix/relay',root:'/fixture',generation:1};
const task={id:'task-1',workspaceId:'fixture',owner:{hostId:'project-host',workspaceId:'fixture',cwd:'/fixture',conversationId:'monitor'},revision:1,status:'needs_you',desiredState:'running',executionThreadId:'worker-room',attempts:[{runId:'run',finishedAtMs:null}],lineage:{assistant:{hostId:'assistant-host',assistantId:'assistant'},project:{hostId:'project-host',workspaceId:'fixture',cwd:'/fixture'}},resultData:{pendingApprovals:[{request:'approval'}],pendingQuestions:[{request:'ask'}]}};
let identity='project-host', key='offer-a', kind='pull_request', visible=true, blocking=false;
const approval={id:'bot',request:'approval',action:{kind:'plan',title:'Review plan',detail:'A harmless sample plan'}}; const ask={id:'bot',request:'ask',questions:[{header:'Choice',question:'Which color?',options:[{label:'Blue'},{label:'Red'}],multi_select:false}]};
const calls=[]; const backend={host:{connection:{get:()=>({status:{kind:'connected',hostId:identity}})}},roomState:async()=>({assistantTaskId:task.id,assistantOwner:task.lineage.assistant,runId:'run',approvals:blocking?[approval]:[],questions:blocking?[ask]:[]}),roomDecide:async(...args)=>{calls.push({cmd:'roomDecide',args});},roomAnswer:async(...args)=>{calls.push({cmd:'roomAnswer',args});},call:async(cmd,args)=>{
 calls.push({cmd,args});
 if(cmd==='room_reply_decision'){const labels={pull_request:'Open pull request',merge:'Merge when checks pass',fix_checks:'Fix checks',fix_failed:'Fix failed merge',merging:'Cancel',question:'Choose'};return {mode:'decision_card',replySeq:1,checkout,decision:visible?{key,head,kind,context:'Prepared work',question:labels[kind]+'?',primary:labels[kind],turns:0,dismissible:kind!=='merging',cancellable:kind==='merging',...(kind==='question'?{to:'bot',prompt:'Blue',choices:['Blue','Red']}: {})}:null};}
 if(cmd==='assistant_tasks_list')return {workspaceId:'fixture',tasks:[task]};
 if(cmd==='room_post_to')return {};
 if(cmd==='room_thread_git_action'){visible=false;return {message:'Pull request opened.'};}
 if(cmd==='room_reply_decision_dismiss')return {};
 throw new Error('unexpected call');
}};
window.prFixture={calls,stale:()=>{key='offer-b';},wrongHost:()=>{identity='other-host';},restore:()=>{identity='project-host';},show:next=>{kind=next;key=next;visible=true;},blocks:()=>{blocking=true;},mergeOnly:()=>{kind='merge';},hide:()=>{visible=false;}};
export function App(){const [rev,setRev]=React.useState(1);React.useEffect(()=>{window.prFixture.refresh=()=>setRev(r=>r+1);},[]);task.revision=rev;return <main className="rail"><HandoffPullRequestDecision task={{...task,revision:rev}} backend={backend}/></main>;}`;
  },
};

test('delegated Open PR card appears without a numbered PR; explicit click uses the exact worker and current checkout', async () => {
  await withAppearanceApp('delegated-pr-decision', String.raw`
    await until("!!document.querySelector('.assistant-handoff-pr .reply-decision')");
    const writes=()=>run("window.prFixture.calls.filter(c=>c.cmd==='room_thread_git_action')");
    assert.equal((await writes()).length,0,'display never opens a PR');
    await run("window.prFixture.stale(); document.querySelector('.assistant-handoff-pr .primary').click()");
    await until("document.querySelector('.assistant-handoff-pr [role=alert]')?.textContent.includes('changed')");
    assert.equal((await writes()).length,0,'stale card cannot open a PR');
    await until("!!document.querySelector('.assistant-handoff-pr .primary') && !document.querySelector('.assistant-handoff-pr .primary').disabled");
    await run("window.prFixture.wrongHost(); document.querySelector('.assistant-handoff-pr .primary').click()");
    await until("document.body.textContent.includes('Reconnect the owning machine') || !document.querySelector('.assistant-handoff-pr .primary')");
    assert.equal((await writes()).length,0,'changed host cannot open a PR');
    await run("window.prFixture.restore(); window.prFixture.refresh()");
    await until("!!document.querySelector('.assistant-handoff-pr .primary')");
    await run("document.querySelector('.assistant-handoff-pr .primary').click()");
    await until("document.body.textContent.includes('Pull request opened.')");
    const actions=await writes(); assert.equal(actions.length,1);
    assert.equal(actions[0].args.id,'worker-room');
    assert.deepEqual(actions[0].args.action,{kind:'open_pull_request',expected:{repo:'example/deck',branch:'fix/relay',root:'/fixture',generation:1,head:'a'.repeat(40)}});
  `,{plugins:[delegatedPrFixture]});
});

test('delegated native decisions and blocking approval/question cards appear without opening the worker thread', async () => {
  await withAppearanceApp('delegated-native-cards', String.raw`
    await until("!!document.querySelector('.assistant-handoff-pr .reply-decision')");
    for(const [kind,label] of [['merge','Merge when checks pass'],['fix_checks','Fix checks'],['fix_failed','Fix failed merge'],['merging','Cancel']]) {
      await run('window.prFixture.show('+JSON.stringify(kind)+'); window.prFixture.refresh()');
      await until('document.querySelector(".assistant-handoff-pr .reply-decision .primary")?.textContent==='+JSON.stringify(label));
    }
    assert.equal(await run("window.prFixture.calls.filter(c=>c.cmd==='room_thread_git_action').length"),0);
    await run("window.prFixture.show('question'); window.prFixture.refresh()");
    await until("!!document.querySelector('.assistant-handoff-pr .reply-question')");
    await run("window.prFixture.hide(); window.prFixture.blocks(); window.prFixture.refresh()");
    await until("!!document.querySelector('.assistant-handoff-pr .approval-plan-card') && !!document.querySelector('.assistant-handoff-pr .qform-ask')");
    assert.equal(await run("document.querySelectorAll('.assistant-handoff-pr [data-answer=always]').length"),0);
    assert.equal(await run("window.prFixture.calls.filter(c=>['roomDecide','roomAnswer'].includes(c.cmd)).length"),0);
    await run("document.querySelector('.assistant-handoff-pr [data-answer=once]').click()");
    await until("window.prFixture.calls.some(c=>c.cmd==='roomDecide')");
    assert.deepEqual(await run("window.prFixture.calls.find(c=>c.cmd==='roomDecide').args"),['worker-room','approval',true,false]);
    await until("!!document.querySelector('.assistant-handoff-pr .qform-ask .qform-option')");
    await run("document.querySelector('.assistant-handoff-pr .qform-ask .qform-option').click()");
    await until("window.prFixture.calls.some(c=>c.cmd==='roomAnswer')");
    assert.deepEqual(await run("window.prFixture.calls.find(c=>c.cmd==='roomAnswer').args"),['worker-room','ask',[['Blue']]]);
  `,{plugins:[delegatedPrFixture]});
});
