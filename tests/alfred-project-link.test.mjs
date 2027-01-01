import assert from 'node:assert/strict';
import test from 'node:test';
import { EventEmitter } from 'node:events';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { installProjectService } from '../desktop/projectDesktop.mjs';
import { installMachineService } from '../desktop/machineDesktop.mjs';
import { unsavedFile } from '../desktop/quit.mjs';
import { runInNewContext } from 'node:vm';
import { candidates, checkBinding, createPreparation } from '../desktop/projectBinding.mjs';
import { createProjectBridge, taskStatus } from '../desktop/projectBridge.mjs';
import { projectSources, projectResponse, projectLinkLabel } from '../src/alfred/projectLinks.ts';
import { createHostLinks } from '../desktop/hostLinks.mjs';
import { verifiedLink, checkWelcome } from '../desktop/hostIdentity.mjs';

const grantId = '78bb4876-82f8-4040-8504-ac9b43ae38fc';
const capability = 'alfred_remote_projects_v1';
const ref = { ownerId:'owner', routeId:'vps', assistantId:'asst-1' };
const route = { id:'vps', name:'Server', daemonHostId:'owner', transport:'paired', hostEndpointId:'paired-server', tier:'full' };
function fixture(t) {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'deck-project-link-')));
  t.after(() => fs.rmSync(dir, { recursive:true, force:true }));
  const cwd = path.join(dir, 'project');
  fs.mkdirSync(cwd);
  const work = { id:'w', path:cwd, name:'Work' };
  const worker = { id:'primary', display_name:'Maya', access:'ask' };
  const pane = { id:'r', workspaceId:'w', kind:'chat', title:'Saved thread' };
  const owner = { workspaceId:'w', hostId:'local', conversationId:'m', cwd };
  const monitor = { ...owner, revision:7, decisions:['Retain the first quote'] };
  const snapshot = { workspaceId:'w', project:{ hostId:'pc', workspaceId:'w', cwd }, tasks:[], executions:[],
    routingThreads:[{ id:'r', title:pane.title, workers:[worker] }] };
  const local = { hostId:'pc', async call(cmd) {
    if (cmd === 'session_load') return { workspaces:[work], panes:[pane] };
    if (cmd === 'monitor_list') return [monitor];
    if (cmd === 'assistant_tasks_list') return snapshot;
    throw new Error(cmd);
  } };
  return { dir, cwd, work, owner, worker, monitor, pane, snapshot, local };
}
const job = () => ({ id:'job:' + grantId + ':e', grantId, revision:1, messageId:'m1', eventId:'e', mode:'readOnly',
  request:'Read it\nAttached image: /tmp/quote.png', snapshot:{state:'waiting'},
  context:[{ role:'assistant', messageId:'m2', text:'Ask first\nAttached file: C:\\Users\\Test\\note.txt' }] });

test('project and profile identity fail closed when the same name, folder, worker or assignment is reused', async t => {
  const f = fixture(t);
  const [{ binding }] = await candidates(f.local);
  const link = { ...ref, binding, grantId, useNotes:true };
  const proposal = createPreparation(link, job(), f.monitor);
  assert.equal(proposal.owner.conversationId, 'm');
  assert.equal(proposal.mode, 'read_only');
  const limit = 'Attached image: x\n';
  const atLimit = { ...job(), request:limit + 'x'.repeat(16000 - limit.length), context:[] };
  assert.ok(Buffer.byteLength(createPreparation(link, atLimit, f.monitor).brief) <= 16000);
  assert.doesNotMatch(JSON.stringify([proposal.originalRequest, proposal.context]), /\/tmp\/quote|C:|Attached image:/);
  assert.deepEqual(proposal.context.filter(v => v.source === 'ownerAttachmentReference').map(v => v.name).sort(), ['note.txt','quote.png']);
  assert.deepEqual(proposal.context.filter(v => v.source === 'localProject').map(v => v.text), f.monitor.decisions);
  assert.throws(() => createPreparation(link, { ...job(), mode:'isolated' }, f.monitor));
  await assert.rejects(checkBinding({ ...f.local, hostId:'other' }, binding));
  for (const [item, key, value] of [[f.pane,'archived',true],[f.worker,'access','full'],[f.monitor,'conversationId','other'],[f.work,'hidden',true]]) {
    const before = item[key]; item[key] = value;
    await assert.rejects(checkBinding(f.local, binding));
    item[key] = before;
    await checkBinding(f.local, binding);
  }
  fs.renameSync(f.cwd, f.cwd + '-old'); fs.mkdirSync(f.cwd);
  await assert.rejects(checkBinding(f.local, binding));
});

