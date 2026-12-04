import test from 'node:test';
import assert from 'node:assert/strict';
import { createConnectionSetup, setupFields, installScript, startScript } from '../desktop/connectionSetup.mjs';
import { savedSshLink, restartSavedDaemon } from '../desktop/link.mjs';
import { daemonRelease } from '../desktop/sshBootstrap.mjs';
import { sshArgs } from '../desktop/hosts.mjs';
import { applyHostUpdate } from '../desktop/hostIdentity.mjs';
import { execFileSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

function fixture({ unknown = false, changed = false, missing = false } = {}) {
  const calls = [], remembered = [], saved = [];
  let trusted = false;
  const setup = createConnectionSetup({
    async run(program, args) {
      calls.push([program, args]);
      if (program === 'ssh-keyscan') return { stdout: 'box ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIABk\n', stderr: '', code: 0 };
      if (args.includes('-G')) return { stdout: 'hostname box\nport 2222\nhostkeyalias box\n', code: 0 };
      if (changed) return { code: 255, stderr: 'WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!', stdout: '' };
      if (unknown && !trusted) return { code: 255, stderr: 'No ED25519 host key is known for box and you have requested strict checking.', stdout: '' };
      if (args.at(-1) === 'uname -s') return { code: 0, stdout: 'Linux\n', stderr: '' };
      return { code: 0, stdout: `os=Linux\narch=x86_64\nhome=/home/me\nbin=${missing ? '' : '/usr/bin/apex-daemon'}\n`, stderr: '' };
    },
    async remember(line) { remembered.push(line); trusted = true; },
    async release() { return { url: 'https://github.com/l1quid8/Apex-Deck/releases/download/v1.0.0/daemon', sha256: 'a'.repeat(64) }; },
    async verify(host) { calls.push(['verify', host]); return { daemonHostId: 'identity-1', version: '1.0.0' }; },
    async save(host) { saved.push(host); return [host]; },
  });
  return { setup, calls, remembered, saved };
}
test('setup validates ports and derives an optional name without treating SSH options as destinations', () => {
  assert.equal(setupFields({ ssh: 'me@box' }).name, 'box');
  assert.equal(setupFields({ ssh: 'box', port: 2222 }).port, 2222);
  for (const fields of [{ ssh: '-p22' }, { ssh: 'box;id' }, { ssh: 'box', port: 0 }, { ssh: 'box', port: 1.5 }, { ssh: 'box', port: '22' }]) assert.throws(() => setupFields(fields));
});
test('unknown host shows a real fingerprint and runs no remote probe before explicit trust', async () => {
  const f = fixture({ unknown: true });
  const trust = await f.setup.check({ ssh: 'box' });
  assert.equal(trust.kind, 'trust');
  assert.match(trust.fingerprint, /^SHA256:/);
  assert.equal(f.remembered.length, 0);
  const review = await f.setup.trust(trust.ticket);
  assert.equal(review.kind, 'ready');
  assert.equal(f.saved.length, 0);
  assert.equal(f.remembered.length, 1);
  assert.ok(f.calls.filter(([p]) => p === 'ssh').every(([, a]) => a.includes('StrictHostKeyChecking=yes') || a.includes('-G')));
});
test('changed keys stop setup without scanning, trusting or saving', async () => {
  const f = fixture({ changed: true });
  await assert.rejects(f.setup.check({ ssh: 'box' }), /CHANGED/);
  assert.equal(f.calls.some(([p]) => p === 'ssh-keyscan'), false);
  assert.deepEqual(f.remembered, []);
  assert.deepEqual(f.saved, []);
});
test('missing Deck is reviewed before install; connect verifies identity before saving', async () => {
  const f = fixture({ missing: true });
  const review = await f.setup.check({ ssh: 'box', port: 2222 });
  assert.equal(review.kind, 'install');
  assert.equal(f.calls.some(([, a]) => Array.isArray(a) && a.at(-1).includes('curl')), false);
  await f.setup.finish(review.ticket);
  assert.equal(f.saved[0].daemonHostId, 'identity-1');
  assert.equal(f.saved[0].command, '/home/me/.local/bin/apex-daemon');
  assert.equal(f.saved[0].port, 2222);
  await assert.rejects(f.setup.finish(review.ticket), /expired|again/);
});
test('cancelled and untrusted tickets cannot install or save', async () => {
  const f = fixture({ unknown: true });
  const trust = await f.setup.check({ ssh: 'box' });
  await assert.rejects(f.setup.finish(trust.ticket), /check|trust/i);
  f.setup.cancel(trust.ticket);
  await assert.rejects(f.setup.trust(trust.ticket), /expired|again/);
  assert.equal(f.saved.length, 0);
});
test('installation quotes paths and verifies a checksum before committing the daemon', () => {
  const script = installScript({ url: 'https://example.com/daemon', sha256: 'a'.repeat(64) }, '/home/test user/.local/bin/apex-daemon');
  assert.match(script, /sha256sum/);
  assert.ok(script.indexOf('sha256sum') < script.indexOf('ln -T'));
  assert.match(script, /trap/);
  assert.match(script, /apex_bin='\/home\/test user/);
});
test('approved connect starts the host before verifying its daemon', async () => {
  const f = fixture();
  const review = await f.setup.check({ ssh: 'box' });
  await f.setup.finish(review.ticket);
  const start = f.calls.findIndex(([program, args]) => program === 'ssh' && args.at(-1).includes('nohup'));
  assert.ok(start > 0);
  assert.ok(start < f.calls.findIndex(([program]) => program === 'verify'));
  assert.match(startScript('/usr/bin/apex-daemon', 'Linux'), /systemctl --user/);
});
test('SSH keeps spaces inside the additional known hosts filename', () => {
  const args = sshArgs({ ssh: 'box', command: 'apex-daemon', knownHostsFile: '/Application Support/ssh_known_hosts', port: 2222 });
  assert.ok(args.includes('GlobalKnownHostsFile="/Application Support/ssh_known_hosts" /etc/ssh/ssh_known_hosts /etc/ssh/ssh_known_hosts2'));
  assert.equal(args[args.indexOf('-p') + 1], '2222');
});
test('clearing an explicit port rechecks identity and removes the saved port', () => {
  const host = { id: 'one', name: 'box', ssh: 'box', command: 'apex-daemon', daemonHostId: 'identity-1', port: 2222 };
  const state = { hosts: [host] }, fields = { name: 'box', ssh: 'box', command: 'apex-daemon' };
  assert.throws(() => applyHostUpdate(state, host.id, fields, { before: host }), /check|saved/i);
  const next = applyHostUpdate(state, host.id, fields, { before: host, probed: { host_id: 'identity-1' } });
  assert.equal(next.hosts[0].port, undefined);
});
test('real install shell reuses verified binaries and cleans failed downloads', { skip: process.platform !== 'linux' && 'Executes the Linux installer' }, () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'deck-install-'));
  try {
    const source = '#!/bin/sh\necho apex-daemon 1.0.0\n';
    const download = path.join(temp, 'download');
    fs.writeFileSync(download, source);
    fs.writeFileSync(path.join(temp, 'curl'), '#!/bin/sh\nwhile [ "$1" != "-o" ]; do shift; done\ncp "$DOWNLOAD" "$2"\n', { mode: 0o755 });
    const target = path.join(temp, 'home space', 'apex-daemon');
    const asset = { url: 'https://example.test/daemon', sha256: crypto.createHash('sha256').update(source).digest('hex') };
    const options = { env: { ...process.env, PATH: `${temp}:${process.env.PATH}`, DOWNLOAD: download }, encoding: 'utf8' };
    execFileSync('sh', ['-c', installScript(asset, target)], options);
    assert.equal(fs.readFileSync(target, 'utf8'), source);
    fs.writeFileSync(download, '#!/bin/sh\necho corrupt\n');
    execFileSync('sh', ['-c', installScript(asset, target)], options);
    const badTarget = path.join(path.dirname(target), 'bad-daemon');
    assert.throws(() => execFileSync('sh', ['-c', installScript(asset, badTarget)], { ...options, stdio: 'pipe' }), /checksum/);
    assert.equal(fs.readFileSync(target, 'utf8'), source);
    assert.deepEqual(fs.readdirSync(path.dirname(target)), ['apex-daemon']);
    execFileSync('sh', ['-n'], { input: startScript('/usr/bin/apex-daemon', 'Linux') });
    execFileSync('sh', ['-n'], { input: startScript('/usr/bin/apex-daemon', 'Darwin') });
  } finally { fs.rmSync(temp, { recursive: true, force: true }); }
});
test('cancelling during daemon verification prevents a late save', async () => {
  let settle, began;
  const started = new Promise(resolve => { began = resolve; });
  const saved = [];
  const setup = createConnectionSetup({
    run: async (_program, args) => ({ code: 0, stdout: args.at(-1) === 'uname -s' ? 'Linux\n' : 'os=Linux\narch=x86_64\nhome=/home/me\nbin=/usr/bin/apex-daemon\n' }),
    remember: async () => {},
    verify: () => { began(); return new Promise(resolve => { settle = resolve; }); },
    save: async host => { saved.push(host); return saved; },
  });
  const review = await setup.check({ ssh: 'box' });
  const finishing = setup.finish(review.ticket);
  await started;
  setup.cancel(review.ticket);
  settle({ daemonHostId: 'late' });
  await assert.rejects(finishing, /cancelled/);
  assert.deepEqual(saved, []);
});
test('a failed daemon hello never saves a checked host', async () => {
  let saved = false;
  const setup = createConnectionSetup({ run: async (_program, args) => ({ code: 0, stdout: args.at(-1) === 'uname -s' ? 'Linux\n' : 'os=Linux\nbin=/usr/bin/apex-daemon\n' }), remember: async () => {}, verify: async () => { throw Error('incompatible protocol'); }, save: async () => { saved = true; } });
  const review = await setup.check({ ssh: 'box' });
  await assert.rejects(setup.finish(review.ticket), /incompatible/);
  assert.equal(saved, false);
});
test('Windows setup reuses an installed daemon and pins a literal Windows path for later attach', async () => {
  const commands = [], scripts = [];
  const bin = "C:\\Program Files\\Apex Deck\\bin\\daemon's copy.exe";
  let saved;
  const setup = createConnectionSetup({
    async run(_program, args, options) {
      const command = args.at(-1);
      commands.push(command);
      scripts.push(options.stdin);
      if (command === 'uname -s') return { code: 1, stderr: 'not recognized' };
      return { code: 0, stdout: 'os=Windows\r\narch=AMD64\r\nhome=C:\\Users\\me\r\nbin=' + bin + '\r\n' };
    },
    async release() { assert.fail('an installed host does not need a release'); },
    async verify(host) { assert.equal(host.command, bin); return { daemonHostId: 'win' }; },
    async save(host) { saved = host; },
  });
  const result = await setup.check({ ssh: 'me@pc' });
  assert.equal(result.os, 'Windows');
  assert.equal(result.kind, 'ready');
  await setup.finish(result.ticket);
  const decoded = cmd => Buffer.from(cmd.split(' ').at(-1), 'base64').toString('utf16le');
  assert.ok(commands.slice(1).every(command => command.startsWith('powershell.exe ')));
  assert.ok(commands.slice(1).every(command => command.length < 1024));
  assert.match(decoded(commands.at(-1)), /ReadToEnd/);
  assert.match(scripts.at(-1), /NamedPipeClientStream/);
  assert.match(scripts.at(-1), /Start-ScheduledTask/);
  assert.equal(saved.sshOs, 'Windows');
  assert.equal(decoded(sshArgs(saved).at(-1)), "& 'C:\\Program Files\\Apex Deck\\bin\\daemon''s copy.exe' --stdio --attach; exit $LASTEXITCODE");
});

