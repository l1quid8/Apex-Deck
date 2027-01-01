import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { EventEmitter } from 'node:events';
import { runInNewContext } from 'node:vm';
import { isDeepStrictEqual } from 'node:util';
import { bindHostIdentity } from '../desktop/hostIdentity.mjs';
import { openHosts, assertSavable } from '../desktop/hosts.mjs';
import { installProjectService } from '../desktop/projectDesktop.mjs';
import { createMachineService } from '../desktop/machineService.mjs';
import { validHost, sshArgs, loadHosts, saveHosts, windowsAtLaunch, assertHostUnused, LOCAL } from '../desktop/hosts.mjs';

test('a host needs a plain SSH destination', () => {
  assert.deepEqual(validHost({ name: ' vps ', ssh: 'me@vps.example.com' }, []), { name: 'vps', ssh: 'me@vps.example.com', command: 'apex-daemon' });
  assert.equal(validHost({ name: 'box', ssh: 'box', command: '/opt/apex/bin/apex-daemon' }, []).command, '/opt/apex/bin/apex-daemon');
  assert.equal(validHost({ name: 'box', ssh: 'box', command: '~/bin/apex-daemon' }, []).command, '~/bin/apex-daemon');
  for (const ssh of ['', '  ', '-oProxyCommand=sh', '--', 'me@vps; rm -rf ~', 'a b', 'vps\n', 'v\u0000ps', 'v\tps']) {
    assert.throws(() => validHost({ name: 'x', ssh }, []), /SSH destination/, JSON.stringify(ssh));
  }
});

test('the daemon command is one plain word or path', () => {
  for (const command of ['apex-daemon; reboot', 'apex-daemon --stdio', '$(id)', 'a`b`', 'a|b', 'a&b', "a'b", 'a"b', '']) {
    assert.throws(() => validHost({ name: 'x', ssh: 'vps', command }, []), /command/, JSON.stringify(command));
  }
});

test('names are 1 to 40 characters and unique', () => {
  assert.throws(() => validHost({ name: '   ', ssh: 'vps' }, []), /name/);
  assert.throws(() => validHost({ name: 'x'.repeat(41), ssh: 'vps' }, []), /40/);
  assert.equal(validHost({ name: 'x'.repeat(40), ssh: 'vps' }, []).name.length, 40);
  assert.throws(() => validHost({ name: 'VPS', ssh: 'vps' }, ['vps']), /already/);
  assert.throws(() => validHost({ name: 'this mac', ssh: 'vps' }, []), /already/);
});

test('ssh runs the daemon with no prompts, keepalives and a connect timeout', () => {
  assert.deepEqual(sshArgs({ ssh: 'me@vps', command: 'apex-daemon' }), [
    '-T', '-o', 'BatchMode=yes', '-o', 'ServerAliveInterval=15', '-o', 'ServerAliveCountMax=3', '-o', 'ConnectTimeout=15',
    '--', 'me@vps', 'apex-daemon --stdio --attach',
  ]);
});

function temp() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'deck-hosts-'));
  return { file: path.join(dir, 'hosts.json'), done: () => fs.rmSync(dir, { recursive: true, force: true }) };
}