test('a project link has a matching short label on its computer and phone even when worker names repeat', () => {
  const first = projectLinkLabel('Mac', grantId);
  assert.equal(first, 'Mac · Link 78BB4876');
  assert.notEqual(first, projectLinkLabel('Mac', '12344567-82f8-4040-8504-ac9b43ae38fc'));
  assert.notEqual(first, projectLinkLabel('PC', grantId));
});

test('phone choices include only completed human turns in the current conversation', () => {
  const message = { id:'m', eventId:'e', role:'human', kind:'chat', text:'Read the report', at:30 };
  const data = { messages:[message, { ...message, text:'a changed request' }, { ...message, at:5 }, { ...message, legacy:{} }, { ...message, role:'assistant' }],
    events:[{ id:'e', state:'done', source:{kind:'human', text:message.text} }], conversationFrom:20 };
  assert.deepEqual(projectSources(data).requests,[message]);
  data.events[0].state = 'processing';
  assert.deepEqual(projectSources(data).requests,[]);
  assert.equal(projectResponse({state:'review'}).kind,'requestChanges');
  assert.equal(projectResponse({state:'question'}).kind,'answer');
  assert.equal(projectResponse({state:'running',threadId:'thread',runId:'run'}).kind,'followUp');
  assert.equal(projectResponse({state:'running',threadId:'thread'}),undefined);
  assert.equal(projectResponse({state:'paused',threadId:'thread',runId:'run'}),undefined);
  assert.equal(projectResponse({state:'done'}),undefined);
});

async function pendingAnswer(t) {
  const f = fixture(t);
  const [{ binding }] = await candidates(f.local);
  const item = job();
  const row = { ...ref, grantId, binding };
  const input = createPreparation(row, item, f.monitor);
  row.receipt = { source: Object.fromEntries(Object.entries(item).filter(([key])=>!['revision','snapshot'].includes(key))), input, taskId:'task', threadId:'execution' };
  const task = { id:'task', revision:4, workspaceId:'w', owner:f.owner, mode:input.mode, destination:input.destination,
    status:'needs_you', executionThreadId:'execution', originalRequest:input.originalRequest, attempts:[{ runId:'run' }],
    resultData:{ pendingQuestions:[{ request:'ask', questions:[{ question:'Which file?', options:[] }] }] } };
  f.snapshot.tasks = [task];
  f.snapshot.executions = [{ taskId:'task', workspaceId:'w', mode:input.mode, threadId:'execution' }];
  item.snapshot = taskStatus(task, binding);
  item.pending = { id:'p', control:{kind:'answer', text:'The summary'} };
  return { f, row, item, task };
}

