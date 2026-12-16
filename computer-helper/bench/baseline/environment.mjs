#!/usr/bin/env node
// B01 collector: pins the source and identifies which helper and app bundles are installed and running.
// Strictly read-only. It never launches a helper, opens System Settings or requests a permission.
// Every fact carries the command or file it came from; anything missing is null plus a reason.
// Signer names and team IDs are never recorded, and home-folder paths are shown as `~`.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const DEFAULT_BASE = 'da8ee35983971ebdf401b61c5b061b50d3512f6a';
const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
// Folders and bundle names mirror `HelperChannel` in SpikeCore/Core.swift and the build scripts.
export const CHANNELS = [
  { channel: 'stable', folder: 'Apex Unified Computer Use' },
  { channel: 'nightly', folder: 'Apex Unified Computer Use Nightly' },
  { channel: 'dev', folder: 'Apex Unified Computer Use Dev', bundle: 'Unified Computer Use Dev.app' },
];
export const GRANT_OWNERS = {
  in_process: 'the process that runs `swift test` (the terminal or agent host)',
  signed: 'the Dev helper bundle (Unified Computer Use Dev.app)',
};

// ---------- small fact helpers ----------
export const fact = (value, source) => ({ value, source });
export const missing = (reason, source) => ({ value: null, reason, ...(source ? { source } : {}) });

export function redactHome(text, home = os.homedir()) {
  if (typeof text !== 'string' || !home || home === '/') return text;
  return text.split(home).join('~');
}

