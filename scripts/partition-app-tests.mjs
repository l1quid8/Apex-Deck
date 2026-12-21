#!/usr/bin/env node
// Partitions `tests/*.test.mjs` into exact, mutually exclusive CI buckets so
// pure headless JS/TS unit tests run fast on Linux while Electron and
// Windows-native tests run reliably on Windows shards.
//
// Usage:
//   node scripts/partition-app-tests.mjs list --bucket <linux-unit|windows-shard> [--shard N --total-shards M]
//   node scripts/partition-app-tests.mjs run  --bucket <linux-unit|windows-shard> [--shard N --total-shards M] [--concurrency C] [--native-concurrency C]

import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const FIXTURE_SMOKE_TEST = 'tests/electron-fixture-environment.test.mjs';

// Matches tests that require a compiled Windows apex-daemon.exe or Windows
// Task Scheduler / NSIS installer verification (pinned to Windows shard 1 so
// only shard 1 compiles apex-daemon).
const WINDOWS_DAEMON_RE = /target[\\/]debug[\\/]apex-daemon\.exe|winLogonTask|schtasks/i;

// Matches tests that launch Electron directly or via shared Electron helpers.
const ELECTRON_RE = /import.*electron|require\(['"]electron|spawn.*electron|appearance-app|electron-test|helpers\/electron|runElectron|electronPath|electronBinary|desktop-menu|electron-fixture-environment/i;

// Matches headless tests that specifically exercise Windows PowerShell,
// Windows named pipes, or spawn Windows-only sub-tests.
const WINDOWS_NATIVE_RE = /skip:\s*process\.platform\s*!==\s*['"]win32['"]|\\\\\\\\\.\\\\pipe\\\\/;
const WINDOWS_NATIVE_EXPLICIT = new Set(['nightly-windows-release.test.mjs']);
// Pure Node workflow/partition contract tests that mention Electron test filenames
// in string literals but never launch Electron themselves.
const LINUX_UNIT_EXPLICIT = new Set([
  'ci-app-test-partition.test.mjs',
  'ci-path-rebalance.test.mjs',
  'mac-ci-speedups.test.mjs',
]);

// Windows-native and daemon tests run in their own `test-windows-native` job,
// so all Electron shards carry equal weight.
export const SHARD1_ELECTRON_WEIGHT_OFFSET = 0;

export function classifyAppTest(filename, content) {
  if (LINUX_UNIT_EXPLICIT.has(filename)) return 'linux-unit';
  if (WINDOWS_DAEMON_RE.test(content)) return 'windows-daemon';
  if (ELECTRON_RE.test(content)) return 'windows-electron';
  if (WINDOWS_NATIVE_RE.test(content) || WINDOWS_NATIVE_EXPLICIT.has(filename)) return 'windows-native';
  return 'linux-unit';
}

export function partitionAppTests(rootDir = ROOT) {
  const testDir = path.join(rootDir, 'tests');
  const files = fs.readdirSync(testDir).filter((name) => name.endsWith('.test.mjs')).sort();
  const buckets = {
    'linux-unit': [],
    'windows-daemon': [],
    'windows-native': [],
    'windows-electron': [],
  };
  for (const name of files) {
    const content = fs.readFileSync(path.join(testDir, name), 'utf8');
    const bucket = classifyAppTest(name, content);
    buckets[bucket].push(`tests/${name}`);
  }
  return buckets;
}

export function selectWindowsNative(buckets) {
  return [...buckets['windows-daemon'], ...buckets['windows-native']].sort();
}

export function selectWindowsShard(buckets, shard, totalShards) {
  if (!Number.isInteger(shard) || !Number.isInteger(totalShards) || totalShards < 1 || shard < 1 || shard > totalShards) {
    throw new Error(`Invalid shard ${shard}/${totalShards}`);
  }

  const allElectron = [...buckets['windows-electron']];
  const shards = Array.from({ length: totalShards }, () => []);
  const weights = Array.from({ length: totalShards }, (_, idx) => (idx === 0 && totalShards > 1 ? SHARD1_ELECTRON_WEIGHT_OFFSET : 0));

  // Keep the native fixture smoke test first on shard 1 so a broken viewport
  // or motion contract fails immediately instead of cascading.
  const fixtureIdx = allElectron.indexOf(FIXTURE_SMOKE_TEST);
  if (fixtureIdx >= 0) {
    allElectron.splice(fixtureIdx, 1);
    shards[0].push(FIXTURE_SMOKE_TEST);
    weights[0] += 1;
  }

  for (const file of allElectron) {
    let best = 0;
    for (let i = 1; i < totalShards; i += 1) {
      if (weights[i] < weights[best]) best = i;
    }
    shards[best].push(file);
    weights[best] += 1;
  }

  return {
    nativeTests: [],
    electronTests: shards[shard - 1],
  };
}

function parseFlag(argv, name, fallback = '') {
  const idx = argv.indexOf(name);
  return idx >= 0 ? (argv[idx + 1] ?? fallback) : fallback;
}

function runNodeTests(files, concurrency) {
  if (!files.length) return 0;
  const args = ['--experimental-strip-types', '--test', `--test-concurrency=${concurrency}`, ...files];
  const res = spawnSync(process.execPath, args, { stdio: 'inherit', cwd: ROOT });
  if (res.error) throw res.error;
  return res.status ?? 1;
}

function main(argv) {
  const [command, ...rest] = argv;
  if (command !== 'list' && command !== 'run') {
    throw new Error('Usage: node scripts/partition-app-tests.mjs <list|run> --bucket <linux-unit|windows-native|windows-shard> [--shard N --total-shards M] [--concurrency C]');
  }
  const bucket = parseFlag(rest, '--bucket');
  const buckets = partitionAppTests(ROOT);

  if (bucket === 'linux-unit') {
    const files = buckets['linux-unit'];
    if (command === 'list') {
      process.stdout.write(`${files.join('\n')}\n`);
      return;
    }
    const concurrency = Number(parseFlag(rest, '--concurrency', '4'));
    console.log(`Running ${files.length} headless app unit test files (concurrency=${concurrency})`);
    process.exitCode = runNodeTests(files, concurrency);
    return;
  }

  if (bucket === 'windows-native') {
    const files = selectWindowsNative(buckets);
    if (command === 'list') {
      process.stdout.write(`${files.join('\n')}\n`);
      return;
    }
    const concurrency = Number(parseFlag(rest, '--concurrency', '2'));
    console.log(`Running ${files.length} Windows-native/daemon test files (concurrency=${concurrency})`);
    process.exitCode = runNodeTests(files, concurrency);
    return;
  }

  if (bucket === 'windows-shard') {
    const shard = Number(parseFlag(rest, '--shard', '1'));
    const totalShards = Number(parseFlag(rest, '--total-shards', '3'));
    const { electronTests } = selectWindowsShard(buckets, shard, totalShards);
    if (command === 'list') {
      process.stdout.write(`${electronTests.join('\n')}\n`);
      return;
    }
    const electronConcurrency = Number(parseFlag(rest, '--concurrency', '1'));
    if (electronTests.length) {
      console.log(`Shard ${shard}/${totalShards}: running ${electronTests.length} Electron test files (concurrency=${electronConcurrency})`);
      process.exitCode = runNodeTests(electronTests, electronConcurrency);
    }
    return;
  }

  throw new Error(`Unknown bucket: ${bucket}`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(`partition-app-tests: ${error.message}`);
    process.exitCode = 1;
  }
}