test('pending answers are reviewed against the same task, run, revision and question before one protected write', async t => {
  let { f, row, item, task } = await pendingAnswer(t);
  let mode = 'changed', writes = 0, authorized = 0;
  const sessions = { ...f.local, async call(cmd, args, prepare, guard) {
    if (cmd !== 'room_answer') return f.local.call(cmd,args);
    assert.deepEqual(args,{ id:'execution', request:'ask', answers:[['The summary']] });
    await prepare({cmd,args}); guard(); ++writes; throw new Error('dropped response');
  } };
  const bridge = createProjectBridge({ local:async()=>sessions, connected:()=>true, read:()=>row, save:updated=>{ row=updated; },
    remote:async (_, request) => {
      if (request.kind === 'poll') return { kind:'work', job:structuredClone(item) };
      assert.equal(request.kind,'report');
      item.snapshot=request.snapshot;
      if (request.resolvedControl) { assert.equal(request.resolvedControl,'p'); delete item.pending; }
      item.revision++; return {kind:'accepted'};
    },
    authorize:async frame=>{ ++authorized; return frame; },
    confirm:async()=>{ if (mode === 'changed') task.attempts[0].runId='new'; return 'accept'; },
  });
  assert.equal((await bridge.sync(row)).review,'Send answer');
  await assert.rejects(bridge.sync(row,true), /changed/);
  assert.equal(authorized,0);
  task.attempts[0].runId='run'; mode='current';
  await assert.rejects(bridge.sync(row,true), /dropped/);
  for(let i=0; i<4; ++i) await bridge.sync(row,true);
  assert.equal(item.snapshot.state,'uncertain');
  assert.equal(writes,1); assert.equal(authorized,1);
  task.status='running'; task.revision++;
  await bridge.sync(row,true);
  assert.equal(item.snapshot.state,'running'); assert.equal(writes,1);
});

async function steering(t, mode) {
  const { f, item, task, row } = await pendingAnswer(t);
  const steps = [], approvals = [];
  if (mode === 'complex') task.resultData.pendingQuestions[0].questions[0].multi_select = true;
  else if (mode !== 'answer') { task.status = 'running'; task.resultData = {}; }
  item.snapshot = taskStatus(task, row.binding);
  if (mode !== 'answer') item.pending = {id:'follow', control:{kind:'followUp', text:'Check the amended quote.'}};
  let saved = row, connected = true;
  const home = { ...f.local, async call(cmd, args, prepare, guard) {
    if (cmd !== 'assistant_task_action' && cmd !== 'room_answer') return f.local.call(cmd, args);
    await prepare({cmd,args}); guard();
    if (cmd === 'room_answer') {
      steps.push('answer');
      task.status = 'running'; task.resultData = {}; task.revision++;
      return;
    }
    assert.equal(args.revision,task.revision);
    steps.push(args.action);
    if (mode === 'old') throw Object.assign(new Error('unsupported'),{refused:true});
    task.revision++;
    if (args.action === 'steer') {
      assert.equal(args.text,undefined);
      task.status = 'interrupted';
      task.attempts[0].finishedAtMs = 100;
      if (mode === 'lost') throw new Error('lost stop acknowledgment');
    } else if (args.action === 'continue') {
      assert.equal(args.text,'Check the amended quote.');
      task.status = 'running';
      task.attempts.push({runId:'next'});
    } else {
      assert.equal(args.action,'cancel');
      task.status = 'cancelled';
    }
    return structuredClone(task);
  } };
  const bridge = createProjectBridge({
    read: () => saved, save: next => { saved = next; }, local: async () => home, connected: () => connected,
    authorize: async frame => frame, confirm: async ({action}) => { approvals.push(action.label); return 'accept'; },
    remote: async (_, request) => {
      if (request.kind === 'poll') return {kind:'work',job:structuredClone(item)};
      assert.equal(request.kind,'report');
      if (item.pending) { assert.equal(request.resolvedControl,item.pending.id); delete item.pending; }
      item.snapshot = request.snapshot; item.revision++;
      return {kind:'accepted'};
    },
  });
  return { steps, approvals, item, task, online: value => { connected = value; },
    restore: () => { saved = structuredClone(saved); }, sync: review => bridge.sync(saved,review) };
}

test('a running project needs a reviewed stop, its exact receipt and a new local approval before sending a follow-up', async t => {
  const f = await steering(t);
  assert.equal((await f.sync()).review,'Stop current turn');
  await f.sync(true);
  f.restore();
  assert.equal((await f.sync()).review,'Send follow-up');
  f.online(false);
  await assert.rejects(f.sync(true), /changed/);
  assert.deepEqual(f.steps,['steer']);
  f.online(true);
  await f.sync(true);
  await f.sync();
  assert.deepEqual(f.approvals,['Stop current turn','Send follow-up']);
  assert.deepEqual(f.steps,['steer','continue']);
  assert.equal(f.item.snapshot.runId,'next');
  assert.equal(f.item.pending,undefined);
});