test('release selection separates platforms and does not fall back to another channel or feed', async () => {
  const hash = 'a'.repeat(64);
  const feed = { version: '1.2.3', daemons: [
    { os: 'windows', arch: 'x86_64', name: 'wrong.exe', sha256: hash },
    { arch: 'x86_64', name: 'daemon-linux', sha256: hash },
  ], bootstrapDaemons: [
    { os: 'darwin', arch: 'arm64', name: 'daemon-darwin', size: 2, sha256: hash },
    { os: 'windows', arch: 'x86_64', name: 'daemon-win.exe', size: 3, sha256: hash },
  ] };
  const seen = [];
  const fetchFeed = async url => { seen.push(url); return { ok: true, text: async () => JSON.stringify(feed) }; };
  const stable = { fetchFeed, targetChannel: { name: 'stable', nightly: false } };
  assert.match((await daemonRelease('AMD64', null, 'Windows', stable)).url, /\/v1\.2\.3\/daemon-win\.exe$/);
  assert.match(seen[0], /\/latest\/download\/apex-deck-update-windows\.json$/);
  assert.match((await daemonRelease('x86_64', null, 'Linux', stable)).url, /\/daemon-linux$/);
  assert.match((await daemonRelease('arm64', null, 'Darwin', stable)).url, /\/daemon-darwin$/);
  await assert.rejects(daemonRelease('arm64', null, 'Windows', stable), /No verified Windows daemon/);
  const nightly = { fetchFeed, targetChannel: { name: 'nightly', nightly: true } };
  await assert.rejects(daemonRelease('arm64', null, 'Darwin', nightly), /Install Deck Nightly/);
  await assert.rejects(daemonRelease('x86_64', null, 'Linux', nightly), /invalid version or channel/);
});

