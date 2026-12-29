import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { EventEmitter } from 'node:events';
import { runInNewContext } from 'node:vm';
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