test('unsupported, changed, unconfirmed and complex worker waits release the pending response without replaying it', async t => {
  for (const mode of ['old','changed','lost','complex']) {
    const f = await steering(t,mode);
    if (mode === 'lost') await assert.rejects(f.sync(true), /lost stop/);
    else await f.sync(true);
    if (mode === 'changed') f.task.revision++;
    f.restore();
    for (let i=0;i<3;i++) await f.sync(true);
    assert.equal(f.item.pending,undefined);
    assert.deepEqual(f.steps,mode === 'complex' ? [] : ['steer']);
    assert.ok(f.item.snapshot.summary);
  }
});

test('a cancel supersedes the pending reply only on the original worker attempt and still needs approval', async t => {
  for (const mode of ['stopped','lost','answer','replacement','done']) {
    const f = await steering(t,mode);
    if (mode === 'lost') await assert.rejects(f.sync(true), /lost stop/);
    else await f.sync(true);
    if (mode === 'replacement') { f.task.attempts.push({runId:'other'}); f.task.status = 'running'; f.task.revision++; }
    if (mode === 'done') { f.task.status = 'done'; f.task.revision++; }
    f.item.pending = {id:'cancel',control:{kind:'cancel'}};
    f.item.revision++;
    f.restore();
    const initial = mode === 'answer' ? 'answer' : 'steer';
    const eligible = !['replacement','done'].includes(mode);
    assert.equal((await f.sync()).review,eligible ? 'Cancel this job' : undefined,mode);
    assert.deepEqual(f.steps,[initial]);
    await f.sync(true);
    await f.sync();
    assert.deepEqual(f.steps,eligible ? [initial,'cancel'] : [initial]);
    assert.equal(f.item.snapshot.state,eligible ? 'cancelled' : f.task.status);
    assert.equal(f.item.pending,undefined);
  }
});

test('only the current full paired route forwards a project request, never the background service command', async () => {
  let hello;
  const sent = [];
  const pool = createHostLinks({ emit(){}, open:(_, handlers) => verifiedLink({ remote:route, handlers,
    accept:ok=>checkWelcome('owner',ok), open:async callbacks=>{
      hello = tier=>callbacks.onLine(JSON.stringify({id:1,ok:{host_id:'owner',protocol:1,capabilities:[capability],access:{tier}}}));
      return { close(){}, send(line){ if (JSON.parse(line).cmd !== 'hello') sent.push(line); } };
    } }) });
  const send=(gen, host=route, cmd='personal_project_request')=>pool.sendPairedAlfred(1,'vps',gen,{id:3,cmd,args:{expectedHostId:'owner'}},host);
  const start=async tier=>{ const gen=await pool.connect(1,'vps'); pool.send(1,'vps',gen,JSON.stringify({id:1,cmd:'hello'})); hello(tier);return gen; };
  const old = await start('chat'); assert.equal(send(old),false);
  const gen = await start('full');
  assert.equal(send(gen,route,'personal_project_bridge'),false);
  assert.equal(send(old),false); assert.equal(send(gen,{...route,hostEndpointId:'replacement'}),false);
  assert.equal(send(gen),true); assert.equal(sent.length,1);
  pool.removeHost('vps'); assert.equal(send(gen),false);
});
function projectDesktop(t, f, { seed, poll, confirm, menu, platform = 'win32' } = {}) {
  const app = Object.assign(new EventEmitter(), { getPath:()=>f.dir, hasSingleInstanceLock:()=>true });
  const powerMonitor = Object.assign(new EventEmitter(), { getSystemIdleState:()=> 'active' });
  const safeStorage = {
    isEncryptionAvailable:()=>true,
    encryptString:value=>Buffer.from(Buffer.from(value).toString('base64')),
    decryptString:data=>Buffer.from(String(data),'base64').toString(),
  };
  const calls = new Map(), rpc = [], sockets = new Set();
  if (seed) fs.writeFileSync(path.join(f.dir,'alfred-projects.v1'),safeStorage.encryptString(JSON.stringify([seed])));
  const state = { response: 0, host: route, authorized: 0 };
  function wire(paired) {
    return async handlers => {
      const connection = {
        close:() => { sockets.delete(connection); },
        send: async line => {
          const {id,cmd,args} = JSON.parse(line);
          if (paired && cmd !== 'hello') rpc.push({cmd,args});
          const ok = cmd === 'hello' ? {protocol:1, host_id: paired?'owner':'pc', access:{tier:'full'}, capabilities:[capability]}
            : !paired ? await f.local.call(cmd, args)
            : cmd === 'personal_list' ? [{ hostId:'owner',id:'asst-1',name:'Alfred' }]
            : poll && args.request.kind === 'poll' ? await poll()
            : { kind: ({register:'accepted',poll:'idle',revoke:'revoked'})[args.request.kind] };
          handlers.onLine(JSON.stringify({id,ok}));
        },
      };
      sockets.add(connection);
      return connection;
    };
  }
  const folders = menu?.({ app, safeStorage, powerMonitor });
  const service = installProjectService({ app, safeStorage, powerMonitor, platform, route:()=>state.host,
    projectMenu: folders?.projectMenu,
    authorize: frame => { state.authorized++; return frame; },
    dialog:{showMessageBox:async (_win, details)=>{assert.equal(details.defaultId,0); return confirm ? confirm(details) : {response:state.response};}},
    handle:(name,run)=>calls.set(name,run), openLocal:wire(false), openPaired:(_,handlers)=>wire(true)(handlers) });
  t.after(service.shutdown);
  const win = {isDestroyed:()=>false,isFocused:()=>true};
  const invoke=(action,...args)=>calls.get('projects:'+action)({win},ref,...args);
  return { state, invoke, service, rpc, sockets, powerMonitor, folders };
}

