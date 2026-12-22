// The skills panel over a pretend machine, for deck-skills-settings-component.test.mjs.
import React from 'react'; import {createRoot} from 'react-dom/client';
import '/src/styles.css'; import '/src/phone/phone.css'; import {DeckSkillsSettings} from '/src/DeckSkillsSettings.tsx';
const f=window.fixture={calls:[],hold:null};
const root=createRoot(document.getElementById('root'));
f.mount=(phone)=>{
  const saved=new Map(); let agentsLoad=true, changed=()=>{};
  const list=()=>({skills:[{id:'ui-101',title:'UI 101',description:'d',mine:false},...[...saved.values()].map(({id,title,description})=>({id,title,description,mine:true}))],skipped:[{folder:'notes',why:"This isn't a skill Deck saved. Import it in Settings."}],agentsLoad});
  const backend={supports:name=>name==='skills_v1',onSkillsChanged:async cb=>{changed=cb;return()=>{}},call:async(cmd,args)=>{
    f.calls.push([cmd,args]);
    if(cmd==='skills_list')return list();
    if(cmd==='chat_profiles')return{backends:[{tool:'claude_code',chatOk:true},{tool:'codex',chatOk:true}]};
    if(cmd==='skill_read')return saved.get(args.id)??{id:'ui-101',title:'UI 101',description:'Hierarchy, spacing and states.',body:'# UI 101\n\nOne accent.',resources:[]};
    if(cmd==='skill_draft')return{title:'iOS like Apple',description:'Use for iOS screens that should feel like Apple made them.',instructions:'## Principles\n\n- Space is the design. When two things compete, remove one.\n- One accent, on the primary action.\n\n## Common mistakes\n\nA card inside a card. averyveryverylongwordwithoutanyspacesthatcouldpushthepagewiderthanthephonescreenitisshownon\n\n## Verification\n\nCapture 393, 768 and 1360.',resources:[{name:'list-row.swift',text:'struct Row {}'}],questions:args.request.note?[]:[{question:'Should motion be in scope?',assumed:'Yes, but only to explain where something came from'},{question:'Is 44 px the minimum for every control?',assumed:'Yes'}],notes:args.request.note?[]:["Couldn't use https://example.com/a-very-long-address/that-goes-on-and-on/and-on: the page didn't answer"]};
    if(cmd==='skill_test')return'Here is a calm settings screen:\n\n1. One accent on Save.';
    if(cmd==='skill_save'){const id=args.id??'my-ios-like-apple';const skill={id,title:args.skill.title,description:args.skill.description,body:'# '+args.skill.title+'\n\n'+args.skill.instructions,resources:args.skill.resources};saved.set(id,skill);changed();return skill;}
    if(cmd==='skill_delete'){saved.delete(args.id);changed();return null;}
    if(cmd==='skill_export')return'/Users/me/Downloads/my-ios-like-apple';
    if(cmd==='settings_skills_set'){agentsLoad=args.agentsLoad;return{agentsLoad};}
    throw Error('unexpected '+cmd);
  }};
  const profiles=[],disabledProviders=[];
  const panel=React.createElement(DeckSkillsSettings,{key:Math.random(),backend,profiles,disabledProviders,machine:'Studio',links:!phone,phone});
  root.render(phone?React.createElement('div',{className:'ph-app',style:{height:'100vh',overflow:'auto'}},React.createElement('div',{style:{padding:'16px',background:'var(--panel)'}},panel)):React.createElement('div',{style:{height:'100vh',overflow:'auto',padding:'24px'}},React.createElement('div',{style:{maxWidth:'820px',margin:'0 auto'}},panel)));
};
window.ready=true;
