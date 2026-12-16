import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import {
  parseCodesign, parseSwVers, parseDisplays, parsePmsetTherm, parseStatusReply, parseSwiftVersion,
  driftFlags, redactHome, classifyExecutable, collect, render, probeStatus, parseArgs,
} from './environment.mjs';

// Captured shapes of `codesign -dv --verbose=2` (stderr). Names and team IDs are synthetic.
const SIGNER = 'Jane Example';
const TEAM = 'ZZ9PLURAL9';
const CS_DEVID = `Executable=/Applications/X.app/Contents/MacOS/X
Identifier=dev.example.x
Format=app bundle with Mach-O thin (arm64)
CodeDirectory v=20500 size=444 flags=0x10000(runtime) hashes=3+7 location=embedded
Signature size=9048
Authority=Developer ID Application: ${SIGNER} (${TEAM})
Authority=Developer ID Certification Authority
Authority=Apple Root CA
Timestamp=Dec 14, 2026 at 11:35:14 PM
TeamIdentifier=${TEAM}
Runtime Version=26.5.0`;
const CS_APPLEDEV = `Executable=/tmp/X.app/Contents/MacOS/X
Identifier=dev.example.x
Format=app bundle with Mach-O thin (arm64)
Authority=Apple Development: ${SIGNER} (AB12CD34EF)
Authority=Apple Worldwide Developer Relations Certification Authority
Authority=Apple Root CA
Signed Time=Dec 1, 2026 at 1:00:00 PM
TeamIdentifier=${TEAM}`;
const CS_MACDEV = CS_APPLEDEV.replace('Apple Development', 'Mac Developer');
const CS_ADHOC = `Executable=/tmp/X.app/Contents/MacOS/X
Identifier=dev.apexdeck.baselinefixture
Format=app bundle with Mach-O thin (arm64)
CodeDirectory v=20400 size=300 flags=0x20002(adhoc,linker-signed) hashes=6+0 location=embedded
Signature=adhoc
Info.plist entries=8
TeamIdentifier=not set`;
const CS_UNSIGNED = '/tmp/X.app: code object is not signed at all';
const CS_PLATFORM = `Executable=/bin/ls
Identifier=com.apple.ls
Format=Mach-O universal (x86_64 arm64e)
Authority=Software Signing
Authority=Apple Code Signing Certification Authority
Authority=Apple Root CA
TeamIdentifier=not set`;

test('codesign: every signature class', () => {
  assert.deepEqual(parseCodesign(CS_DEVID), { class: 'developer_id', teamIdPresent: true });
  assert.deepEqual(parseCodesign(CS_APPLEDEV), { class: 'apple_development', teamIdPresent: true });
  assert.deepEqual(parseCodesign(CS_MACDEV), { class: 'apple_development', teamIdPresent: true });
  assert.deepEqual(parseCodesign(CS_ADHOC), { class: 'ad_hoc', teamIdPresent: false });
  assert.deepEqual(parseCodesign(CS_UNSIGNED), { class: 'unsigned', teamIdPresent: false });
  assert.deepEqual(parseCodesign(CS_PLATFORM), { class: 'unknown', teamIdPresent: false });
  assert.equal(parseCodesign('/tmp: bundle format unrecognized, invalid, or unsuitable'), null);
  assert.equal(parseCodesign('x: No such file or directory'), null);
  for (const s of [CS_DEVID, CS_APPLEDEV]) {
    const j = JSON.stringify(parseCodesign(s));
    assert.ok(!j.includes(TEAM) && !j.includes(SIGNER));
  }
});

test('sw_vers, swift, pmset', () => {
  assert.deepEqual(parseSwVers('ProductName:\t\tmacOS\nProductVersion:\t\t27.2.1\nBuildVersion:\t\t26B131\n'),
    { productName: 'macOS', version: '27.2.1', build: '26B131' });
  assert.deepEqual(parseSwVers(''), { productName: null, version: null, build: null });
  assert.equal(parseSwiftVersion('swift-driver version: 1.168.6 Apple Swift version 6.4 (swiftlang-6.4.0.34.1)'), '6.4');
  assert.deepEqual(parsePmsetTherm('Note: No thermal warning level has been recorded\nNote: No performance warning level has been recorded\nNote: No CPU power status has been recorded\n'),
    { thermalWarning: 'none_recorded', performanceWarning: 'none_recorded', cpuSpeedLimit: 'none_recorded' });
  assert.deepEqual(parsePmsetTherm('CPU_Scheduler_Limit \t= 100\nCPU_Available_CPUs \t= 18\nCPU_Speed_Limit \t= 80\n'),
    { thermalWarning: null, performanceWarning: null, cpuSpeedLimit: 80 });
});

