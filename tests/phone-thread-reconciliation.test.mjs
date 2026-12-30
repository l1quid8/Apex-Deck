import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import { emptyCatalog, parseChatList, withListedRooms, promotedWork } from '../src/chatCatalog.ts';
import React from 'react';
import { cacheLayout } from '../src/phone/liveAgents.ts';
import { discoverWorkspaces, reconcileWorkPanes, workPresentation } from '../src/workThreadMetadata.ts';
import { withoutTrashedPanes, closeTrashedPanes } from '../src/threadTrash.ts';
import { sidebarSections } from '../src/sidebarModel.ts';
import { pruneOpenThreads, openKeyParts } from '../src/phone/openThreads.ts';
import { findRoom } from '../src/chatCatalog.ts';

const { transform } = createRequire(import.meta.url)('sucrase');
const source = fs.readFileSync(new URL('../src/phone/PhoneApp.tsx', import.meta.url), 'utf8');
const start = source.indexOf('  const savedPanes =');
const end = source.indexOf('  // The queue outlives renders', start);
const presentationStart = source.indexOf('  const presentation = useMemo(() => workPresentation');
const presentationEnd = source.indexOf('  const phoneHost =', presentationStart);
const code = transform(source.slice(presentationStart, presentationEnd) + source.slice(start, end), { transforms: ['typescript'] }).code;
const workspaces = [{ id: 'w', name: 'Project', path: '/repo' }];
const pane = { id: 'thread', workspaceId: 'w', kind: 'chat', title: 'Saved title' };

test('actual phone Work rows include CLI threads once and keep identical ids on another host', () => {
  let chatView = withListedRooms(emptyCatalog(), 'local', 'Mac', parseChatList('local', {rooms:[{id:'cli',kind:'work',cwd:'/repo',title:'CLI plans'}]}), 1);
  chatView = withListedRooms(chatView, 'vps', 'VPS', parseChatList('vps', {rooms:[{id:'cli',kind:'work',cwd:'/repo',title:'VPS plans'}]}), 1);
  const start = source.indexOf('  const fromChats =');
  const end = source.indexOf('  /** The chat a sheet acts on:', start);
  const code = transform(source.slice(start,end), {transforms:['typescript','jsx'],jsxRuntime:'classic'}).code;
  const render = (panes, threadPulls = true) => new Function('React','chatView','promotedWork','panes','sessionHost','linkOf','ageWords','WithPull','PullMark','threadPulls', `${code};return fromChats;`)(React,chatView,promotedWork,panes,p => p.hostId,()=>null,()=> 'New','row','mark',threadPulls);
  assert.deepEqual(render([]).map(group=>[group.hostId,group.rows.length]), [['local',1],['vps',1]]);
  assert.deepEqual(render([{id:'cli',hostId:'local'}]).map(group=>[group.hostId,group.rows.length]), [['vps',1]]);
  // Its pull request, and the tap over it, both go when Settings hides them.
  const pr = {repo:'org/repo',number:388,state:'merged'};
  chatView = withListedRooms(emptyCatalog(), 'local', 'Mac', parseChatList('local', {rooms:[{id:'cli',kind:'work',cwd:'/repo',title:'CLI plans',pr}]}), 1);
  const pulls = shown => { const row = render([], shown)[0].rows[0]; return [row.props.pull, row.props.children.props.children.find(part => part?.type === 'mark')?.props.pull]; };
  assert.deepEqual(pulls(true), [pr, pr]);
  assert.deepEqual(pulls(false), [undefined, undefined]);
});
const listed = (rows, at) => withListedRooms(emptyCatalog(), 'local', 'Mac', parseChatList('local', { rooms: rows.map(row => ({ id: 'thread', kind: 'work', cwd: '/repo', title: 'Host title', metadataRevision: 1, ...row })) }), at);