// ---------- pure parsers ----------
/** Reduces `codesign -dv --verbose=2` output (stdout+stderr) to a class. Never returns signer text. */
export function parseCodesign(text) {
  const out = String(text ?? '');
  if (/not signed at all/i.test(out)) return { class: 'unsigned', teamIdPresent: false };
  if (/No such file|cannot read|bundle format unrecognized/i.test(out)) return null;
  const team = out.match(/^TeamIdentifier=(.*)$/m);
  const teamIdPresent = !!team && team[1].trim() !== '' && team[1].trim() !== 'not set';
  if (/^Signature=adhoc$/m.test(out) || /flags=0x[0-9a-f]*\(.*adhoc/i.test(out)) return { class: 'ad_hoc', teamIdPresent };
  const leaf = (out.match(/^Authority=(.*)$/m) || [])[1] || '';
  if (/^Developer ID Application/.test(leaf)) return { class: 'developer_id', teamIdPresent };
  if (/^(Apple Development|Mac Developer)/.test(leaf)) return { class: 'apple_development', teamIdPresent };
  // A signed object with some other leaf (Apple's own, distribution) is reported, not guessed.
  if (/^Identifier=/m.test(out)) return { class: 'unknown', teamIdPresent };
  return null;
}

export function parseSwVers(text) {
  const get = (k) => (String(text ?? '').match(new RegExp(`^${k}:\\s*(.+)$`, 'm')) || [])[1]?.trim() ?? null;
  return { productName: get('ProductName'), version: get('ProductVersion'), build: get('BuildVersion') };
}

function dims(s) {
  const m = String(s ?? '').match(/(\d+)\s*x\s*(\d+)/);
  return m ? { w: Number(m[1]), h: Number(m[2]) } : null;
}

/** `system_profiler SPDisplaysDataType -json` to one entry per display, without names or serials. */
export function parseDisplays(jsonText) {
  let data;
  try { data = JSON.parse(jsonText); } catch { return null; }
  const gpus = Array.isArray(data?.SPDisplaysDataType) ? data.SPDisplaysDataType : [];
  const list = [];
  for (const gpu of gpus) {
    for (const d of gpu.spdisplays_ndrvs ?? []) {
      const pixels = dims(d._spdisplays_pixels ?? d.spdisplays_pixelresolution?.replace(/^spdisplays_/, ''));
      const points = dims(d._spdisplays_resolution ?? d.spdisplays_resolution);
      const hz = (String(d._spdisplays_resolution ?? '').match(/@\s*([\d.]+)\s*Hz/) || [])[1];
      list.push({
        main: d.spdisplays_main === 'spdisplays_yes',
        connection: d.spdisplays_connection_type === 'spdisplays_internal' ? 'internal' : 'external',
        pixels: pixels ? `${pixels.w}x${pixels.h}` : null,
        points: points ? `${points.w}x${points.h}` : null,
        scale: pixels && points && points.w ? Math.round((pixels.w / points.w) * 100) / 100 : null,
        refreshHz: hz ? Number(hz) : null,
      });
    }
  }
  return list;
}

/** `pmset -g therm` to a short summary; null fields when a line is absent. */
export function parsePmsetTherm(text) {
  const t = String(text ?? '');
  const field = (word, key) => {
    if (new RegExp(`No ${word} (warning level|status) has been recorded`, 'i').test(t)) return 'none_recorded';
    const m = t.match(new RegExp(`${key}\\s*=\\s*(\\d+)`));
    return m ? Number(m[1]) : null;
  };
  return {
    thermalWarning: field('thermal', 'Thermal_Level'),
    performanceWarning: field('performance', 'Performance_Warning_Level'),
    cpuSpeedLimit: field('CPU power', 'CPU_Speed_Limit'),
  };
}

export function parseSwiftVersion(text) {
  return (String(text ?? '').match(/Swift version ([\d.]+)/) || [])[1] ?? null;
}

/** The status RPC reply line to the fields B01 records. */
export function parseStatusReply(line) {
  let msg;
  try { msg = JSON.parse(line); } catch { return null; }
  const r = msg?.result;
  if (!r || typeof r !== 'object' || r.isError) return null;
  const pick = (k) => (typeof r[k] === 'boolean' ? r[k] : null);
  return {
    accessibilityTrusted: pick('accessibilityTrusted'),
    screenCaptureAccess: pick('screenCaptureAccess'),
    listenEventAccess: pick('listenEventAccess'),
    tapHealthy: pick('tapHealthy'),
    skyLightAvailable: pick('skyLightAvailable'),
    pid: Number.isInteger(r.pid) ? r.pid : null,
  };
}

/** Which known bundle an executable path belongs to. Returns a label, never the path. */
export function classifyExecutable(exe, known) {
  if (!exe) return null;
  for (const k of known) if (k.path && exe.startsWith(k.path + '/')) return k.label;
  return 'other';
}

/**
 * Drift rules. Inputs are already collected facts:
 * head, packageVersion, helpers [{label, channel, commit, relation:{ancestor, behind}}], apps [{label, version}].
 */
export function driftFlags({ head, packageVersion, helpers = [], apps = [] }) {
  const flags = [];
  for (const h of helpers) {
    if (!h.present) continue;
    if (!h.commit) {
      flags.push({ rule: 'helper_commit_unknown', subject: h.label, detail: 'no embedded source commit' });
    } else if (head && h.commit !== head) {
      flags.push({ rule: 'helper_commit_differs', subject: h.label, detail: `embedded ${h.commit.slice(0, 12)} vs HEAD ${head.slice(0, 12)}` });
    }
    if (h.channel === 'dev' && head && h.commit !== head) {
      const rel = h.relation;
      const detail = !h.commit || !rel || rel.ancestor === null ? 'relation to HEAD unknown'
        : rel.ancestor ? `ancestor of HEAD, ${rel.behind ?? '?'} commits behind`
        : 'not an ancestor of HEAD (built from other history)';
      flags.push({ rule: 'dev_helper_older_than_head', subject: h.label, detail });
    }
  }
  for (const a of apps) {
    if (!a.present) continue;
    if (!a.version) flags.push({ rule: 'app_version_unknown', subject: a.label, detail: 'no CFBundleShortVersionString' });
    else if (packageVersion && a.version !== packageVersion) {
      flags.push({ rule: 'app_version_differs', subject: a.label, detail: `app ${a.version} vs package.json ${packageVersion}` });
    }
  }
  return flags;
}

// ---------- thin runners ----------
export function defaultRun(cmd, args, opts = {}) {
  const r = spawnSync(cmd, args, { encoding: 'utf8', timeout: opts.timeout ?? 30000, cwd: opts.cwd });
  return { status: r.status, stdout: r.stdout ?? '', stderr: r.stderr ?? '', error: r.error ? String(r.error.code || r.error.message) : null };
}

const show = (args) => args.map((a) => (/\s/.test(a) ? `'${a}'` : a)).join(' ');

function gitFacts(run, repo, base) {
  const git = (...a) => run('git', ['-C', repo, '--no-optional-locks', ...a]);
  const src = (...a) => redactHome(`git ${show(a)}`);
  const one = (args) => { const r = git(...args); return r.status === 0 ? r.stdout.trim() : null; };
  const head = one(['rev-parse', 'HEAD']);
  const branch = one(['rev-parse', '--abbrev-ref', 'HEAD']);
  const st = git('status', '--porcelain');
  const dirty = st.status === 0 ? st.stdout.split('\n').filter(Boolean).length : null;
  const baseKnown = one(['cat-file', '-t', base]) === 'commit';
  let distance = missing('base commit not in this clone', src('cat-file', '-t', base));
  if (baseKnown && head) {
    const anc = git('merge-base', '--is-ancestor', base, 'HEAD').status === 0;
    const ahead = one(['rev-list', '--count', `${base}..HEAD`]);
    const behind = one(['rev-list', '--count', `HEAD..${base}`]);
    distance = fact({ baseIsAncestor: anc, commitsAhead: ahead === null ? null : Number(ahead), commitsBehind: behind === null ? null : Number(behind) },
      src('rev-list', '--count', `${base}..HEAD`));
  }
  return {
    facts: {
      head: head ? fact(head, 'git rev-parse HEAD') : missing('git rev-parse failed', 'git rev-parse HEAD'),
      branch: branch ? fact(branch, 'git rev-parse --abbrev-ref HEAD') : missing('git rev-parse failed', 'git rev-parse --abbrev-ref HEAD'),
      dirtyEntries: dirty === null ? missing('git status failed', 'git status --porcelain') : fact(dirty, 'git status --porcelain (count only)'),
      base: fact(base, '--base'),
      distanceFromBase: distance,
    },
    head,
    relation(commit) {
      if (!commit || !head) return null;
      if (one(['cat-file', '-t', commit]) !== 'commit') return { ancestor: null, behind: null };
      const ancestor = git('merge-base', '--is-ancestor', commit, 'HEAD').status === 0;
      const behind = ancestor ? one(['rev-list', '--count', `${commit}..HEAD`]) : null;
      return { ancestor, behind: behind === null ? null : Number(behind) };
    },
  };
}

function readPlist(run, bundle) {
  const plist = path.join(bundle, 'Contents/Info.plist');
  const r = run('plutil', ['-convert', 'json', '-o', '-', plist]);
  if (r.status !== 0) return null;
  try { return JSON.parse(r.stdout); } catch { return null; }
}

function signature(run, p, home) {
  const src = redactHome(`codesign -dv --verbose=2 ${show([p])}`, home);
  const r = run('codesign', ['-dv', '--verbose=2', p]);
  const parsed = parseCodesign(`${r.stdout}\n${r.stderr}`);
  return parsed ? fact(parsed, src) : missing('codesign output not recognised', src);
}

/** One bundle (app or helper). `exists` and `readCommit` are injectable for tests. */
export function inspectBundle(run, io, { label, channel, kind, bundle, home }) {
  const shown = redactHome(bundle, home);
  if (!io.exists(bundle)) return { label, channel, kind, present: false, path: shown, reason: 'not found' };
  const info = readPlist(run, bundle);
  const plistSrc = redactHome(`plutil -convert json -o - ${show([path.join(bundle, 'Contents/Info.plist')])}`, home);
  const entry = {
    label, channel, kind, present: true, path: shown,
    version: info?.CFBundleShortVersionString ? fact(info.CFBundleShortVersionString, plistSrc) : missing('no CFBundleShortVersionString', plistSrc),
    build: info?.CFBundleVersion ? fact(info.CFBundleVersion, plistSrc) : missing('no CFBundleVersion', plistSrc),
    signature: signature(run, bundle, home),
  };
  if (kind === 'helper') {
    const file = path.join(bundle, 'Contents/Resources/source-commit.txt');
    const raw = io.read(file);
    const commit = raw && /^[0-9a-f]{40}$/.test(raw.trim()) ? raw.trim() : null;
    entry.commit = commit ? fact(commit, redactHome(file, home)) : missing('no source-commit.txt', redactHome(file, home));
  }
  return entry;
}

export function probeStatus(socketPath, timeoutMs = 2000) {
  return new Promise((resolve) => {
    let buf = '';
    let done = false;
    const sock = net.createConnection({ path: socketPath });
    const finish = (v) => { if (done) return; done = true; clearTimeout(timer); sock.destroy(); resolve(v); };
    const timer = setTimeout(() => finish({ error: 'timeout' }), timeoutMs);
    sock.setEncoding('utf8');
    sock.on('connect', () => sock.write(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'unified/status', params: {} }) + '\n'));
    sock.on('data', (d) => {
      buf += d;
      const i = buf.indexOf('\n');
      if (i >= 0) finish({ line: buf.slice(0, i) });
      else if (buf.length > 1 << 20) finish({ error: 'reply_too_large' });
    });
    sock.on('error', (e) => finish({ error: e.code || 'socket_error' }));
    sock.on('end', () => finish(buf ? { line: buf } : { error: 'closed_without_reply' }));
  });
}