const SP = JSON.stringify({ SPDisplaysDataType: [{ _name: 'GPU', spdisplays_ndrvs: [
  { _name: 'Color LCD', '_spdisplays_display-serial-number': 'fd626d62', _spdisplays_pixels: '3024 x 1964',
    _spdisplays_resolution: '1512 x 982 @ 120.00Hz', spdisplays_connection_type: 'spdisplays_internal', spdisplays_main: 'spdisplays_yes' },
  { _name: 'Studio Display', _spdisplays_pixels: '2560 x 1440', _spdisplays_resolution: '2560 x 1440 @ 60.00Hz' },
  { _name: 'Odd' },
] }] });

test('system_profiler displays: scale, no names or serials', () => {
  const d = parseDisplays(SP);
  assert.deepEqual(d[0], { main: true, connection: 'internal', pixels: '3024x1964', points: '1512x982', scale: 2, refreshHz: 120 });
  assert.deepEqual(d[1], { main: false, connection: 'external', pixels: '2560x1440', points: '2560x1440', scale: 1, refreshHz: 60 });
  assert.equal(d[2].scale, null);
  const j = JSON.stringify(d);
  assert.ok(!j.includes('Color LCD') && !j.includes('fd626d62'));
  assert.equal(parseDisplays('not json'), null);
});

test('status reply parsing', () => {
  const line = JSON.stringify({ jsonrpc: '2.0', id: 1, result: { accessibilityTrusted: true, screenCaptureAccess: false,
    listenEventAccess: true, tapHealthy: true, skyLightAvailable: false, pid: 42, cursorOverlay: { x: 1 } } });
  assert.deepEqual(parseStatusReply(line), { accessibilityTrusted: true, screenCaptureAccess: false, listenEventAccess: true,
    tapHealthy: true, skyLightAvailable: false, pid: 42 });
  assert.equal(parseStatusReply('{"result":{"isError":true}}'), null);
  assert.equal(parseStatusReply('garbage'), null);
});

test('home redaction and executable classification', () => {
  assert.equal(redactHome('/Users/a/Library/x and /Users/a/y', '/Users/a'), '~/Library/x and ~/y');
  assert.equal(redactHome('/Applications/X.app', '/Users/a'), '/Applications/X.app');
  const known = [{ label: 'dev_helper', path: '/h/Dev.app' }];
  assert.equal(classifyExecutable('/h/Dev.app/Contents/MacOS/SpikeApp', known), 'dev_helper');
  assert.equal(classifyExecutable('/elsewhere/SpikeApp', known), 'other');
});

const HEAD = 'a'.repeat(40);
const OLD = 'b'.repeat(40);
test('drift rules', () => {
  const flags = driftFlags({
    head: HEAD, packageVersion: '0.9.23',
    helpers: [
      { label: 'same', channel: 'stable', present: true, commit: HEAD },
      { label: 'stable_old', channel: 'stable', present: true, commit: OLD },
      { label: 'dev_behind', channel: 'dev', present: true, commit: OLD, relation: { ancestor: true, behind: 7 } },
      { label: 'dev_fork', channel: 'dev', present: true, commit: OLD, relation: { ancestor: false, behind: null } },
      { label: 'dev_unknown', channel: 'dev', present: true, commit: null, relation: null },
      { label: 'gone', channel: 'dev', present: false },
    ],
    apps: [{ label: 'ok', present: true, version: '0.9.23' }, { label: 'old', present: true, version: '0.9.20' }, { label: 'gone', present: false }],
  });
  const key = flags.map((f) => `${f.rule}:${f.subject}`);
  assert.deepEqual(key, [
    'helper_commit_differs:stable_old',
    'helper_commit_differs:dev_behind', 'dev_helper_older_than_head:dev_behind',
    'helper_commit_differs:dev_fork', 'dev_helper_older_than_head:dev_fork',
    'helper_commit_unknown:dev_unknown', 'dev_helper_older_than_head:dev_unknown',
    'app_version_differs:old',
  ]);
  assert.match(flags[2].detail, /7 commits behind/);
  assert.match(flags[4].detail, /not an ancestor/);
  assert.match(flags[6].detail, /unknown/);
  assert.deepEqual(driftFlags({ head: HEAD, packageVersion: '1', helpers: [{ label: 'x', channel: 'dev', present: true, commit: HEAD }], apps: [] }), []);
});