const machineThreadKey = (host, id) => JSON.stringify([host, id]);
const flagsStart = source.indexOf('const WORK_FLAGS_KEY');
const flagsCode = transform(source.slice(flagsStart, source.indexOf('function readSession', flagsStart)), { transforms: ['typescript'] }).code;
function phone(storage = new Map()) {
  const refs = [];
  let cursor = 0;
  const env = {
    session: { version: 1, workspaces, panes: [pane], profiles: [] }, workspaces,
    catalog: emptyCatalog(), seen: {}, visibleAssistantRegistry: {}, links: [{ id: 'local', status: 'online' }], onlineKey: 'local',
    sessionRef: { current: null }, SESSION_KEY: 'session', cacheLayout, hosts: [], machineThreadKey,
    localStorage: { getItem: key => storage.get(key) ?? null, setItem: (key,value) => storage.set(key,value) },
    linkOfPane: pane => env.linkOf(env.session.workspaces.find(w => w.id === pane.workspaceId)?.hostId ?? 'local'),
    useState: init => [init(), () => {}],
    discoverWorkspaces, workSpace: (host, path) => `chat-work:${host}:${path}`, folderName: path => path.split("/").pop(),
    reconcileWorkPanes, workPresentation, withoutTrashedPanes, closeTrashedPanes, sidebarSections,
    mergeAssistantPanes: panes => panes, linkOf: id => env.links.find(link => link.id === id),
    useMemo: fn => fn(), useEffect: fn => fn(),
    useRef: value => refs[cursor++] ?? (refs[cursor - 1] = { current: value }),
    setSession: change => { env.session = typeof change === 'function' ? change(env.session) : change; },
  };
  Object.assign(env, new Function('env', `with(env){${flagsCode};return {readWorkFlags, WORK_FLAGS_KEY}}`)(env));
  return { env, render() { cursor = 0; return new Function('env', `with(env){${code};return {panes,sections,workspaces}}`)(env); } };
}

test('actual phone saved Work presentation hides a missing folder and restores its original history', () => {
  const p = phone();
  p.env.catalog = listed([{cwdAvailable:false}], 1);
  const view = p.render();
  assert.deepEqual(view.workspaces, []);
  assert.deepEqual(view.panes, []);
  assert.deepEqual(view.sections.projects, []);
  assert.equal(p.env.session.workspaces[0].id, 'w');
  assert.equal(p.env.session.panes[0].id, 'thread');
  p.env.catalog = listed([{cwdAvailable:true}], 2);
  assert.equal(p.render().sections.projects[0].panes[0].id, 'thread');
  assert.equal(p.env.session.panes.length, 1);
});

test('a phone paired only to the VPS groups rooms by project and includes empty projects', () => {
  const p = phone();
  p.env.session = null;
  p.env.links = [{id:'vps', status:'online'}];
  const rooms = [
    {id:'one', kind:'work', cwd:'/srv/Apex-Deck'},
    {id:'two', kind:'work', cwd:'/srv/worktrees/fix', projectCwd:'/srv/Apex-Deck'},
    {id:'three', kind:'work', cwd:'/srv/arcane_trader'},
  ];
  p.env.catalog = withListedRooms(emptyCatalog(), 'vps', 'Server', parseChatList('vps', {rooms}), 1);
  p.env.catalog.hosts.vps.projects = [{name:'Empty', path:'/srv/empty', removed:false, revision:1}];
  p.render();
  const {sections, panes} = p.render();
  assert.equal(panes.find(pane => pane.id === 'two').mount, '/srv/worktrees/fix');
  assert.deepEqual(Object.fromEntries(sections.projects.map(({workspace, panes}) => {
    assert.equal(workspace.hostId, 'vps');
    return [workspace.path, panes.map(p => p.id).sort()];
  })), {'/srv/Apex-Deck':['one','two'], '/srv/arcane_trader':['three'], '/srv/empty':[]});
});

function vpsThreadFixture(macPanes = []) {
  const storage = new Map();
  const project = { ...workspaces[0], hostId: 'vps' };
  let row = { id: 'thread', kind: 'work', cwd: '/repo', title: 'First send', metadataRevision: 1 };
  function reload(macOnline = false) {
    const p = phone(storage);
    const env = p.env;
    env.session = { ...env.session, workspaces: [project], panes: macPanes, macPaneIds: macPanes.map(p => p.id) };
    env.links = [{id:'vps', status:'online'}];
    async function refreshChats(host) {
      assert.equal(host, 'vps');
      const rows = parseChatList(host, {rooms:[row]});
      env.catalog = withListedRooms(emptyCatalog(), host, 'Server', rows, row.metadataRevision);
      return rows;
    }
    const host = { machine: {kind:'server'}, backend: {async call(method, fields) {
      assert.equal(method, 'chat_update_meta');
      assert.equal(fields.id, row.id);
      if (fields.title !== undefined) Object.assign(row, { title: fields.title, titleExplicit: true });
      if (fields.archived !== undefined) Object.assign(row, { archived: fields.archived, archiveExplicit: true });
      row.metadataRevision++;
    }} };
    Object.assign(env, { macOnline, findRoom, catalogRef: {get current() {return env.catalog;}},
      phoneHost: id => id === 'vps' ? host : null, sessionHost: () => 'vps', refreshChats,
      setWorkFlags() {}, saveSession: () => assert.fail('Unexpected Mac session write'),
    });
    refreshChats('vps');
    p.render();
    const view = p.render();
    const patchStart = source.indexOf('  async function savePanePatch');
    const patchCode = transform(source.slice(patchStart, source.indexOf('  function patchPane', patchStart)), {transforms:['typescript']}).code;
    const patch = new Function('env', `with(env){${patchCode};return savePanePatch}`)(env);
    return { pane: view.panes[0], sections: view.sections, edit: fields => patch(view.panes[0], fields) };
  }
  return reload;
}

