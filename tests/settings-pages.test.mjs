import test from 'node:test';
import { withAppearanceApp } from './helpers/appearance-app.mjs';

test('nine sections, pages that open from a row and lead back, and old names still open', { timeout: 120000 }, async () => {
  await withAppearanceApp('settings-pages', `
    const nav=(name)=>run("[...document.querySelectorAll('.nav-item')].find(b=>b.textContent.trim()==="+JSON.stringify(name)+").click()");
    const title=()=>run("document.querySelector('.settings-head h2').textContent");
    const active=()=>run("document.querySelector('.nav-item.active').textContent.trim()");
    const key=(k)=>run("window.dispatchEvent(new KeyboardEvent('keydown',{key:"+JSON.stringify(k)+",bubbles:true,cancelable:true}))");
    const open=(place)=>run("window.dispatchEvent(new CustomEvent('deck:open-settings',{detail:"+JSON.stringify(place)+"}))");
    await openAppearance();
    assert.deepEqual(await run("[...document.querySelectorAll('.nav-item .nav-label')].map(b=>b.textContent)"),['General','Appearance','Voice','Providers','Agents','Skills & extensions','Code','Machines','About']);

    await nav('Code'); await until("!!document.getElementById('open-worktrees')");
    await run("document.getElementById('open-worktrees').click()"); await until("!!document.querySelector('.settings-back')");
    assert.equal(await title(),'Worktrees'); assert.equal(await active(),'Code','the section stays marked');
    await until("document.activeElement===document.querySelector('.settings-back')",'the way back to take focus');
    await key('Escape'); await until("!document.querySelector('.settings-back')");
    assert.equal(await title(),'Code','Escape goes back one page, and Settings stays open');
    assert.equal(await run("document.activeElement.id"),'open-worktrees','focus returns to the row that opened the page');

    // A search result on a page opens that page and marks its control.
    await run("(()=>{const i=document.querySelector('.settings-search-wrap input');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(i,'cursor size');i.dispatchEvent(new Event('input',{bubbles:true}));})()");
    await until("!!document.querySelector('.search-result')"); await run("document.querySelector('.search-result').click()");
    await until("document.querySelector('.settings-back')?.textContent==='Machines'",'the page the result is on');
    assert.equal(await title(),'Computer use');

    // Voice's API keys row lands on the keys, not on the top of Providers.
    await nav('Voice'); await until("[...document.querySelectorAll('.settings-page-row')].some(b=>b.textContent.startsWith('API keys'))");
    await run("[...document.querySelectorAll('.settings-page-row')].find(b=>b.textContent.startsWith('API keys')).click()");
    await until("document.querySelector('.settings-head h2')?.textContent==='Providers'&&document.getElementById('api-key')?.classList.contains('search-highlight')",'the keys to be marked');
    await until("(()=>{const r=document.getElementById('api-key').getBoundingClientRect();return r.top<innerHeight&&r.bottom>0})()",'the keys to be in view');

    for (const [place,heading,section] of [['calls','Voice','Voice'],['threads','Agents','Agents'],['models','Providers','Providers'],['mods','Skills & extensions','Skills & extensions'],['data','About','About'],['shortcuts','Keyboard shortcuts','Code']]) {
      await open(place); await until("document.querySelector('.settings-head h2')?.textContent==="+JSON.stringify(heading),place);
      assert.equal(await active(),section,place);
    }
  `, { timeoutMs: 60000 });
});