test('host removal keeps the route and grants on failed cleanup or save, then retires them before refreshing the menu', async t => {
  const { file, done } = temp();
  t.after(done);
  const dir = path.dirname(file), id = 'route';
  const projectsFile = path.join(dir, 'alfred-projects.v1');
  const rows = [{ routeId: id, grantId: 'job', assistantId: 'assistant', computerId: 'pc', revoking: true }];
  fs.writeFileSync(projectsFile, JSON.stringify(rows));
  const grant = { routeId: id, grantId: 'folder', enabled: false };
  let saved = grant, fail, remove;
  const projects = installProjectService({
    app: Object.assign(new EventEmitter(), { getPath: () => dir, hasSingleInstanceLock: () => true }),
    powerMonitor: Object.assign(new EventEmitter(), { getSystemIdleState: () => 'active' }),
    safeStorage: { isEncryptionAvailable: () => fail !== 'projects', encryptString: raw => raw, decryptString: data => data.toString() },
    platform: 'win32', route: () => null, handle() {},
  });
  t.after(projects.shutdown);
  const folders = createMachineService({
    availability: () => 'ready', store: { load: () => saved, save: next => {
      if (fail === 'folder' || (fail === 'restore' && next)) throw new Error('folder unavailable');
      saved = next;
    } },
  });
  folders.power();
  t.after(folders.shutdown);
  const source = fs.readFileSync(new URL('../desktop/main.mjs', import.meta.url), 'utf8');
  const handler = source.match(/handle\('connection:remove',[\s\S]*?\n\}\);/)?.[0];
  assert.ok(handler);
  const events = [];
  const context = {
    fs, path, bin: '', dataDir: dir, dataFolder: () => dir, ensureLocal() {}, knownHost() {}, assertHostUnused, LOCAL,
    handle: (_, run) => { remove = () => run({ references: [] }, id); },
    projects, folders, hosts: { hosts: [{ id }] }, hostsFile: () => file,
    saveHosts(file, state) {
      if (fail === 'hosts' || fail === 'restore') throw new Error('host save failed');
      saveHosts(file, state);
      events.push('saved');
    },
    links: { removeHost: () => events.push('closed') },
    menu: () => context.hosts.hosts.length, Menu: { setApplicationMenu: count => events.push('menu ' + count) },
    hostList: () => context.hosts.hosts.length,
  };
  runInNewContext(handler, context);
  for (fail of ['projects', 'folder', 'hosts']) {
    await assert.rejects(remove(), /project links|folder unavailable|host save failed/);
    assert.equal(context.hosts.hosts.length, 1);
    assert.deepEqual(events, []);
    assert.deepEqual(saved, grant);
    assert.deepEqual(JSON.parse(fs.readFileSync(projectsFile)), rows);
  }
  fail = 'restore';
  await assert.rejects(remove(), /server was kept.*could not be restored/);
  assert.equal(context.hosts.hosts.length, 1);
  assert.deepEqual(events, []);
  assert.deepEqual(JSON.parse(fs.readFileSync(projectsFile)), rows);
  assert.equal(folders.status(grant).state, 'off');
  assert.equal(saved, null);
  fail = null;
  assert.equal(await remove(), 0);
  assert.deepEqual(events, ['saved', 'closed', 'menu 0']);
  assert.equal(saved, null);
  assert.deepEqual(JSON.parse(fs.readFileSync(projectsFile)), []);
});

test('hosts.json: missing means only This Mac', () => {
  const t = temp();
  try {
    assert.deepEqual(loadHosts(t.file), { state: { version: 1, hosts: [], last: LOCAL }, warnings: [] });
  } finally { t.done(); }
});

test('hosts.json keeps what it does not know, drops hosts it cannot use, and falls back to This Mac', () => {
  const t = temp();
  try {
    fs.writeFileSync(t.file, JSON.stringify({
      version: 1, future: { keep: true }, last: 'h-gone',
      hosts: [
        { id: 'h-1', name: 'vps', ssh: 'me@vps', command: 'apex-daemon', color: 'teal' },
        { id: 'h-2', name: 'bad', ssh: '-oProxyCommand=evil' },
        { id: 'h-3', name: 'vps', ssh: 'other' },
      ],
    }));
    const { state, warnings } = loadHosts(t.file);
    assert.deepEqual(state.hosts, [{ id: 'h-1', name: 'vps', ssh: 'me@vps', command: 'apex-daemon', color: 'teal' }]);
    assert.equal(state.last, LOCAL);
    assert.deepEqual(state.future, { keep: true });
    assert.equal(warnings.length, 2);
    saveHosts(t.file, { ...state, last: 'h-1' });
    const again = JSON.parse(fs.readFileSync(t.file, 'utf8'));
    assert.equal(again.last, 'h-1');
    assert.deepEqual(again.future, { keep: true });
    assert.equal(again.hosts[0].color, 'teal');
    // Windows has no POSIX mode bits: fs.chmod there only toggles the read-only
    // flag, so 0o600 is not what a saved file reports back.
    if (process.platform !== 'win32') assert.equal(fs.statSync(t.file).mode & 0o777, 0o600);
  } finally { t.done(); }
});

