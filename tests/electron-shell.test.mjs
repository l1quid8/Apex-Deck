import test from 'node:test';
import assert from 'node:assert/strict';
import { bridgeConnect, electronBackend, toBase64, fromBase64, daemonTransport } from '../src/electronShell.ts';

test('versioned assistant configuration requires the current advertised capability before transport send', async () => {
  const advertised = new Set();
  const calls = [];
  const transport = daemonTransport({
    call: async (...args) => { calls.push(args); return { saved: true }; },
    on() {},
    hasCapability: capability => advertised.has(capability),
  });
  const args = { assistantId: 'asst-1', expectedRevision: 7, settings: { name: 'Null' } };
  assert.equal(transport.supports('assistant_workspace_v4'), false);
  assert.throws(() => transport.call('personal_workspace_configure', args), /Update.*reconnect/i);
  assert.deepEqual(calls, []);
  advertised.add('assistant_workspace_v4');
  assert.equal(transport.supports('assistant_workspace_v4'), true);
  assert.deepEqual(await transport.call('personal_workspace_configure', args), { saved: true });
  assert.deepEqual(calls, [['personal_workspace_configure', args]]);
  advertised.clear();
  assert.throws(() => transport.call('personal_workspace_configure', args), /Update.*reconnect/i);
  assert.equal(calls.length, 1);
  const legacy = daemonTransport({ call: async () => assert.fail('unsupported configuration must not be sent'), on() {} });
  assert.equal(legacy.supports('assistant_workspace_v4'), false);
  assert.throws(() => legacy.call('personal_workspace_configure', args), /Update.*reconnect/i);
});

test('base64 both ways, for files of any size', () => {
  const bytes = new Uint8Array(300_000).map((_, i) => (i * 7) % 256);
  const text = toBase64(bytes);
  assert.equal(text, Buffer.from(bytes).toString('base64'));
  assert.deepEqual(fromBase64(text), bytes);
  assert.equal(toBase64(new Uint8Array()), '');
});

/** The preload bridge's daemon half, played by the test. */
function fakeBridge() {
  let lineCb, closeCb; let next = 0; const sent = []; const closed = []; const hold = [];
  return {
    sent, closed,
    emitLine: (gen, line) => lineCb("local", gen, line),
    emitClose: (gen, reason) => closeCb("local", gen, reason),
    holdNext: () => new Promise((release) => hold.push(release)),
    daemon: {
      connect: async () => { const gen = ++next; while (hold.length) await hold.shift()(); return gen; },
      send: (_host, gen, line) => sent.push([gen, line]),
      close: (_host, gen) => closed.push(gen),
      onLine: (cb) => { lineCb = cb; return ()=>{}; },
      onClose: (cb) => { closeCb = cb; return ()=>{}; },
    },
  };
}

function desktopWithSetup(connection) {
  const bridge = fakeBridge();
  bridge.daemon.send = (host, gen, line) => {
    const { id, cmd } = JSON.parse(line);
    assert.equal(host, 'local');
    assert.equal(cmd, 'hello');
    bridge.emitLine(gen, JSON.stringify({ id, ok: { host_id: 'local', boot_id: 'b1', protocol: 1, last_seq: 0, resumed: false } }));
  };
  bridge.shell = {};
  bridge.browser = { onShortcut() {} };
  bridge.connection = { current: async () => ({ id: 'local', name: 'Mac', remote: false, owned: true }), ...connection };
  return electronBackend(bridge);
}

test('desktop pairing registers the saved host immediately and a repeated poll cannot restore a removed host', async () => {
  const vps = { id: 'vps', name: 'VPS', remote: true, transport: 'paired', tier: 'read_only' };
  let saved = [];
  let state = { kind: 'verifying' };
  const setup = Object.freeze({ pairStatus: async () => state, pairCancel: async () => {} });
  const { hosts, machines } = await desktopWithSetup({
    setup, list: async () => saved, remove: async id => (saved = saved.filter(host => host.id !== id)),
  });
  assert.equal(hosts.setup.pairCancel, setup.pairCancel);
  assert.deepEqual(await hosts.setup.pairStatus(), state);
  assert.throws(() => machines.connection('vps'), /no such host/);
  saved = [vps];
  state = { kind: 'done', hosts: saved };
  assert.deepEqual(await hosts.setup.pairStatus(), state);
  assert.equal(machines.connection('vps').get().name, vps.name);
  await hosts.remove('vps');
  assert.deepEqual(await hosts.setup.pairStatus(), { kind: 'done', hosts: [] });
  assert.throws(() => machines.connection('vps'), /no such host/);
});