async function projectTray(t, { platform = 'win32', broken, locked = false, seed } = {}) {
  const tray = { created: 0, idle: 0, warnings: [], quit: 0, opened: 0 };
  const desktop = projectDesktop(t, fixture(t), { seed, platform, menu({ app, safeStorage, powerMonitor }) {
    tray.app = app;
    if (locked) powerMonitor.getSystemIdleState = () => 'locked';
    app.quit = () => tray.quit++;
    if (broken === 'boot') fs.writeFileSync(path.join(app.getPath('userData'), 'alfred-folder.v2'), 'saved');
    app.getFileIcon = async () => ({ resize: () => ({ isEmpty: () => broken === 'icon' || broken === 'boot' }) });
    const service = installMachineService({
      platform, app, powerMonitor, safeStorage,
      Tray: class {
        constructor() { if (broken === 'tray') throw new Error('Unavailable'); tray.created++; }
        setContextMenu(entries) { if (broken === 'menu') throw new Error('Unavailable'); tray.entries = entries; }
        setToolTip(text) { tray.label = text; }
        destroy() { tray.entries = undefined; }
      },
      Menu: { buildFromTemplate: entries => entries },
      dialog: { showErrorBox: (_, text) => tray.warnings.push(text) },
      handle() {}, onIdle: () => tray.idle++, showWindow: () => tray.opened++,
    });
    t.after(() => service.shutdown());
    return service;
  } });
  await desktop.folders.boot();
  const close = fs.readFileSync(new URL('../desktop/main.mjs', import.meta.url), 'utf8')
    .match(/win\.on\('close', \(event\) => \{[\s\S]*?\n  \}\);/)[0];
  const win = new EventEmitter();
  let asked = 0;
  runInNewContext(close, {
    win, entry:{}, folders:desktop.folders, unsavedEdits:new Map(), unsavedFile, openWindow:() => true, gate:{confirmed:false},
    windows:new Set([win]), askToQuit() { asked++; return true; },
  });
  return { ...desktop, tray, closeWindow() {
    win.emit('close', { preventDefault(){} });
    if (!asked) tray.app.emit('window-all-closed');
    return asked;
  } };
}