test('an unreadable hosts.json is set aside with a warning, not lost', () => {
  const t = temp();
  try {
    fs.writeFileSync(t.file, '{ not json');
    const { state, warnings } = loadHosts(t.file);
    assert.deepEqual(state, { version: 1, hosts: [], last: LOCAL });
    assert.match(warnings[0], /could not be read/);
    assert.ok(fs.readdirSync(path.dirname(t.file)).some((f) => f.startsWith('hosts.json.unreadable')));
  } finally { t.done(); }
});

test('legacy host windows always launch one Mac-owned canvas', () => {
  const hosts = [{ id: 'h-1', name: 'vps', ssh: 'vps', command: 'apex-daemon' }];
  // Saved before there were windows: the host last used.
  assert.deepEqual(windowsAtLaunch({ hosts, last: 'h-1' }), [LOCAL]);
  assert.deepEqual(windowsAtLaunch({ hosts, last: LOCAL, windows: ['h-1', LOCAL, 'h-1'] }), [LOCAL]);
  assert.deepEqual(windowsAtLaunch({ hosts, last: 'h-1', windows: ['h-gone'] }), [LOCAL]);
  assert.deepEqual(windowsAtLaunch({ hosts: [], last: LOCAL, windows: 'nonsense' }), [LOCAL]);
});
test('removal includes hidden saved workspaces and unsaved renderer references',()=>{
  assert.throws(()=>assertHostUnused('at',{workspaces:[{hostId:'at',hidden:true}]},[]),/saved/i);
  assert.throws(()=>assertHostUnused('at',{workspaces:[]},['at']),/saved/i);
  assert.throws(()=>assertHostUnused('at',null,[]),/verify/i);
  assert.throws(()=>assertHostUnused('at',{workspaces:[]},null),/verify/i);
  assert.doesNotThrow(()=>assertHostUnused('unused',{workspaces:[{hostId:'at'}]},['at']));
});

const SAVED = JSON.stringify({ version: 1, last: LOCAL, hosts: [
  { id: 'h-1', name: 'vps', ssh: 'me@vps', command: 'apex-daemon', daemonHostId: 'd-1' },
  { id: 'h-2', name: 'box', ssh: 'box', command: 'apex-daemon' },
] });
const MIXED = JSON.stringify({ version: 1, last: LOCAL, hosts: [
  { id: 'h-1', name: 'vps', ssh: 'me@vps', command: 'apex-daemon' },
  { id: 'h-2', name: 'bad', ssh: '-oProxyCommand=evil' },
] });
const noWait = { sleep: async () => {} };
const mainSource = () => fs.readFileSync(new URL('../desktop/main.mjs', import.meta.url), 'utf8').replace(/\r\n/g, '\n');
const between = (pattern) => {
  const found = mainSource().match(pattern)?.[0];
  assert.ok(found, String(pattern));
  return found;
};

/** A saved file in its own folder, removed after the test. */
function savedFile(t, contents = SAVED) {
  const { file, done } = temp();
  t.after(done);
  fs.writeFileSync(file, contents);
  return file;
}
const others = (file) => fs.readdirSync(path.dirname(file)).filter((name) => name !== path.basename(file));

/** Make the first `times` reads of `file` fail with `code`. */
function failReads(t, file, code, times = Infinity) {
  const read = fs.readFileSync;
  let left = times;
  return t.mock.method(fs, 'readFileSync', (target, ...rest) => {
    if (target === file && left-- > 0) throw Object.assign(new Error(`${code}: locked`), { code });
    return read(target, ...rest);
  });
}

/** main.mjs's startup read, with the person's answers to its messages. */
function startup(file, { smoke = false, answers = [] } = {}) {
  const shown = [];
  const context = {
    hostsFile: () => file, smoke, console: { warn() {} },
    openHosts: (target) => openHosts(target, noWait),
    dialog: { showMessageBoxSync: (options) => { shown.push(options); assert.ok(answers.length, 'unexpected message'); return answers.shift()(); } },
  };
  runInNewContext(between(/async function openSavedHosts\(\) \{[\s\S]*?\n\}\n/), context);
  return { shown, open: () => context.openSavedHosts() };
}