test('offline pin and unread survive refresh after the Mac discovers a VPS thread', async () => {
  // Each action must work before the phone has any local flag for this thread.
  for (const flag of ['pinned', 'unread']) {
    const reload = vpsThreadFixture([pane]);
    await reload().edit({[flag]: true});
    assert.equal(reload().pane[flag], true);
    await reload().edit({[flag]: undefined});
    assert.equal(reload().pane[flag], undefined);
  }
});

test('VPS thread actions survive a catalog reload and an empty Mac layout', async () => {
  const reload = vpsThreadFixture();
  await reload().edit({title:'Renamed'});
  assert.equal(reload().pane.title, 'Renamed');
  await reload(true).edit({pinned:true});
  await reload().edit({unread:true});
  assert.equal(reload().sections.pinned[0].unread, true);
  await reload().edit({archived:true, pinned:false});
  assert.equal(reload().sections.archived[0].title, 'Renamed');
  await reload().edit({archived:false});
  await reload().edit({unread:undefined});
  const restored = reload();
  assert.equal(restored.sections.projects[0].panes[0].id, 'thread');
  assert.equal(restored.sections.pinned.length, 0);
  assert.equal(restored.pane.unread, undefined);
});

test('phone project, pinned and archive lists hide Trash while preserving the saved pane', () => {
  const p = phone();
  p.env.session.panes = [{ ...pane, pinned: true }];
  p.env.catalog = listed([{ trashedAt: 10 }], 1);
  const view = p.render();
  assert.equal(view.panes.length, 0);
  assert.equal(view.sections.pinned.length, 0);
  assert.equal(view.sections.archived.length, 0);
  assert.equal(p.env.session.panes.length, 1);
  assert.equal(p.env.session.panes[0].closed, true);
});

test('phone reconciles archive and restore revisions without reopening the thread', () => {
  const p = phone(); p.render();
  p.env.catalog = listed([{ archived: true, titleExplicit: true }], 1);
  p.render();
  assert.equal(p.env.session.panes[0].archived, true);
  assert.equal(p.env.session.panes[0].title, 'Host title');
  assert.equal(p.render().sections.archived.length, 1);
  p.env.catalog = listed([{ archived: false, archiveExplicit: true, metadataRevision: 2 }], 2);
  p.render();
  assert.equal(p.env.session.panes[0].archived, undefined);
  assert.equal(p.env.session.panes[0].closed, true);
});

test('phone removes a deleted pane only after two complete online host lists', () => {
  const p = phone(); p.render();
  p.env.catalog = listed([], 1); p.render();
  assert.equal(p.env.session.panes.length, 1, 'unknown absence is not deletion');
  p.env.catalog = listed([{}], 2); p.render();
  p.env.catalog = listed([], 3); p.render();
  assert.equal(p.env.session.panes.length, 0);
});

test('offline hosts and older revisions preserve saved phone metadata', () => {
  const p = phone(); p.render();
  p.env.catalog = listed([{ archived: true, metadataRevision: 3 }], 1); p.render();
  p.env.catalog = listed([{ archived: false, metadataRevision: 2 }], 2); p.render();
  assert.equal(p.env.session.panes[0].archived, true);
  p.env.links = [{ id: 'local', status: 'offline' }]; p.env.onlineKey = '';
  p.env.catalog = listed([], 3); p.render();
  assert.equal(p.env.session.panes.length, 1);
});

test('archived, trashed and moved chats cannot be opened or swiped to through stand-in panes', () => {
  const start = source.indexOf('  const chatPlaces =');
  const end = source.indexOf('  const sessionHost =', start);
  const code = transform(source.slice(start, end), { transforms: ['typescript'] }).code;
  const chatView = listed([{ id: 'live' }, { id: 'trash', trashedAt: 10 }, { id: 'archive', archived: true }, { id: 'moved', movedTo: { host: 'other', room: 'new' } }], 1);
  const env = { chatView, useMemo: fn => fn(), chatSpace: id => `chat:${id}`, workSpace: (id, path) => `${id}:${path}`, folderName: path => path };
  const places = new Function('env', `with(env){${code};return chatPlaces}`)(env);
  assert.deepEqual(places.panes.map(pane => pane.id), ['live']);
});