test('project-only tray restores on either desktop and holds sync until the last local link is removed', async t => {
  const seed = { ...ref, grantId, hostEndpointId:route.hostEndpointId, registered:true, computerId:'pc' };
  for (const platform of ['win32', 'darwin']) {
    const { folders, tray, closeWindow, state, invoke, powerMonitor } = await projectTray(t, { seed, platform });
    assert.equal(folders.background(), true);
    assert.equal(closeWindow(), 0);
    assert.equal(tray.app.listenerCount('window-all-closed'), 1);
    assert.match(tray.label, /1 project linked/);
    assert.ok(!tray.entries.some(item => /folder|TextEdit/.test(item.label)));
    powerMonitor.emit('lock-screen');
    assert.match(tray.label, /paused.*locked/i);
    powerMonitor.emit('suspend');
    assert.match(tray.label, /asleep/);
    powerMonitor.emit('resume');
    assert.match(tray.label, /locked/);
    powerMonitor.emit('unlock-screen');
    assert.doesNotMatch(tray.label, /paused/);
    assert.equal(tray.created, 1);
    tray.entries.find(item => item.label === 'Open Apex Deck').click();
    tray.entries.find(item => item.label === 'Quit Apex Deck').click();
    assert.equal(tray.opened, 1);
    assert.equal(tray.quit, 1);
    state.host = undefined;
    await invoke('remove', grantId);
    assert.equal(invoke('status')[0].state, 'removing');
    assert.equal(folders.background(), false);
    assert.equal(tray.idle, 1);
    assert.equal(tray.entries, undefined);
    for (const event of ['window-all-closed','activate','second-instance']) assert.equal(tray.app.listenerCount(event), 0);
  }
});

test('a failed folder startup does not promise project sync after the icon becomes available', async t => {
  const { folders, tray } = await projectTray(t, { broken: 'boot' });
  tray.app.getFileIcon = async () => ({ resize: () => ({ isEmpty: () => false }) });
  assert.equal(await folders.projectMenu.prepare(), false);
  assert.equal(folders.background(), false);
});

test('a new project only keeps Deck alive after consent and with a visible system menu', async t => {
  for (const broken of [false, 'tray', 'menu', 'icon']) {
    const { folders, tray, closeWindow, state, invoke, service } = await projectTray(t, { broken });
    const [choice] = await invoke('choices');
    assert.equal(await invoke('link', choice), false);
    assert.equal(folders.background(), false);
    assert.equal(tray.created, 0);
    state.response = 1;
    assert.equal(await invoke('link', choice), true);
    assert.equal(tray.idle, 0);
    assert.equal(folders.background(), !broken);
    assert.equal(closeWindow(), broken ? 1 : 0);
    assert.equal(tray.app.listenerCount('window-all-closed'), broken ? 0 : 1);
    if (broken) assert.match(tray.warnings.join(' '), /Keep Deck open/);
    service.shutdown();
    assert.equal(folders.background(), false);
    assert.equal(tray.entries, undefined);
  }
});

test('a locked startup waits to inspect links until unlock and a pending removal never creates a menu', async t => {
  const seed = { ...ref, grantId, hostEndpointId:route.hostEndpointId, registered:true, computerId:'pc' };
  const { folders, powerMonitor, tray } = await projectTray(t, { seed, locked:true });
  assert.equal(folders.background(), false);
  powerMonitor.getSystemIdleState = () => 'active';
  powerMonitor.emit('unlock-screen');
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(tray.warnings, []);
  assert.equal(folders.background(), true);
  const removing = await projectTray(t, { seed: { ...seed, revoking:true } });
  assert.equal(removing.folders.background(), false);
  assert.equal(removing.tray.created, 0);
});