for (const code of ['EBUSY', 'EPERM']) {
  test(`a brief ${code} keeps every saved machine and its id`, async (t) => {
    const file = savedFile(t);
    failReads(t, file, code, 3);
    const { open, shown } = startup(file);
    const state = await open();
    assert.deepEqual(state.hosts.map((h) => h.id), ['h-1', 'h-2']);
    assert.equal(shown.length, 0);
    assert.doesNotThrow(() => assertSavable(file));
  });

  test(`a lasting ${code} leaves the file as it was through startup, window closes and later saves`, async (t) => {
    const file = savedFile(t);
    const reads = failReads(t, file, code);
    const { open, shown } = startup(file, { answers: [() => 1] });
    const state = await open();
    assert.equal(state.hosts.length, 0);
    assert.equal(shown[0].message, "Your saved machines couldn't be read. Nothing was erased.");
    assert.deepEqual([...shown[0].buttons], ['Try again', 'Continue without them', 'Quit']);
    assert.equal(shown[0].cancelId, 2);
    reads.mock.restore();

    // The last step of startup and of closing one of several windows.
    const closed = between(/win\.on\('closed', \(\) => \{\n    browser\.closeAll\(\);\n    closePopoutsOf[\s\S]*?\n  \}\);/);
    let close;
    runInNewContext(closed, {
      win: { id: 1, on: (_, run) => { close = run; } }, browser: { closeAll() {} }, closePopoutsOf() {},
      windows: new Map([[1, {}], [2, { badge: 0 }]]), gate: { confirmed: false }, app: { setBadgeCount() {} },
      Menu: { setApplicationMenu() {} }, menu: () => null,
      rememberWindows: () => saveHosts(file, state),
    });
    close();
    assert.doesNotMatch(between(/const first = createWindow\(LOCAL\);[\s\S]*?startUpdates/), /rememberWindows|saveHosts|writeHosts/);
    assert.throws(() => saveHosts(file, state), /restart Deck/);
    assert.equal(fs.readFileSync(file, 'utf8'), SAVED);
    assert.deepEqual(others(file), []);
  });
}

test('Try again recovers the saved machines; Quit and Escape open nothing', async (t) => {
  const file = savedFile(t);
  const reads = failReads(t, file, 'EBUSY');
  const again = startup(file, { answers: [() => { reads.mock.restore(); return 0; }] });
  assert.equal((await again.open()).hosts.length, 2);
  assert.doesNotThrow(() => assertSavable(file));
  failReads(t, file, 'EPERM');
  assert.equal(await startup(file, { answers: [() => 2] }).open(), null);
});

test('a smoke run never waits on a message', async (t) => {
  for (const contents of [MIXED, '{ not json']) {
    assert.ok(await startup(savedFile(t, contents), { smoke: true }).open());
  }
  const file = savedFile(t);
  failReads(t, file, 'EBUSY');
  assert.ok(await startup(file, { smoke: true }).open());
});

test('a rejected host is backed up before the first rewrite, and reported at each start until then', async (t) => {
  const file = savedFile(t, MIXED);
  for (let start = 0; start < 2; start++) {
    const { open, shown } = startup(file, { answers: [() => 0] });
    assert.equal((await open()).hosts.length, 1);
    assert.match(shown[0].detail, /"bad"/);
    assert.ok(shown[0].detail.includes(file));
    assert.equal(fs.readFileSync(file, 'utf8'), MIXED);
  }
  const { state } = loadHosts(file);
  saveHosts(file, state);
  saveHosts(file, state);
  const backups = others(file);
  assert.equal(backups.length, 1);
  assert.match(backups[0], /^hosts\.json\.backup-/);
  assert.equal(fs.readFileSync(path.join(path.dirname(file), backups[0]), 'utf8'), MIXED);
  assert.equal(loadHosts(file).skipped, undefined);
});