test('saved SSH restarts once on an explicitly stopped daemon and replays only the pending hello', async () => {
  const links = [], restarts = [], replies = [], closes = [];
  const host = { ssh: 'box', command: '/custom/daemon', daemonHostId: 'original' };
  const link = savedSshLink(host, { onClose: reason => closes.push(reason), onLine: line => replies.push(line) }, {
    open(target, callbacks) {
      assert.equal(target, host);
      const sent = [];
      links.push({ callbacks, sent });
      return { send: frame => sent.push(frame), close() {} };
    },
    async restart(target, signal) { restarts.push([target, signal]); },
  });
  link.send('hello');
  assert.deepEqual(links[0].sent, ['hello']);
  await links[0].callbacks.onClose('apex-daemon: no apex-daemon is running for /test; start one');
  assert.equal(restarts[0][0], host);
  assert.deepEqual(links[1].sent, ['hello']);
  links[1].callbacks.onLine('welcome');
  assert.deepEqual(replies, ['welcome']);
  await links[1].callbacks.onClose('apex-daemon: no apex-daemon is running for /test; start one');
  assert.equal(restarts.length, 1);
  assert.equal(closes.length, 1);
});

test('saved SSH propagates trust failures and cannot retry after the connection is closed', async () => {
  const host = { ssh: 'box', command: '/custom/daemon', daemonHostId: 'original' };
  let callbacks, opens = 0, restarts = 0, signal, complete;
  const closes = [];
  const options = {
    open(_host, handlers) { callbacks = handlers; opens++; return { send() {}, close() {} }; },
    restart(_host, abort) { restarts++; signal = abort; return new Promise(resolve => { complete = resolve; }); },
  };
  savedSshLink(host, { onClose: reason => closes.push(reason) }, options);
  await callbacks.onClose('WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!');
  assert.equal(restarts, 0);
  assert.match(closes[0], /CHANGED/);
  const retrying = savedSshLink(host, { onClose: reason => closes.push(reason) }, options);
  const whenDone = callbacks.onClose('apex-daemon: no apex-daemon is running for /test; start one');
  retrying.close();
  assert.ok(signal.aborted);
  complete();
  await whenDone;
  assert.equal(opens, 2);
});

