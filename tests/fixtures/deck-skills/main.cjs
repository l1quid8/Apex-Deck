// Drives page.js in Electron, for deck-skills-settings-component.test.mjs.
const {app,BrowserWindow}=require('electron');const assert=require('node:assert/strict');const fs=require('node:fs');const path=require('node:path');
const shots=process.env.APEX_SKILL_SHOTS;
app.whenReady().then(async()=>{try{
  const win=new BrowserWindow({show:false,width:1360,height:900,useContentSize:true,webPreferences:{backgroundThrottling:false}});
  const js=code=>win.webContents.executeJavaScript(code);
  const wait=async(code)=>{for(let i=0;i<400;i++){if(await js('!!('+code+')'))return;await new Promise(r=>setTimeout(r,20));}throw Error('Timeout: '+code+'\n'+await js('document.body.innerText'));};
  const has=text=>wait('document.body.innerText.includes('+JSON.stringify(text)+')');
  const click=async label=>{const find='[...document.querySelectorAll("button")].find(b=>(b.getAttribute("aria-label")||b.textContent).trim()==='+JSON.stringify(label)+'&&!b.disabled)';await wait(find);await js(find+'.click()');};
  const fill=async(label,value)=>{await js('(()=>{const want='+JSON.stringify(label)+';const el=[...document.querySelectorAll("input,textarea")].find(e=>[e.getAttribute("aria-label"),...[...(e.labels||[])].map(l=>l.firstChild&&l.firstChild.textContent)].includes(want));if(!el)throw Error("no field "+want);Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el),"value").set.call(el,'+JSON.stringify(value)+');el.dispatchEvent(new Event("input",{bubbles:true}));})()');};
  const pick=async(text,name,content)=>js('(()=>{const label=[...document.querySelectorAll("label.dsk-btn")].find(l=>l.textContent.trim()==='+JSON.stringify(text)+');const input=label.querySelector("input");const data=new DataTransfer();data.items.add(new File(['+JSON.stringify(content)+'],'+JSON.stringify(name)+'));input.files=data.files;input.dispatchEvent(new Event("change",{bubbles:true}));})()');
  const calls=async cmd=>js('window.fixture.calls.filter(c=>c[0]==='+JSON.stringify(cmd)+').map(c=>c[1])');
  for(const [width,phone] of [[1360,false],[393,true],[375,true]]){
    win.setContentSize(width,900);
    await win.loadURL(process.env.SKILLS_URL);
    await wait('window.ready');await wait('innerWidth==='+width);
    const seen=async name=>{
      const bad=await js(`(()=>{const min=${phone?43.5:24};const out=[];
        const box=document.querySelector('.dsk-library').getBoundingClientRect();
        for(const el of document.querySelectorAll('.dsk-library *')){const r=el.getBoundingClientRect();if(r.width&&r.right>box.right+1&&!el.closest('.dsk-file'))out.push('overflow '+el.className+' '+el.textContent.slice(0,30));}
        for(const el of document.querySelectorAll('.dsk-library :is(button,select,label.dsk-btn,summary,input[type=text],input[type=search])')){const r=el.getBoundingClientRect();if(r.width&&(r.height<min&&!el.closest('.dsk-skipped')))out.push('small '+r.height+' '+(el.className||el.tagName)+' '+el.textContent.slice(0,30));}
        for(const el of document.querySelectorAll('.dsk-library :is(input,textarea,select)')){if(!el.labels?.length&&!el.getAttribute('aria-label'))out.push('unnamed '+el.outerHTML.slice(0,80));}
        if(document.documentElement.scrollWidth>innerWidth)out.push('page scrolls sideways');return out;})()`);
      assert.deepEqual(bad,[],name+' at '+width);
      if(shots){fs.mkdirSync(shots,{recursive:true});await new Promise(r=>setTimeout(r,120));fs.writeFileSync(path.join(shots,name+'-'+width+'.png'),(await win.webContents.capturePage()).toPNG());}
    };
    await js('window.fixture.mount('+phone+')');
    await has('15 built in, 0 yours');await has("1 folder isn't a skill");
    assert.equal(await js('document.querySelectorAll(".dsk-list li").length'),15);
    assert.equal(await js('document.body.innerText.includes("Import folder")'),!phone);
    await click('Mine');await has("You haven't made a skill yet.");await click('All');
    await seen('library');

    await click('Create a skill');await has('What should this skill teach?');
    await wait('document.querySelector("select option")');
    assert.equal(await js('[...document.querySelectorAll("button")].find(b=>b.textContent==="Generate draft").disabled'),true);
    await fill('What should this skill teach?','iOS like Apple');
    assert.equal(await js('[...document.querySelectorAll("button")].some(b=>b.textContent==="Links")'),!phone);
    await pick('Files','tokens.md','8px rhythm');await has('tokens.md');
    await pick('Files','photo.bin','\0');await has("photo.bin isn't a text file.");
    await click('Code');await fill('Code sample','let a = 1');await click('Add');await has('pasted-code.txt');
    await seen('create');
    await click('Generate draft');await has('Draft · not saved');await has('2 questions before this is good');
    const request=(await calls('skill_draft')).at(-1);
    assert.deepEqual(request.request.references.map(r=>r.name),['tokens.md','pasted-code.txt']);
    assert.equal(request.writer.access,'read');
    assert.equal((await calls('skill_save')).length,0,'nothing is saved until the person keeps it');
    await seen('draft');

    await fill('Should motion be in scope?','No');await click('Update draft');
    await wait('!document.body.innerText.includes("before this is good")');
    assert.equal((await calls('skill_draft')).at(-1).request.note,'Should motion be in scope?\nNo');
    await click('Test on a prompt');await fill('Test prompt','A settings screen');await click('Run test');await has('Claude Code answered');
    await seen('tested');
    await fill('Title','iOS like Apple 2');await click('Save to library');
    await has('Saved. You can pick it from');await has('iOS like Apple 2');
    await seen('detail');

    await click('Edit');await wait('document.querySelector("fieldset")');
    assert.equal(await js('[...document.querySelectorAll("button")].find(b=>b.textContent==="Save changes").disabled'),true);
    await fill('When to use it','For iOS.');await has('Changes not saved');
    await click('‹ Skills');await click('Continue');await click('Save changes');await has('Saved. You can pick it from');
    assert.equal((await calls('skill_save')).at(-1).id,'my-ios-like-apple');
    await click('Export');await has('Exported to /Users/me/Downloads');
    await click('Delete…');await has('Delete it from Studio?');await click('Delete');await has('Skill deleted.');await has('15 built in, 0 yours');

    await pick('Import file','SKILL.md','---\nname: calm\ndescription: Calm things\n---\n# Calm\n\nBreathe.');
    await has('Imported. Read it before you save');
    await click('Discard');await has('Discard this draft?');await click('Discard');await has('Library');
    await js('document.querySelector("input[role=switch]").click()');
    await wait('window.fixture.calls.some(c=>c[0]==="settings_skills_set")&&!document.querySelector("input[role=switch]").checked');
  }
  app.exit(0);
}catch(error){console.error(error);app.exit(1);}});