test('nothing is saved when the backup fails', (t) => {
  const file = savedFile(t, MIXED);
  const { state } = loadHosts(file);
  const write = fs.writeFileSync;
  const failing = t.mock.method(fs, 'writeFileSync', (target, ...rest) => {
    if (String(target).includes('.backup-')) throw new Error('disk full');
    return write(target, ...rest);
  });
  assert.throws(() => saveHosts(file, state), /backed up.*disk full/);
  assert.throws(() => saveHosts(file, state), /backed up/);
  assert.equal(fs.readFileSync(file, 'utf8'), MIXED);
  failing.mock.restore();
  saveHosts(file, state);
  assert.equal(others(file).length, 1);
});

test('a missing or malformed machine list is moved aside under a unique name', async (t) => {
  for (const contents of ['{"version":1}', '{"hosts":{}}', '{"hosts":null}', '[]']) {
    const file = savedFile(t, contents);
    const { open, shown } = startup(file, { answers: [() => 0] });
    assert.equal((await open()).hosts.length, 0);
    const [aside] = others(file);
    assert.match(aside, /^hosts\.json\.unreadable-\d+-[0-9a-f]{8}$/);
    assert.ok(shown[0].detail.includes(aside));
    assert.equal(fs.readFileSync(path.join(path.dirname(file), aside), 'utf8'), contents);
  }
});

test('a damaged file that cannot be moved is never written', async (t) => {
  const file = savedFile(t, '{ not json');
  t.mock.method(fs, 'renameSync', () => { throw new Error('EBUSY: locked'); });
  const { open, shown } = startup(file, { answers: [() => 0] });
  const state = await open();
  assert.match(shown[0].detail, /couldn't be moved/);
  assert.throws(() => saveHosts(file, state), /restart Deck/);
  assert.equal(fs.readFileSync(file, 'utf8'), '{ not json');
});

test('after a failed read, adding, pairing, setup and editing are refused before they start', async (t) => {
  const file = savedFile(t);
  failReads(t, file, 'EBUSY');
  loadHosts(file);
  const handlers = {};
  const unreached = () => assert.fail('the action started');
  const hosts = { version: 1, hosts: [], last: LOCAL };
  const context = {
    handle: (name, run) => { handlers[name] = run; }, hosts, hostsFile: () => file, assertSavable,
    validHost: unreached, hostPairing: unreached, connectionSetup: unreached, remoteHost: unreached, knownHost: unreached,
  };
  const names = ['add', 'pairStart', 'setupCheck', 'setupTrust', 'setupFinish', 'update'];
  for (const name of names) runInNewContext(between(new RegExp(`handle\\('connection:${name}',.*(?:\\}\\);$|\\n[\\s\\S]*?\\n\\}\\);)`, 'm')), context);
  for (const name of names.filter((name) => name !== 'update')) await assert.rejects(handlers[`connection:${name}`]({}, 'x'), /restart Deck/, name);
  const edit = await handlers['connection:update']({}, 'h-1', {});
  assert.equal(edit.ok, false);
  assert.match(edit.words, /restart Deck/);
  assert.equal(context.hosts, hosts);
});

test('a reconnect that changes nothing is not saved; only a first binding needs the save', () => {
  const accept = between(/accept: welcome => \{[\s\S]*?\n      \},/);
  const run = (host, welcome, fail) => {
    const saves = [];
    const context = {
      hosts: { version: 1, hosts: [host], last: LOCAL }, hostId: host.id, remote: host, isDeepStrictEqual, bindHostIdentity,
      hostsFile: () => 'unused', checkWelcome() {}, console: { warn() {} },
      saveHosts: (_, next) => { if (fail) throw new Error('backup failed'); saves.push(next); },
    };
    runInNewContext(`const link = { ${accept} };\nlink.accept(${JSON.stringify(welcome)});`, context);
    return saves;
  };
  const bound = { id: 'h-1', name: 'vps', ssh: 'vps', command: 'apex-daemon', daemonHostId: 'd-1' };
  const welcome = { protocol: 1, host_id: 'd-1' };
  assert.equal(run(bound, welcome).length, 0);
  const unbound = { ...bound, daemonHostId: undefined };
  assert.equal(run(unbound, welcome).length, 1);
  assert.throws(() => run(unbound, welcome, true), /backup failed/);
});