test('desktop SSH setup registers a machine only after a successful finish', async () => {
  const ssh = { id: 'ssh', name: 'Linux', remote: true, ssh: 'dev' };
  let saved = [];
  const setup = Object.freeze({ finish: async ticket => {
    if (ticket !== 'valid') throw new Error('Expired ticket');
    return saved = [ssh];
  } });
  const { hosts, machines } = await desktopWithSetup({ setup, list: async () => saved });
  await assert.rejects(hosts.setup.finish('expired'), /Expired ticket/);
  assert.throws(() => machines.connection('ssh'), /no such host/);
  assert.deepEqual(await hosts.setup.finish('valid'), [ssh]);
  assert.equal(machines.connection('ssh').get().name, ssh.name);
});

test('a link hears only its own generation, and sends and closes as itself', async () => {
  const bridge = fakeBridge();
  const connect = bridgeConnect(bridge);
  const first = await connect();
  const heard = [];
  first.onLine((l) => heard.push(['first', l]));
  const second = await connect();
  second.onLine((l) => heard.push(['second', l]));
  bridge.emitLine(1, 'old');
  bridge.emitLine(2, 'new');
  second.send('hello');
  second.close();
  assert.deepEqual(heard, [['second', 'new']]);
  assert.deepEqual(bridge.sent, [[2, 'hello']]);
  assert.deepEqual(bridge.closed, [2]);
});

test('a close that arrives before the link is handed over still reaches it', async () => {
  const bridge = fakeBridge();
  const connect = bridgeConnect(bridge);
  const link = await connect();
  bridge.emitClose(1, 'Permission denied (publickey).');
  const reasons = [];
  link.onClose((r) => reasons.push(r));
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(reasons, ['Permission denied (publickey).']);
});

test('attachments travel as base64 over the daemon', async () => {
  const calls = [];
  const client = {
    call: async (cmd, args) => { calls.push([cmd, args]); return cmd === 'read_attachment' ? 'AQID' : '/att/a.bin'; },
    on: () => () => {},
  };
  const transport = daemonTransport(client);
  assert.equal(await transport.saveAttachment('t', 'a.bin', new Uint8Array([1, 2, 3])), '/att/a.bin');
  assert.deepEqual(new Uint8Array(await transport.readAttachment('/att/a.bin')), new Uint8Array([1, 2, 3]));
  assert.deepEqual(calls, [['save_attachment', { room: 't', name: 'a.bin', data: 'AQID' }], ['read_attachment', { path: '/att/a.bin' }]]);
});

test('paged attachment reads advance by decoded bytes and reject a changed or truncated file', async () => {
  const offsets = [];
  let last = { data: 'AwQ=', total: 4 };
  const transport = daemonTransport({
    hasCapability: (capability) => capability === 'attachment_chunks_v1',
    call: async (cmd, { offset }) => {
      assert.equal(cmd, 'read_attachment');
      offsets.push(offset);
      return offset === 0 ? { data: 'AQI=', total: 4 } : last;
    },
    on: () => () => {},
  });
  assert.deepEqual(new Uint8Array(await transport.readAttachment('/movie')), new Uint8Array([1, 2, 3, 4]));
  assert.deepEqual(offsets, [0, 2]);
  last = { data: '', total: 4 };
  await assert.rejects(transport.readAttachment('/movie'), /changed during read/);
  last = { data: 'Aw==', total: 3 };
  await assert.rejects(transport.readAttachment('/movie'), /changed during read/);
});

test('isolated requests require the isolation capability before sending work', async () => {
  const calls = [];
  const available = new Set(['assistant_delegation']);
  const client = {
    call: async (cmd, args) => { calls.push([cmd, args]); return null; },
    on: () => () => {},
    requireCapability: (capability) => { if (!available.has(capability)) throw new Error(`Update host for ${capability}`); },
  };
  const transport = daemonTransport(client);
  await transport.call('assistant_message', { mode: 'in_place' });
  assert.throws(() => transport.call('assistant_message', { mode: 'isolated' }), /Update host for assistant_isolation/);
  assert.throws(() => transport.call('assistant_task_action', { action: 'approve', mode: 'isolated' }), /Update host for assistant_isolation/);
  assert.equal(calls.length, 1);
  available.add('assistant_isolation');
  await transport.call('assistant_message', { mode: 'isolated' });
  assert.equal(calls.length, 2);
});