export const defaultIo = {
  exists: (p) => fs.existsSync(p),
  read: (p) => { try { return fs.readFileSync(p, 'utf8'); } catch { return null; } },
  isSocket: (p) => { try { return fs.statSync(p).isSocket(); } catch { return false; } },
};

export async function collect(opts = {}) {
  const run = opts.run ?? defaultRun;
  const io = opts.io ?? defaultIo;
  const probe = opts.probe ?? probeStatus;
  const home = opts.home ?? os.homedir();
  const repo = opts.repo ?? REPO;
  const base = opts.base ?? DEFAULT_BASE;
  const helperRoot = opts.helperRoot ?? path.join(home, 'Library/Application Support');
  const overridden = !!(opts.app || opts.helperRoot);
  const app = opts.app ?? '/Applications/Apex Deck.app';
  const trusted = '/Library/Application Support/Apex Deck Provenance/TrustedUI/Apex Deck.app';
  const nightlyApp = '/Applications/Apex Deck Nightly.app';
  const embedded = (a) => path.join(a, 'Contents/Resources/Unified Computer Use.app');

  const g = gitFacts(run, repo, base);
  const pkgRaw = io.read(path.join(repo, 'package.json'));
  let packageVersion = null;
  try { packageVersion = JSON.parse(pkgRaw).version ?? null; } catch {}

  // Overrides restrict discovery to the given paths, so tests never touch system folders.
  const appTargets = [{ label: 'installed_app', bundle: app }];
  const helperTargets = [{ label: 'stable_in_installed_app', channel: 'stable', bundle: embedded(app) }];
  if (!overridden) {
    appTargets.push({ label: 'trusted_copy', bundle: trusted }, { label: 'nightly_app', bundle: nightlyApp });
    helperTargets.push({ label: 'stable_in_trusted_copy', channel: 'stable', bundle: embedded(trusted) },
      { label: 'nightly_in_nightly_app', channel: 'nightly', bundle: embedded(nightlyApp) });
  }
  const devFolder = path.join(helperRoot, CHANNELS[2].folder);
  helperTargets.push({ label: 'dev_helper', channel: 'dev', bundle: path.join(devFolder, CHANNELS[2].bundle) });

  const apps = appTargets.map((t) => inspectBundle(run, io, { ...t, kind: 'app', channel: t.label === 'nightly_app' ? 'nightly' : 'stable', home }));
  const helpers = helperTargets.map((t) => inspectBundle(run, io, { ...t, kind: 'helper', home }));
  const daemonPath = path.join(app, 'Contents/Resources/bin/apex-daemon');
  const daemon = io.exists(daemonPath)
    ? { label: 'apex_daemon', present: true, path: redactHome(daemonPath, home),
        version: missing('bare executable with no Info.plist; ships inside installed_app', redactHome(daemonPath, home)),
        signature: signature(run, daemonPath, home) }
    : { label: 'apex_daemon', present: false, path: redactHome(daemonPath, home), reason: 'not found' };

  const drift = driftFlags({
    head: g.head, packageVersion,
    helpers: helpers.map((h) => ({ label: h.label, channel: h.channel, present: h.present, commit: h.commit?.value ?? null,
      relation: h.channel === 'dev' ? g.relation(h.commit?.value) : null })),
    apps: apps.map((a) => ({ label: a.label, present: a.present, version: a.version?.value ?? null })),
  });

  // Machine.
  const sw = run('sw_vers', []);
  const swv = sw.status === 0 ? parseSwVers(sw.stdout) : null;
  const sys = (k) => { const r = run('sysctl', ['-n', k]); return r.status === 0 ? r.stdout.trim() : null; };
  const chip = sys('machdep.cpu.brand_string');
  const ncpu = sys('hw.ncpu');
  const mem = sys('hw.memsize');
  const sp = run('system_profiler', ['SPDisplaysDataType', '-json'], { timeout: 60000 });
  const displays = sp.status === 0 ? parseDisplays(sp.stdout) : null;
  const pm = run('pmset', ['-g', 'therm']);
  const swift = run('swift', ['--version']);
  const swiftV = swift.status === 0 ? parseSwiftVersion(swift.stdout + swift.stderr) : null;
  const machine = {
    macos: swv?.version ? fact({ version: swv.version, build: swv.build }, 'sw_vers') : missing('sw_vers failed', 'sw_vers'),
    chip: chip ? fact(chip, 'sysctl -n machdep.cpu.brand_string') : missing('sysctl failed', 'sysctl -n machdep.cpu.brand_string'),
    cores: ncpu && /^\d+$/.test(ncpu) ? fact(Number(ncpu), 'sysctl -n hw.ncpu') : missing('sysctl failed', 'sysctl -n hw.ncpu'),
    memoryGB: mem && /^\d+$/.test(mem) ? fact(Math.round(Number(mem) / 2 ** 30), 'sysctl -n hw.memsize') : missing('sysctl failed', 'sysctl -n hw.memsize'),
    displays: displays && displays.length ? fact(displays, 'system_profiler SPDisplaysDataType -json')
      : missing(displays ? 'no displays reported' : 'system_profiler failed', 'system_profiler SPDisplaysDataType -json'),
    thermal: pm.status === 0 ? fact(parsePmsetTherm(pm.stdout), 'pmset -g therm') : missing('pmset failed', 'pmset -g therm'),
    node: fact(process.version, 'process.version'),
    swift: swiftV ? fact(swiftV, 'swift --version') : missing('swift --version failed', 'swift --version'),
  };

  // Permission path: only ask helpers that already have a socket. Never launch one.
  const known = [...helpers, ...apps].filter((b) => b.present).map((b) => ({
    label: b.label,
    path: helperTargets.concat(appTargets).find((t) => t.label === b.label)?.bundle,
  }));
  const permissions = [];
  for (const c of CHANNELS) {
    const sock = path.join(helperRoot, c.folder, 'control.sock');
    const shown = redactHome(sock, home);
    if (!io.isSocket(sock)) { permissions.push({ channel: c.channel, socket: shown, running: false, reason: 'no control socket' }); continue; }
    const reply = await probe(sock, 2000);
    const src = `unified/status over ${shown}`;
    if (reply.error) { permissions.push({ channel: c.channel, socket: shown, running: false, reason: `no answer (${reply.error})`, source: src }); continue; }
    const status = parseStatusReply(reply.line);
    if (!status) { permissions.push({ channel: c.channel, socket: shown, running: true, reason: 'reply not understood', source: src }); continue; }
    let servedBy = missing('pid not reported');
    if (status.pid) {
      const ps = run('ps', ['-o', 'comm=', '-p', String(status.pid)]);
      const exe = ps.status === 0 ? ps.stdout.trim() : null;
      servedBy = exe ? fact(classifyExecutable(exe, known), `ps -o comm= -p ${status.pid}`) : missing('process not found', `ps -o comm= -p ${status.pid}`);
    }
    const { pid, ...flags } = status;
    permissions.push({ channel: c.channel, socket: shown, running: true, source: src, pid, servedBy, ...flags });
  }

  return {
    v: 1,
    case: 'B01',
    source: g.facts,
    packageVersion: packageVersion ? fact(packageVersion, 'package.json') : missing('package.json unreadable', 'package.json'),
    apps,
    daemon,
    helpers,
    machine,
    permissions: {
      helpers: permissions,
      anyRunning: permissions.some((p) => p.running),
      grantOwners: GRANT_OWNERS,
    },
    discovery: overridden ? 'overridden by --app/--helper-root; trusted copy and nightly app not checked' : 'default locations',
    drift,
  };
}