test('saved SSH passes the known-host file and durable identity into the Windows restart', async () => {
  const host = { ssh: 'box', port: 2222, command: 'C:\\Users\\Me\\custom daemon.exe', knownHostsFile: '/keys', daemonHostId: 'original', sshOs: 'Windows' };
  await restartSavedDaemon(host, undefined, async (program, args, { stdin }) => {
    assert.equal(program, 'ssh');
    assert.ok(args.includes('StrictHostKeyChecking=yes'));
    assert.equal(args[args.indexOf('-p') + 1], '2222');
    assert.ok(args.at(-1).length < 1024);
    assert.ok(stdin.includes("$apex_bin = 'C:\\Users\\Me\\custom daemon.exe'"));
    assert.ok(stdin.includes("$apex_expected_id = 'original'"));
    assert.ok(stdin.indexOf("'host-id'") < stdin.indexOf('Start-ScheduledTask'));
    return { code: 0 };
  });
});

test('the POSIX restart refuses an unrecognized store before any service launch', { skip: process.platform === 'win32' }, () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'deck-restart-'));
  try {
    const bin = path.join(temp, 'custom-daemon');
    fs.writeFileSync(bin, '#!/bin/sh\ncase "$1" in endpoint) printf "%s/socket\\n" "$TMPSTORE";; data-dir) printf "%s\\n" "$TMPSTORE";; *) touch "$TMPSTORE/started";; esac\n', { mode: 0o755 });
    fs.writeFileSync(path.join(temp, 'host-id'), 'other\n');
    assert.throws(() => execFileSync('sh', ['-c', startScript(bin, 'Linux', 'original')], { env: { ...process.env, TMPSTORE: temp }, stdio: 'pipe' }), /does not match the saved Deck host identity/);
    assert.ok(!fs.existsSync(path.join(temp, 'started')));
  } finally { fs.rmSync(temp, { recursive: true, force: true }); }
});