test('V3 task controls cannot dispatch to a host that silently ignores new fields', async () => {
  const calls = [];
  const available = new Set(['assistant_delegation', 'assistant_isolation']);
  const client = {
    call: async (cmd, args) => { calls.push([cmd, args]); return null; },
    on: () => () => {},
    requireCapability: (capability) => { if (!available.has(capability)) throw new Error(`Update host for ${capability}`); },
  };
  const transport = daemonTransport(client);
  const requests = [
    ['assistant_message', { mode: 'read_only' }],
    ['assistant_message', { mode: 'in_place', spendLimitMicros: 100_000 }],
    ['assistant_message', { mode: 'in_place', workerProfiles: [{ id: 'luna' }] }],
    ...['note', 'set_budget', 'resume_budget'].map(action => ['assistant_task_action', { action }]),
  ];
  for (const [command, args] of requests) {
    assert.throws(() => transport.call(command, args), /Update host for assistant_workspace_v3/);
  }
  assert.equal(calls.length, 0, 'unsupported controls never reach the older daemon');
  await transport.call('assistant_tasks_list', {});
  await transport.call('assistant_task_action', { action: 'accept', mode: 'in_place' });
  assert.equal(calls.length, 2, 'existing task views and acceptance remain available');
  available.add('assistant_workspace_v3');
  for (const [command, args] of requests) await transport.call(command, args);
  assert.equal(calls.length, 2 + requests.length);
});

import { electronShell } from '../src/electronShell.ts';

test('drop snapshots always read this Mac through preload, including a remote thread', async () => {
  const calls=[];const snapshot={kind:'file',name:'shot.png',bytes:new Uint8Array([9,8,7])};
  const bridge={shell:{snapshotDrop:async file=>{calls.push(file);return snapshot;}}};
  const transport={call:async()=>assert.fail('drop snapshots must not read a host file')};
  for(const remote of [false,true]) {
    const shell=electronShell(bridge,transport,{id:'at',owned:false,remote,name:'Server'},async()=>null);
    assert.deepEqual(await shell.snapshotDrop?.('/tmp/shot.png'),snapshot);
  }
  assert.deepEqual(calls,['/tmp/shot.png','/tmp/shot.png']);
});

test('the shell saves and opens on this machine, and the host opens targets and copies drops', async () => {
  const seen = [];
  const record = (name) => async (...args) => { seen.push([name, ...args]); return name === 'saveFile' ? '/Users/me/Downloads/a.md' : null; };
  const bridge = { shell: Object.fromEntries(['pickPath', 'saveFile', 'exportFile', 'openArtifact', 'setBadge', 'attention', 'startupFolders', 'quitHeard', 'quitApp'].map((n) => [n, record(n)])) };
  const calls = [];
  const transport = { call: async (cmd, args) => { calls.push([cmd, args]); return null; } };
  const shell = electronShell(bridge, transport, { owned: false, remote: false, name: 'This Mac' }, async () => null, false);
  assert.equal(shell.quitStopsWork, false);
  await shell.pickFolder();
  assert.equal(await shell.artifactSave('a.md', 'x'), '/Users/me/Downloads/a.md');
  await shell.exportThread('t.md', 'y');
  await shell.artifactOpenExternal('page.html', '<p>');
  await shell.flagAttention(3, false);
  await shell.flagAttention(0, true);
  await shell.requestCriticalAttention();
  await shell.openTarget('src/a.ts', '/w', true);
  await shell.copyAttachment('t', '/Users/me/pic.png');
  assert.deepEqual(seen, [
    ['pickPath', 'directory', 'Add a workspace folder'],
    ['saveFile', 'a.md', 'x'],
    ['exportFile', 't.md', 'y'],
    ['openArtifact', 'page.html', '<p>'],
    ['setBadge', 3],
    ['setBadge', 0], ['attention', false],
    ['attention', true],
  ]);
  assert.deepEqual(calls, [
    ['open_target', { target: 'src/a.ts', cwd: '/w', reveal: true }],
    ['copy_attachment', { room: 't', path: '/Users/me/pic.png' }],
  ]);
});

