import test from 'node:test';
import assert from 'node:assert/strict';
import { withAppearanceApp } from './helpers/appearance-app.mjs';

// The real App, terminals and question on the demo backend, which records the programs it is told to end.
const watched = {
  name: 'watch-programs', enforce: 'pre',
  transform(code, id) {
    if (!id.endsWith('/src/App.tsx')) return;
    const next = code.replace('import { getBackend, type Backend', 'import { getBackend as demoBackend, type Backend');
    assert.notEqual(next, code);
    return next + `
const spawned: string[] = [], killed: string[] = [];
Object.assign(window, { spawned, killed });
async function getBackend() {
  const base: any = await demoBackend();
  const { ptySpawn, ptyKill } = base;
  (window as any).typeInto = (id: string, text: string) => base.ptyWrite(id, text);
  return Object.assign(base, {
    ptySpawn: async (args: any) => { spawned.push(args.id); return ptySpawn(args); },
    ptyKill: async (id: string) => { killed.push(id); return ptyKill(id); },
  });
}
`;
  },
};

test('Close all in the real App: one live question for terminals, and the side terminal keeps running', { timeout: 200000 }, async () => {
  await withAppearanceApp('close-all-panes', String.raw`
    // The map's slot around each pane has the same id, so count the panes themselves.
    const deck=async(section,panes,more={})=>{
      const session={version:1,workspaces:[{id:'a',name:'Alpha',path:'/demo/alpha'},{id:'b',name:'Beta',path:'/demo/beta'}],panes,profiles:[],profileRevision:0,activeWorkspace:'a',focusedPane:panes[0].id,section,
        arrangements:{[':'+section]:{mode:'grid',order:panes.map(p=>p.id),zoom:1,focusShare:.58}},rightPanel:{open:false,full:false,tabs:[],active:'dashboard'},canvasVersion:1,...more};
      await win.loadURL(new URL('/branding/mark.svg',win.webContents.getURL()).href);
      await run('localStorage.clear();localStorage.setItem("apex-deck.demo.session.v1",'+JSON.stringify(JSON.stringify(session))+')');
      await load();
      await until('document.querySelectorAll(".pane[data-pane-id]").length==='+panes.length,'the panes of '+section);
    };
    const closeAll='document.querySelector("[aria-label=\\"Close all panes\\"]")';
    const panes='[...document.querySelectorAll(".pane[data-pane-id]")].filter(p=>p.getClientRects().length).map(p=>p.dataset.paneId)';
    const title='document.querySelector("#confirm-title")?.textContent';
    const answer=async label=>{await run('[...document.querySelectorAll(".confirm-actions button")].find(b=>b.textContent==='+JSON.stringify(label)+').click()');await frame();};
    const terminal=(id,name)=>({id,workspaceId:'a',kind:'terminal',title:name});

    // Two real terminals. The question names both, then only the one still running.
    await deck('code',[terminal('one','One'),terminal('two','Two')]);
    for(const id of ['one','two']){
      const start='document.querySelector("[data-pane-id='+id+'] .terminal-stopped .primary")';
      await until('!!'+start+'&&!'+start+'.disabled');await run(start+'.click()');
    }
    await until('window.spawned.length===2');
    await until('!'+closeAll+'.disabled');
    await run(closeAll+'.click()');
    await until(title+'==="2 terminals are still running."');
    assert.deepEqual(await run('[...document.querySelectorAll("#confirm-rows li")].map(li=>li.textContent)'),['One · Alpha','Two · Alpha']);
    await shot('close-all-question');
    await answer('Keep open');
    assert.equal(await run('!!document.querySelector(".confirm")'),false);
    assert.deepEqual(await run('window.killed'),[]);
    await run(closeAll+'.click()');
    await until(title+'==="2 terminals are still running."');
    await run('window.typeInto("one:1","exit\\r")');
    await until(title+'==="Two is still running."','the question to leave out the terminal that ended');
    await until('document.activeElement.textContent==="Keep open"','the changed question to start on Keep open');
    await answer('End and close');
    await until('window.killed.length===1');
    assert.deepEqual(await run('window.killed'),['two:1']);
    await until(panes+'.join()==="one"','the ended terminal to stay with its output');

    // A preview filling the window hides the other panes, so the button is off.
    await deck('code',[{id:'web',workspaceId:'a',kind:'preview',title:'Web',url:'http://localhost:9/'}]);
    await until('!'+closeAll+'.disabled');
    const full='document.querySelector("[data-pane-id=web] [aria-label=\\"Full window\\"]")';
    await until('!!'+full+'&&!'+full+'.disabled');await run(full+'.click()');
    await until(closeAll+'.disabled');
    await run('document.querySelector("[data-pane-id=web] [aria-label=\\"Back to the deck\\"]").click()');
    await until('!'+closeAll+'.disabled');

    // Threads from Alpha close while Beta is picked in the sidebar. The side terminal stays in Alpha, still running.
    await size(1500,800);
    await deck('threads',['t0','t1'].map((id,i)=>({id,workspaceId:'a',kind:'chat',title:'Thread '+i,sample:true})),{rightPanel:{open:true,full:false,tabs:[{id:'terminal',kind:'terminal',usedAt:1}],active:'terminal'}});
    await until('window.spawned.join()==="right-terminal-/demo/alpha:1"','the side terminal to start');
    await run('document.querySelector("[data-workspace=b]").click()');
    await until('!!document.querySelector(".ws-row.active [data-workspace=b]")','Beta to be picked');
    await until('!'+closeAll+'.disabled');
    await run(closeAll+'.click()');
    await until(panes+'.length===0');
    await sleep(200);
    assert.deepEqual(await run('window.killed'),[]);
    assert.deepEqual(await run('window.spawned'),['right-terminal-/demo/alpha:1']);
    assert.equal(await run('!!document.querySelector(".confirm")'),false,'threads close without a question');
    await shot('close-all-side-terminal');
  `, { plugins: [watched] });
});
