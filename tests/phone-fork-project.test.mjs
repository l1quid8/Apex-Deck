import test from 'node:test';
import { withPhoneApp } from './helpers/electron-phone-app.mjs';

// Issue 421: a phone thread could only be forked into a project already on the list, and only from another machine's.
const claude = { id: 'claude', display_name: 'Claude', persona: '', backend: { kind: 'agent', tool: 'claude', model: 'opus' }, appearance: { seed: 'claude', color: '#80ceca' }, access: 'full' };
const said = { seq: 0, originSeq: 0, speaker: { kind: 'human' }, text: 'Look at the login bug', at: 1 };
const machine = {
  capabilities: ['project_lifecycle_v1'],
  session: { version: 1, workspaces: [{ id: 'v', name: 'Server', path: '/srv', hostId: 'vps' }, { id: 'w', name: 'Sample', path: 'C:\\sample' }],
    // Another machine's thread with the same id comes first in the list.
    panes: [{ id: 'room', workspaceId: 'v', kind: 'chat', title: 'Server thread', activeAt: 1 }, { id: 'room', workspaceId: 'w', kind: 'chat', title: 'Login bug', activeAt: 2 }], profiles: [claude], profileRevision: 0 },
  rooms: { room: { participants: [claude], options: { policy: 'mention', max_bot_hops: 2 }, transcript: [said], pins: [], compaction: null, usage: {} } },
};

/** Runs in the page: a Windows machine with two drives, whose folders come back the way Windows resolves them. */
const commands = (host) => {
  const folders = { 'C:\\Users\\me': ['code'], 'D:\\': ['games', 'new-app'], 'D:\\new-app': [] };
  const parents = { 'D:\\new-app': 'D:\\' };
  return {
    folder_list: ({ path }) => {
      const at = path ?? 'C:\\Users\\me';
      host.calls.push(['folder', path]);
      if (!folders[at]) throw new Error('No folder ' + at);
      return { path: '\\\\?\\' + at, parent: parents[at] ? '\\\\?\\' + parents[at] : null, folders: folders[at], files: [], drives: ['C:\\', 'D:\\'] };
    },
    project_add: ({ path, name }) => { host.calls.push(['project', path]); return { path: '\\\\?\\' + path, name: name ?? path.split('\\').pop(), removed: false, revision: 1 }; },
    room_import: ({ id, snapshot, cwd }) => { host.calls.push(['import', snapshot.transcript.length, cwd]); host.rooms[id] = snapshot; },
  };
};

test('phone: a thread forks from its menu into a new project on another drive', { timeout: 150000 }, async () => {
  await withPhoneApp('phone-fork-project', machine, commands, String.raw`
    const find=words=>'[...document.querySelectorAll(".ph-sheet button")].find(b=>!b.disabled&&b.textContent.includes('+JSON.stringify(words)+'))';
    const tap=async words=>{ await until('!!'+find(words),words); await run(find(words)+'.click()'); };
    await open('Login bug');
    await run('document.querySelector(".ph-menu-btn").click()');
    await tap('Fork to another project');
    await tap('Choose a folder on Studio');
    await until('document.querySelector(".ph-path")?.textContent==='+JSON.stringify('C:\\Users\\me'),'the home folder, as people write it');
    const drive='[...document.querySelectorAll(".ph-sheet button, .ph-sheet option")].find(b=>/^D:/.test(b.textContent.trim()))';
    await until('!!'+drive,'the other drive');
    await run('(()=>{const d='+drive+';if(d.tagName==="OPTION"){const s=d.closest("select");s.value=d.value;s.dispatchEvent(new Event("change",{bubbles:true}));}else d.click();})()');
    await tap('new-app');
    await until('document.querySelector(".ph-path")?.textContent==='+JSON.stringify('D:\\new-app'),'the new folder');
    await calls();
    // Two quick taps make one fork.
    await run('(()=>{const b='+find('Use this folder')+';b.click();b.click();})()');
    await until('!document.querySelector(".ph-path")&&window.host.session.panes.length===3','the fork');
    assert.deepEqual(await calls(),[['project','D:\\new-app'],['import',1,'\\\\?\\D:\\new-app']]);
    const session=await run('window.host.session');
    const project=session.workspaces.find(w=>w.path==='\\\\?\\D:\\new-app');
    const fork=session.panes.find(p=>p.id!=='room');
    assert.deepEqual([fork.title,fork.workspaceId,fork.fork.from],['Login bug (fork)',project.id,'room']);
    await until('document.querySelector(".ph-nav-title")?.textContent.includes("Login bug (fork)")','the fork to open');
  `, { timeoutMs: 60000 });
});