test('a stopped VPS system unit never falls back to a competing user service when denied', { skip: process.platform === 'win32' }, () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'deck-vps-unit-'));
  try {
    const bin = path.join(temp, 'custom-daemon');
    fs.writeFileSync(bin, '#!/bin/sh\ncase "$1" in endpoint) printf "%s/socket\\n" "$TMPSTORE";; data-dir) printf "%s\\n" "$TMPSTORE";; *) touch "$TMPSTORE/started";; esac\n', { mode: 0o755 });
    fs.writeFileSync(path.join(temp, 'host-id'), 'original\n');
    fs.writeFileSync(path.join(temp, 'systemctl'), [
      '#!/bin/sh',
      'printf "%s\\n" "$*" >>"$TMPSTORE/systemctl.log"',
      'case "$*" in',
      '  "show -p LoadState --value "*) echo loaded;;',
      '  "-p ExecStart --value show "*) printf "{ path=%s ; argv[]=%s serve ; }\\n" "$TESTBIN" "$TESTBIN";;',
      '  "show -p User --value "*) id -un;;',
      '  "--no-ask-password start "*) exit 1;;',
      '  *) touch "$TMPSTORE/competing"; exit 1;;',
      'esac',
    ].join('\n'), { mode: 0o755 });
    const env = { ...process.env, PATH: temp + path.delimiter + process.env.PATH, TMPSTORE: temp, TESTBIN: bin };
    assert.throws(() => execFileSync('sh', ['-c', startScript(bin, 'Linux', 'original')], { env, stdio: 'pipe' }), /sudo systemctl start apex-daemon@[^.]+\.service/);
    assert.ok(!fs.existsSync(path.join(temp, 'competing')));
    assert.ok(!fs.existsSync(path.join(temp, 'started')));
  } finally { fs.rmSync(temp, { recursive: true, force: true }); }
});

test('a POSIX restart checks the managed service command and account before starting it', { skip: process.platform === 'win32' }, () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'deck-vps-config-'));
  try {
    const bin = path.join(temp, 'custom-daemon');
    fs.writeFileSync(bin, '#!/bin/sh\ncase "$1" in endpoint) printf "%s/socket\\n" "$TMPSTORE";; data-dir) printf "%s\\n" "$TMPSTORE";; esac\n', { mode: 0o755 });
    fs.writeFileSync(path.join(temp, 'systemctl'), [
      '#!/bin/sh',
      'case "$*" in',
      '  "show -p LoadState --value "*) echo loaded;;',
      '  "-p ExecStart --value show "*) printf "{ path=%s ; argv[]=%s serve%s ; }\\n" "$TESTBIN" "$TESTBIN" "$TESTARGS";;',
      '  "show -p User --value "*) echo "$TESTUSER";;',
      '  *) touch "$TMPSTORE/started"; exit 1;;',
      'esac',
    ].join('\n'), { mode: 0o755 });
    const env = { ...process.env, PATH: temp + path.delimiter + process.env.PATH, TMPSTORE: temp, TESTBIN: bin, TESTUSER: 'different-account' };
    const run = (args) => execFileSync('sh', ['-c', startScript(bin, 'Linux')], { env: { ...env, TESTARGS: args }, stdio: 'pipe' });
    assert.throws(() => run(' --data-dir /somewhere/else'), /different daemon command or data folder/);
    assert.throws(() => run(' --remote'), /different daemon command or data folder/);
    assert.throws(() => run(''), /uses a different account/);
    assert.ok(!fs.existsSync(path.join(temp, 'started')));
  } finally { fs.rmSync(temp, { recursive: true, force: true }); }
});