// End to end with fake commands and a fake file system rooted in a home folder.
function fakeEnv({ devPresent = true, socket = false } = {}) {
  const home = '/Users/someone';
  const repo = '/repo';
  const app = '/Applications/Apex Deck.app';
  const helperRoot = `${home}/Library/Application Support`;
  const dev = `${helperRoot}/Apex Unified Computer Use Dev/Unified Computer Use Dev.app`;
  const files = new Map([
    [`${repo}/package.json`, '{"version":"0.9.23"}'],
    [`${app}/Contents/Resources/Unified Computer Use.app/Contents/Resources/source-commit.txt`, HEAD + '\n'],
  ]);
  const dirs = new Set([app, `${app}/Contents/Resources/Unified Computer Use.app`, `${app}/Contents/Resources/bin/apex-daemon`]);
  if (devPresent) { dirs.add(dev); files.set(`${dev}/Contents/Resources/source-commit.txt`, OLD); }
  const sockets = new Set(socket ? [`${helperRoot}/Apex Unified Computer Use Dev/control.sock`] : []);
  const io = { exists: (p) => dirs.has(p) || files.has(p), read: (p) => files.get(p) ?? null, isSocket: (p) => sockets.has(p) };
  const plists = {
    [`${app}/Contents/Info.plist`]: { CFBundleShortVersionString: '0.9.22', CFBundleVersion: '0.9.22' },
    [`${app}/Contents/Resources/Unified Computer Use.app/Contents/Info.plist`]: { CFBundleShortVersionString: '1.0', CFBundleVersion: '1' },
    [`${dev}/Contents/Info.plist`]: { CFBundleShortVersionString: '1.0', CFBundleVersion: '1' },
  };
  const calls = [];
  const ok = (stdout, stderr = '') => ({ status: 0, stdout, stderr });
  const run = (cmd, args) => {
    calls.push([cmd, ...args]);
    if (cmd === 'git') {
      const a = args.slice(3);
      if (a[0] === 'rev-parse' && a[1] === 'HEAD') return ok(HEAD + '\n');
      if (a[0] === 'rev-parse') return ok('feat/x\n');
      if (a[0] === 'status') return ok(' M a\n?? b\n');
      if (a[0] === 'cat-file') return ok('commit\n');
      if (a[0] === 'merge-base') return { status: a[2] === OLD ? 1 : 0, stdout: '', stderr: '' };
      if (a[0] === 'rev-list') return ok('3\n');
    }
    if (cmd === 'plutil') return plists[args[4]] ? ok(JSON.stringify(plists[args[4]])) : { status: 1, stdout: '', stderr: 'no file' };
    if (cmd === 'codesign') {
      const p = args[2];
      if (p.startsWith(dev)) return { status: 0, stdout: '', stderr: CS_APPLEDEV.replace('/tmp/X.app', dev) };
      if (p.endsWith('apex-daemon')) return { status: 1, stdout: '', stderr: CS_UNSIGNED };
      if (p.includes('Unified Computer Use.app')) return { status: 0, stdout: '', stderr: CS_ADHOC };
      return { status: 0, stdout: '', stderr: CS_DEVID };
    }
    if (cmd === 'sw_vers') return ok('ProductName:\tmacOS\nProductVersion:\t27.2.1\nBuildVersion:\t26B131\n');
    if (cmd === 'sysctl') return ok({ 'machdep.cpu.brand_string': 'Apple M5 Max', 'hw.ncpu': '18', 'hw.memsize': '137438953472' }[args[1]] + '\n');
    if (cmd === 'system_profiler') return ok(SP);
    if (cmd === 'pmset') return ok('Note: No thermal warning level has been recorded\n');
    if (cmd === 'swift') return ok('Apple Swift version 6.4\n');
    if (cmd === 'ps') return ok(`${dev}/Contents/MacOS/SpikeApp\n`);
    return { status: 1, stdout: '', stderr: '' };
  };
  const probe = async () => ({ line: JSON.stringify({ result: { accessibilityTrusted: false, screenCaptureAccess: true,
    listenEventAccess: false, tapHealthy: true, skyLightAvailable: true, pid: 99 } }) });
  return { home, repo, app, helperRoot, io, run, probe, calls };
}