test('the Mac can confirm the exact read-only report without ever applying it or approving a changed attempt', async t => {
  const { f, row, item, task } = await pendingAnswer(t);
  delete item.pending;
  const text = 'Report '.repeat(650) + 'Only the local reviewer sees this end.';
  Object.assign(task,{status:'ready_for_review',result:text,resultData:{},attempts:[{runId:'run',finishedAtMs:10,reviewRevision:task.revision,result:text}]});
  item.snapshot = taskStatus(task,row.binding);
  assert.ok(!item.snapshot.summary.includes('this end'));
  const current = {jobId:item.id,revision:item.revision,pending:false};
  const original = f.local.call, sent = [];
  f.local.call = async (cmd,args) => {
    if (cmd !== 'assistant_task_action') return original(cmd,args);
    sent.push(args);
    return task;
  };
  let prompts = 0;
  let decide = () => 0;
  const { invoke, state } = projectDesktop(t, f, {
    seed:{...row,project:f.work.name,worker:f.worker.display_name,assistant:'Alfred',hostEndpointId:route.hostEndpointId,registered:true,computerId:'pc'},
    poll:()=>({kind:'work',job:item}),
    confirm: details => {
      prompts++;
      assert.deepEqual(details.buttons,['Go back','Mark reviewed']);
      assert.ok(details.detail.includes(item.snapshot.summary));
      assert.match(details.detail,/preview.*full report/i);
      assert.equal(details.detail.includes('this end'),false);
      return {response:decide()};
    },
  });
  for (const patch of [
    { result: undefined }, { result: 'different' }, { resultData: { pendingQuestions: [{}] } },
    { resultData: { pendingApprovals: [{}] } }, { attempts: [{ ...task.attempts[0], reviewRevision: task.revision - 1 }] },
    { attempts: [{ ...task.attempts[0], finishedAtMs:null }] }
  ]) {
    const status = taskStatus({ ...task, ...patch }, row.binding);
    assert.equal(status.state,'review');
    assert.equal(status.summary,undefined);
  }
  task.attempts[0].reviewRevision--;
  await assert.rejects(invoke('review',grantId,current),/changed/);
  task.attempts[0].reviewRevision++;
  task.resultData.pendingApprovals = [{}];
  await assert.rejects(invoke('review',grantId,current),/changed/);
  delete task.resultData.pendingApprovals;
  assert.equal(prompts,0);
  await invoke('review',grantId,current);
  assert.equal(prompts,1);
  assert.equal(state.authorized,0);
  decide = () => { task.attempts[0].runId='next'; return 1; };
  await assert.rejects(invoke('review',grantId,current),/changed/);
  task.attempts[0].runId='run';
  decide = () => {
    task.result += ' Changed.';
    task.attempts[0].result = task.result;
    return 1;
  };
  await assert.rejects(invoke('review',grantId,current),/changed/);
  assert.equal(state.authorized,0);
  task.result = text;
  task.attempts[0].result = text;
  decide = () => 1;
  await invoke('review',grantId,current);
  assert.equal(state.authorized,1);
  assert.deepEqual(sent,[{taskId:task.id,owner:task.owner,revision:task.revision,action:'review'}]);
});

test('a typed Mac review cannot open a replacement proposal even on the same project', async t => {
  const { f, row, item } = await pendingAnswer(t);
  const { invoke, state } = projectDesktop(t, f, {
    seed: { ...row, hostEndpointId:route.hostEndpointId, registered:true, computerId:'pc' },
    poll: () => ({ kind:'work', job:item }),
    confirm: () => assert.fail('a different request must never reach confirmation'),
  });
  const current = {jobId:item.id,revision:item.revision,pending:true};
  for (const change of [{jobId:'other'}, {revision:item.revision+1}, {pending:false}])
    await assert.rejects(invoke('review', grantId, {...current, ...change}), /changed/);
  assert.equal(state.authorized, 0);
});