test('the Linux probe refuses a missing managed binary even if a user binary exists', { skip: process.platform !== 'linux' }, () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'deck-probe-'));
  try {
    const userBin = path.join(temp, '.local', 'bin');
    fs.mkdirSync(userBin, { recursive: true });
    const daemon = 'test-deck-daemon';
    fs.writeFileSync(path.join(userBin, daemon), '#!/bin/sh\nexit 0\n', { mode: 0o755 });
    fs.writeFileSync(path.join(userBin, 'systemctl'), '#!/bin/sh\necho loaded\n', { mode: 0o755 });
    const script = `apex_command=${daemon}\napex_default=${daemon}\n` +
      fs.readFileSync(new URL('../shared/ssh-bootstrap/probe.sh', import.meta.url), 'utf8');
    assert.throws(() => execFileSync('sh', ['-c', script], {
      env: { ...process.env, HOME: temp }, stdio: 'pipe',
    }), /Repair the administrator-managed Deck installation/);
  } finally { fs.rmSync(temp, { recursive: true, force: true }); }
});

test('Linux user service verifies lingering before startup after SSH logout', { skip: process.platform !== 'linux' }, async () => {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'deck-linger-'));
  const socket = (await import('node:net')).createServer();
  try {
    await new Promise((resolve, reject) => socket.once('error', reject).listen(path.join(temp, 'socket'), resolve));
    const stub = (name, body) => fs.writeFileSync(path.join(temp, name), '#!/bin/sh\n' + body, { mode: 0o755 });
    stub('daemon', `case "$1" in
      endpoint) echo "$HOME/socket";;
      data-dir) echo "$HOME";;
      doctor) [ ! -f "$HOME/running" ] || echo 'endpoint: socket (answers)';;
    esac`);
    stub('systemctl', `case "$*" in
      "show -p LoadState "*) echo not-found;;
      "--user show-environment"|"--user cat "*|"--user daemon-reload") exit 0;;
      "-p ExecStart --value --user show "*) echo "{ path=$HOME/daemon ; argv[]=$HOME/daemon serve ; }";;
      "--user enable --now "*) touch "$HOME/running";;
      *) exit 1;;
    esac`);
    stub('loginctl', `case "$1" in
      show-user) cat "$HOME/linger";;
      --no-ask-password) echo attempted >> "$HOME/attempts"
        [ "$2" = enable-linger ] && [ "$ALLOW" = yes ] && echo yes > "$HOME/linger";;
      *) exit 1;;
    esac`);
    const script = new URL('../shared/ssh-bootstrap/start.sh', import.meta.url);
    const run = allow => execFileSync('sh', [], {
      input: fs.readFileSync(script),
      env: { ...process.env, HOME: temp, PATH: temp + ':' + process.env.PATH, ALLOW: allow,
        apex_bin: path.join(temp, 'daemon'), apex_os: 'Linux', apex_service: 'deck-linger-test.service',
        apex_authority: '', apex_expected_id: '' }, stdio: 'pipe',
    });
    fs.writeFileSync(path.join(temp, 'linger'), 'no\n');
    assert.throws(() => run('no'), /sudo loginctl enable-linger/);
    assert.equal(fs.existsSync(path.join(temp, 'running')), false);
    run('yes');
    assert.ok(fs.existsSync(path.join(temp, 'running')));
    fs.unlinkSync(path.join(temp, 'running'));
    run('no');
    assert.equal(fs.readFileSync(path.join(temp, 'attempts'), 'utf8'), 'attempted\nattempted\n');
  } finally {
    socket.close();
    fs.rmSync(temp, { recursive: true, force: true });
  }
});