test('Trash and archived chats leave the phone open-thread set', () => {
  const start = source.indexOf('    const alive = (key: OpenKey)');
  const end = source.indexOf('    // eslint-disable-next-line', start);
  const code = transform(source.slice(start, end), { transforms: ['typescript'] }).code;
  const keys = ['live', 'trash', 'archive'].map(id => JSON.stringify(['local', id]));
  let open = keys;
  const env = {
    openKeyParts, pruneOpenThreads, findRoom, panes: [], session: {}, sessionHost: () => 'local',
    chatView: listed([{ id: 'live' }, { id: 'trash', trashedAt: 10 }, { id: 'archive', archived: true }], 1),
    setOpenThreads: change => { open = change(open); },
  };
  new Function('env', `with(env){${code}}`)(env);
  assert.deepEqual(open, [keys[0]]);
});

test('a remote message only moves its own Work row in Recents when room IDs match', () => {
  const { env, render } = phone();
  env.links.push({ id: 'vps', status: 'online' });
  env.session.workspaces = [...workspaces, { id: 'away', hostId: 'vps', name: 'Remote', path: '/repo' }];
  env.session.panes = [{ ...pane, activeAt: 5 }, { ...pane, workspaceId: 'away', activeAt: 6 }];
  const marker = 'host.backend.onRoomEvent((id, event) => {';
  const begin = source.indexOf(marker);
  const finish = source.indexOf('        setBusy(', begin);
  assert.ok(begin >= 0 && finish > begin);
  const receive = new Function('host', 'id', 'event', 'queueKey', 'setSeen', source.slice(begin + marker.length, finish));
  receive({ machine: { id: 'vps' } }, pane.id, { type: 'message_added' }, machineThreadKey, change => { env.seen = change(env.seen); });
  const rows = render().panes;
  assert.equal(rows.find(row => row.workspaceId === 'w').activeAt, 5);
  assert.ok(rows.find(row => row.workspaceId === 'away').activeAt > 6);
});

test('same-id threads on two machines never clear each other’s unread mark', async () => {
  const storage = new Map();
  const macProject = { id: 'ws-mac', hostId: 'local', name: 'Mac repo', path: '/mac/repo' };
  const vpsProject = { id: 'ws-vps', hostId: 'vps', name: 'VPS repo', path: '/srv/repo' };
  const macPane = { id: 'shared', workspaceId: 'ws-mac', kind: 'chat', title: 'Mac', unread: true };
  const vpsPane = { id: 'shared', workspaceId: 'ws-vps', hostId: 'vps', kind: 'chat', title: 'VPS', unread: true };
  const p = phone(storage);
  const env = p.env;
  env.session = {
    version: 1, workspaces: [macProject, vpsProject], panes: [macPane, vpsPane], profiles: [],
    macPaneIds: ['shared'], macPaneKeys: [machineThreadKey('local', 'shared')],
    activeWorkspace: null, focusedPane: null, section: 'threads',
  };
  env.links = [{ id: 'local', status: 'online' }, { id: 'vps', status: 'online' }];
  const catalog = withListedRooms(emptyCatalog(), 'vps', 'Server', parseChatList('vps', { rooms: [{ id: 'shared', kind: 'work', cwd: '/srv/repo', title: 'VPS', metadataRevision: 1 }] }), 1);
  const flagWrites = [];
  Object.assign(env, {
    macOnline: true, findRoom, catalogRef: { get current() { return catalog; } },
    phoneHost: id => id === 'vps' ? { machine: { kind: 'server' } } : null,
    sessionHost: item => item.hostId ?? (item.workspaceId === 'ws-vps' ? 'vps' : 'local'),
    refreshChats: async () => [],
    setWorkFlags: next => { flagWrites.push(next); },
    saveSession: async update => { env.session = update(env.session); },
  });
  const patchStart = source.indexOf('  async function savePanePatch');
  const patchCode = transform(source.slice(patchStart, source.indexOf('  function patchPane', patchStart)), { transforms: ['typescript'] }).code;
  const savePanePatch = new Function('env', `with(env){${patchCode};return savePanePatch}`)(env);

  // Clearing unread on VPS must write VPS workFlags, never fall through to Mac's saved pane.
  await savePanePatch(vpsPane, { unread: undefined });
  assert.equal(env.session.panes.find(item => item.workspaceId === 'ws-mac').unread, true);
  assert.equal(flagWrites.at(-1)[machineThreadKey('vps', 'shared')].unread, false);

  // If only VPS's pane is in current.panes, clearing unread on a Mac pane must refuse instead of touching VPS.
  env.session = { ...env.session, panes: [vpsPane] };
  await assert.rejects(() => savePanePatch(macPane, { unread: undefined }), /no longer in the saved thread list/);
  assert.equal(env.session.panes[0].unread, true);
});