test('on a Windows PC, folders here are picked in the app and files in the Windows dialog', async () => {
  const asked = []; const dialogs = [];
  const bridge = { shell: { pickPath: async (...args) => { dialogs.push(args); return 'C:\\key.txt'; } } };
  const ask = async (request) => { asked.push(request); return 'D:\\work'; };
  const shell = electronShell(bridge, { call: async () => null }, { id: 'local', owned: true, remote: false, name: 'This PC' }, ask, true);
  assert.equal(await shell.pickFolder(), 'D:\\work');
  assert.equal(await shell.pickPath('directory', 'Choose a worktree folder'), 'D:\\work');
  assert.equal(await shell.pickPath('file', 'Attach a file'), 'C:\\key.txt');
  assert.deepEqual(asked, [{ hostId: 'local', kind: 'directory', title: 'Add a workspace folder' }, { hostId: 'local', kind: 'directory', title: 'Choose a worktree folder' }]);
  assert.deepEqual(dialogs, [['file', 'Attach a file']]);
});

test('on another machine: work goes on after quitting, paths are typed, files there stay there', async () => {
  const opened = []; const asked = []; const saved = [];
  const bridge = { shell: {
    startupFolders: async () => ['/Users/me/proj'],
    openExternal: async (url) => { opened.push(url); },
    readLocalFile: async (hostId, path) => { assert.equal(hostId, 'at'); if (path.endsWith('/dir')) throw new Error("Error invoking remote method 'shell:readLocalFile': Error: Folders can't be sent to vps; drop the files in it instead."); return new Uint8Array([7, 8]); },
  } };
  const transport = {
    call: async () => { throw new Error('not expected'); },
    saveAttachment: async (room, name, bytes) => { saved.push([room, name, [...bytes]]); return '/home/me/att/pic.png'; },
  };
  const ask = async (request) => { asked.push(request); return '/srv/app'; };
  const shell = electronShell(bridge, transport, { id: 'at', owned: false, remote: true, name: 'vps' }, ask);
  assert.equal(shell.quitStopsWork, false);
  assert.deepEqual(await shell.startupFolders(), []);
  assert.equal(await shell.pickFolder(), '/srv/app');
  assert.equal(await shell.pickPath('file', 'Choose a key file'), '/srv/app');
  assert.deepEqual(asked, [{ hostId: 'at', kind: 'directory', title: 'Add a workspace folder' }, { hostId: 'at', kind: 'file', title: 'Choose a key file' }]);
  await shell.openTarget('https://example.com/docs', '/srv/app', false);
  assert.deepEqual(opened, ['https://example.com/docs']);
  await assert.rejects(shell.openTarget('src/main.rs', '/srv/app', true), { message: "That file is on vps; Deck can't open it on this Mac." });
  assert.equal(await shell.copyAttachment('t', '/Users/me/Desktop/pic.png'), '/home/me/att/pic.png');
  assert.deepEqual(saved, [['t', 'pic.png', [7, 8]]]);
  await assert.rejects(shell.copyAttachment('t', '/Users/me/dir'), { message: "Folders can't be sent to vps; drop the files in it instead." });
});

test("a refused connect reaches the banner in the daemon's own words", async () => {
  const bridge = fakeBridge();
  bridge.daemon.connect = async () => { throw new Error("Error invoking remote method 'daemon:connect': Error: /Users/me/Library/Application Support/dev.apexdeck.app: Apex Deck (pid 412) is using this folder"); };
  const connect = bridgeConnect(bridge);
  await assert.rejects(connect(), { message: '/Users/me/Library/Application Support/dev.apexdeck.app: Apex Deck (pid 412) is using this folder' });
});


test('project folder grant requires its own advertised capability before any transport send',async()=>{
 const caps=new Set(['assistant_workspace_v4']);const calls=[];const transport=daemonTransport({call:async(...args)=>{calls.push(args);return {};},on(){},hasCapability:cap=>caps.has(cap)});
 const args={assistantId:'a',expectedRevision:7,folderGrant:{hostId:'host',workspaceId:'w',cwd:'/exact'}};
 assert.throws(()=>transport.call('personal_workspace_configure',args),/Update.*reconnect/i);assert.equal(calls.length,0);
 caps.add('assistant_project_folder_grant_v1');await transport.call('personal_workspace_configure',args);assert.deepEqual(calls,[['personal_workspace_configure',args]]);
});