test('collect: classes, drift, missing bundle, redaction, no signer or team ID', async () => {
  const env = fakeEnv();
  const r = await collect(env);
  assert.equal(r.source.head.value, HEAD);
  assert.equal(r.source.dirtyEntries.value, 2);
  assert.deepEqual(r.source.distanceFromBase.value, { baseIsAncestor: true, commitsAhead: 3, commitsBehind: 3 });
  const byLabel = Object.fromEntries([...r.apps, ...r.helpers].map((b) => [b.label, b]));
  assert.equal(byLabel.installed_app.signature.value.class, 'developer_id');
  assert.equal(byLabel.stable_in_installed_app.signature.value.class, 'ad_hoc');
  assert.equal(byLabel.dev_helper.signature.value.class, 'apple_development');
  assert.equal(r.daemon.signature.value.class, 'unsigned');
  assert.equal(r.daemon.version.value, null);
  assert.ok(!('stable_in_trusted_copy' in byLabel), 'overrides skip system discovery');
  assert.deepEqual(r.drift.map((d) => d.rule).sort(),
    ['app_version_differs', 'dev_helper_older_than_head', 'helper_commit_differs']);
  assert.match(r.drift.find((d) => d.rule === 'dev_helper_older_than_head').detail, /not an ancestor/);
  assert.equal(r.machine.memoryGB.value, 128);
  assert.equal(r.machine.displays.value[0].scale, 2);
  assert.equal(r.permissions.anyRunning, false);
  // Nothing but the listed read-only commands ran.
  const allowed = new Set(['git', 'plutil', 'codesign', 'sw_vers', 'sysctl', 'system_profiler', 'pmset', 'swift', 'ps']);
  for (const c of env.calls) assert.ok(allowed.has(c[0]), c[0]);
  for (const c of env.calls.filter((c) => c[0] === 'git')) assert.ok(['rev-parse', 'status', 'cat-file', 'merge-base', 'rev-list'].includes(c[4]), c.join(' '));

  for (const json of [true, false]) {
    const out = render(r, { json, home: env.home });
    assert.ok(!out.includes(env.home), 'home folder redacted');
    assert.ok(out.includes('~/Library/Application Support/Apex Unified Computer Use Dev'));
    assert.ok(!out.includes(TEAM) && !out.includes(SIGNER) && !out.includes('AB12CD34EF'), 'no signer or team ID');
  }
  const md = render(r, { home: env.home });
  assert.match(md, /## Drift/);
  assert.match(md, /no helper answered/);
  assert.match(md, /Grants, signed tier \| the Dev helper bundle/);
});

test('collect: missing dev bundle and a running helper', async () => {
  const env = fakeEnv({ devPresent: false, socket: true });
  const r = await collect(env);
  const dev = r.helpers.find((h) => h.label === 'dev_helper');
  assert.equal(dev.present, false);
  assert.equal(dev.reason, 'not found');
  assert.ok(dev.path.startsWith('~/'));
  assert.ok(!r.drift.some((d) => d.subject === 'dev_helper'));
  const p = r.permissions.helpers.find((h) => h.channel === 'dev');
  assert.equal(p.running, true);
  assert.equal(p.accessibilityTrusted, false);
  assert.equal(p.screenCaptureAccess, true);
  assert.equal(p.servedBy.value, 'other');
  assert.equal(r.permissions.helpers.find((h) => h.channel === 'stable').running, false);
  const md = render(r, { home: env.home });
  assert.match(md, /dev helper permissions \| AX no, screen yes, listen no, tap yes, SkyLight yes/);
  assert.match(md, /dev_helper \| not found \(~\//);
});

test('probeStatus: one line over a unix socket, and a 2 s style timeout', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'b01-'));
  const sock = path.join(dir, 's.sock');
  let got = '';
  const server = net.createServer((c) => c.on('data', (d) => {
    got += d;
    if (got.includes('\n')) c.write('{"jsonrpc":"2.0","id":1,"result":{"tapHealthy":true,"pid":1}}\n{"extra":1}\n');
  }));
  await new Promise((r) => server.listen(sock, r));
  const reply = await probeStatus(sock, 2000);
  assert.equal(JSON.parse(got).method, 'unified/status');
  assert.equal(parseStatusReply(reply.line).tapHealthy, true);
  server.close();
  const silent = net.createServer(() => {});
  const sock2 = path.join(dir, 't.sock');
  await new Promise((r) => silent.listen(sock2, r));
  assert.deepEqual(await probeStatus(sock2, 100), { error: 'timeout' });
  silent.close();
  assert.equal((await probeStatus(path.join(dir, 'none.sock'), 100)).error, 'ENOENT');
  fs.rmSync(dir, { recursive: true, force: true });
});

test('args', () => {
  assert.deepEqual(parseArgs(['--json', '--base', 'abc1234']), { json: true, base: 'abc1234' });
  assert.throws(() => parseArgs(['--base', 'nope']));
  assert.throws(() => parseArgs(['--launch']));
});