test('removing a project revokes it before a pending approval returns and ignores the late decision', async t => {
  const { f, row, item } = await pendingAnswer(t);
  const entered = Promise.withResolvers(), choice = Promise.withResolvers();
  const { invoke, rpc, sockets, state } = projectDesktop(t, f, {
    seed: { ...row, hostEndpointId:route.hostEndpointId, registered:true, computerId:'pc' },
    poll: () => ({ kind:'work', job:item }),
    confirm: () => { entered.resolve(); return choice.promise; },
  });
  const review = invoke('review',grantId,{jobId:item.id,revision:item.revision,pending:true});
  await Promise.race([entered.promise, review.then(() => assert.fail('missing approval'))]);
  try {
    await invoke('remove',grantId);
    assert.equal(rpc.filter(r => r.args.request?.kind === 'revoke').length,1);
    assert.deepEqual(invoke('status'),[]);
    assert.equal(sockets.size,0);
  } finally {
    choice.resolve({response:1});
    await assert.rejects(review);
  }
  assert.equal(state.authorized,0);
  assert.deepEqual(invoke('status'),[]);
});

test('removing a project during a pending poll closes the old socket and rejects its late work', async t => {
  const f = fixture(t);
  const entered = Promise.withResolvers(), reply = Promise.withResolvers();
  const { invoke, rpc, sockets } = projectDesktop(t, f, {
    seed: { ...ref, grantId, hostEndpointId:route.hostEndpointId, registered:true, computerId:'pc' },
    poll: () => { entered.resolve(); return reply.promise; },
  });
  await entered.promise;
  await invoke('remove', grantId);
  assert.equal(sockets.size,0);
  assert.deepEqual(rpc.map(r => r.args.request.kind), ['poll','revoke']);
  reply.resolve({ kind:'work', job:job() });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(invoke('status'),[]);
  assert.equal(sockets.size,0);
});

test('re-pairing the same host cannot revive an open project link prompt', async t => {
  const entered = Promise.withResolvers(), choice = Promise.withResolvers();
  const { invoke, service, state, rpc, sockets } = projectDesktop(t, fixture(t), {
    confirm: () => { entered.resolve(); return choice.promise; },
  });
  const [project] = await invoke('choices');
  const linking = invoke('link',project);
  await Promise.race([entered.promise, linking.then(() => assert.fail('missing confirmation'))]);
  service.prepareRemoval(ref.routeId).commit();
  state.host = {...route};
  assert.equal(sockets.size,0);
  choice.resolve({response:1});
  await assert.rejects(linking);
  assert.deepEqual(invoke('status'),[]);
  assert.equal(rpc.some(r => r.cmd === 'personal_project_bridge'),false);
});

test('project consent is local, encrypted and opt-in, lock ends both sockets and offline revocation retires the grant', async t => {
  const f = fixture(t);
  const { state, invoke, sockets, rpc, powerMonitor, service } = projectDesktop(t, f);
  assert.deepEqual(await invoke('status'),[]);
  assert.equal(sockets.size,0);
  const [choice] = await invoke('choices');
  assert.equal(await invoke('link',choice,{isolated:true}),false);
  assert.equal(sockets.size,0);
  assert.equal(rpc.some(r=>r.cmd==='personal_project_bridge'),false);
  state.response=1;
  assert.equal(await invoke('link',choice,{isolated:true}),true);
  const [stored]=await invoke('status');
  assert.throws(() => service.prepareRemoval(ref.routeId), /Remove this host/);
  assert.equal(stored.state,'idle');assert.equal(stored.computer,'PC');
  assert.equal(rpc.filter(r=>r.args.request?.kind==='register').length,1);
  assert.ok(!JSON.stringify(rpc).includes(f.cwd));
  assert.ok(!fs.readFileSync(path.join(f.dir,'alfred-projects.v1'),'utf8').includes(f.cwd));
  powerMonitor.emit('lock-screen');
  assert.equal(sockets.size,0);
  assert.throws(() => invoke('choices'),/unlock/i);
  state.host = { ...route, hostEndpointId:'other' };
  powerMonitor.emit('unlock-screen');
  await invoke('remove',stored.grantId);
  assert.equal((await invoke('status'))[0].state,'removing');
  assert.equal(rpc.some(r=>r.args.request?.kind==='revoke'),false);
  state.host = route;
  await invoke('remove',stored.grantId);
  assert.equal(rpc.filter(r=>r.args.request?.kind==='revoke').length,1);
  assert.deepEqual(await invoke('status'),[]);
  assert.equal(sockets.size,0);
});