// ---------- rendering ----------
const val = (f) => (f == null ? 'n/a' : f.value === null ? `null (${f.reason})` : typeof f.value === 'object' ? JSON.stringify(f.value) : String(f.value));
const srcOf = (f) => (f?.source ? `\`${f.source}\`` : '');
const sig = (f) => (f?.value ? `${f.value.class}, team ID ${f.value.teamIdPresent ? 'present' : 'absent'}` : val(f));
const cell = (s) => String(s).replace(/\|/g, '\\|');

export function renderMarkdown(r) {
  const rows = [];
  const add = (item, f, value) => rows.push([item, value ?? val(f), srcOf(f)]);
  add('HEAD', r.source.head);
  add('Branch', r.source.branch);
  add('Dirty entries', r.source.dirtyEntries);
  add('Base', r.source.base);
  add('Distance from base', r.source.distanceFromBase);
  add('package.json version', r.packageVersion);
  for (const b of [...r.apps, ...r.helpers]) {
    if (!b.present) { rows.push([b.label, `not found (${b.path})`, '']); continue; }
    add(`${b.label} version`, b.version, b.build?.value ? `${b.version.value ?? 'null'} (build ${b.build.value})` : undefined);
    add(`${b.label} signature`, b.signature, sig(b.signature));
    if (b.commit) add(`${b.label} commit`, b.commit);
  }
  if (r.daemon.present) {
    add('apex_daemon version', r.daemon.version);
    add('apex_daemon signature', r.daemon.signature, sig(r.daemon.signature));
  } else rows.push(['apex_daemon', `not found (${r.daemon.path})`, '']);
  const m = r.machine;
  add('macOS', m.macos, m.macos.value ? `${m.macos.value.version} (${m.macos.value.build})` : undefined);
  add('Chip', m.chip);
  add('Cores', m.cores);
  add('Memory GB', m.memoryGB);
  if (m.displays.value) m.displays.value.forEach((d, i) => add(`Display ${i + 1}`, m.displays,
    `${d.connection}${d.main ? ', main' : ''}, ${d.pixels ?? '?'} px, ${d.points ?? '?'} pt, scale ${d.scale ?? '?'}${d.refreshHz ? `, ${d.refreshHz} Hz` : ''}`));
  else add('Displays', m.displays);
  add('Thermal', m.thermal);
  add('Node', m.node);
  add('Swift', m.swift);
  for (const p of r.permissions.helpers) {
    if (!p.running || p.accessibilityTrusted === undefined) { rows.push([`${p.channel} helper`, `not running: ${p.reason}`, p.source ? `\`${p.source}\`` : `\`${p.socket}\``]); continue; }
    const yn = (b) => (b === null ? '?' : b ? 'yes' : 'no');
    rows.push([`${p.channel} helper permissions`,
      `AX ${yn(p.accessibilityTrusted)}, screen ${yn(p.screenCaptureAccess)}, listen ${yn(p.listenEventAccess)}, tap ${yn(p.tapHealthy)}, SkyLight ${yn(p.skyLightAvailable)}; served by ${val(p.servedBy)}`,
      `\`${p.source}\``]);
  }
  if (!r.permissions.anyRunning) rows.push(['Helpers running', 'none: no helper answered on its control socket', '']);
  rows.push(['Grants, in-process tier', r.permissions.grantOwners.in_process, 'fixed']);
  rows.push(['Grants, signed tier', r.permissions.grantOwners.signed, 'fixed']);

  const lines = ['# B01 environment', '', `Discovery: ${r.discovery}.`, '', '| Item | Value | Source |', '|---|---|---|'];
  for (const [a, b, c] of rows) lines.push(`| ${cell(a)} | ${cell(b)} | ${cell(c)} |`);
  lines.push('', '## Drift', '');
  if (!r.drift.length) lines.push('- none');
  for (const d of r.drift) lines.push(`- \`${d.rule}\` ${d.subject}: ${d.detail}`);
  return lines.join('\n') + '\n';
}

export function render(report, { json = false, home = os.homedir() } = {}) {
  const text = json ? JSON.stringify(report, null, 2) + '\n' : renderMarkdown(report);
  // Final guard: no home path survives, whatever a field held.
  return redactHome(text, home);
}

export function parseArgs(argv) {
  const o = { json: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--json') o.json = true;
    else if (a === '--base') o.base = argv[++i];
    else if (a === '--helper-root') o.helperRoot = path.resolve(argv[++i]);
    else if (a === '--app') o.app = path.resolve(argv[++i]);
    else if (a === '--help' || a === '-h') o.help = true;
    else throw new Error(`unknown argument: ${a}`);
  }
  if (o.base !== undefined && !/^[0-9a-f]{7,40}$/.test(o.base ?? '')) throw new Error('--base needs a commit sha');
  return o;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  let o;
  try { o = parseArgs(process.argv.slice(2)); } catch (e) { process.stderr.write(`${e.message}\n`); process.exit(2); }
  if (o.help) {
    process.stdout.write('Usage: environment.mjs [--json] [--base <sha>] [--helper-root <dir>] [--app <path>]\n');
    process.exit(0);
  }
  const report = await collect(o);
  process.stdout.write(render(report, { json: o.json }));
}
