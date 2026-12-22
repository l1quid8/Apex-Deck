import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import yaml from 'js-yaml';
import {
  partitionAppTests,
  selectWindowsNative,
  selectWindowsShard,
} from '../scripts/partition-app-tests.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const read = (rel) => fs.readFileSync(path.join(ROOT, rel), 'utf8');

test('app test partitioning covers every tests/*.test.mjs file exactly once across Linux, Windows-native, and Electron shards', () => {
  const allFiles = fs
    .readdirSync(path.join(ROOT, 'tests'))
    .filter((name) => name.endsWith('.test.mjs'))
    .sort()
    .map((name) => `tests/${name}`);

  const buckets = partitionAppTests(ROOT);
  const linux = buckets['linux-unit'];
  const windowsNative = selectWindowsNative(buckets);
  const shards = [1, 2, 3].map((shard) => selectWindowsShard(buckets, shard, 3));

  const seen = new Map();
  const record = (label, files) => {
    for (const file of files) {
      assert.ok(!seen.has(file), `${file} assigned twice: ${seen.get(file)} and ${label}`);
      seen.set(file, label);
    }
  };

  record('linux-unit', linux);
  record('windows-native', windowsNative);
  shards.forEach((entry, idx) => {
    assert.deepEqual(entry.nativeTests, []);
    record(`windows-shard-${idx + 1}-electron`, entry.electronTests);
  });

  assert.deepEqual([...seen.keys()].sort(), allFiles);
  assert.ok(linux.length > 400, `expected >400 headless unit test files on Linux, got ${linux.length}`);

  // Pure CI contract tests must stay in linux-unit instead of Electron shards.
  assert.ok(linux.includes('tests/ci-app-test-partition.test.mjs'));
  assert.ok(linux.includes('tests/ci-path-rebalance.test.mjs'));
  assert.ok(linux.includes('tests/mac-ci-speedups.test.mjs'));

  // All Windows-native and daemon-launching suites run in the dedicated windows-native bucket.
  for (const file of [
    'tests/desktop-win-logon-task.test.mjs',
    'tests/ssh-windows-attach.test.mjs',
    'tests/package-win.test.mjs',
    'tests/desktop-updater.test.mjs',
    'tests/desktop-provenance.test.mjs',
    'tests/nightly-windows-release.test.mjs',
  ]) {
    assert.ok(windowsNative.includes(file), `${file} must be in windows-native`);
  }

  // The native fixture smoke check runs first on shard 1, and all 3 Electron shards are balanced.
  assert.equal(shards[0].electronTests[0], 'tests/electron-fixture-environment.test.mjs');
  const lengths = shards.map((s) => s.electronTests.length);
  assert.ok(
    Math.max(...lengths) - Math.min(...lengths) <= 1,
    `expected balanced Electron shards, got ${lengths.join('/')}`,
  );

  // Indirect Electron suites (e.g. appearance-app) must never slip onto headless Linux.
  for (const file of [
    'tests/appearance-apply-flow.test.mjs',
    'tests/desktop-code-review.test.mjs',
    'tests/desktop-menu.test.mjs',
    'tests/electron-fixture-environment.test.mjs',
  ]) {
    assert.ok(!linux.includes(file), `${file} requires Electron and must not run in linux-unit`);
  }
});

test('daemon.yml defers Linux arm64 and release builds on PRs, isolates Rust builds in test-windows-native, and keeps Electron shards Rust-free', () => {
  const parsed = yaml.load(read('.github/workflows/daemon.yml'));

  assert.equal(
    parsed.concurrency?.group,
    '${{ github.workflow }}-${{ github.event.pull_request.number || github.ref }}',
  );
  assert.equal(parsed.concurrency?.['cancel-in-progress'], "${{ github.event_name == 'pull_request' }}");

  assert.equal(
    parsed.jobs.build.if,
    "github.event_name != 'pull_request' && needs.changes.outputs.rust == 'true'",
  );

  const winNative = parsed.jobs['test-windows-native'];
  assert.equal(winNative.if, "needs.changes.outputs.windows_native == 'true'");
  assert.ok(winNative.steps.some((s) => s.uses?.startsWith('dtolnay/rust-toolchain@')));
  assert.ok(winNative.steps.some((s) => typeof s.run === 'string' && s.run.includes('cargo build --locked -p apex-daemon')));
  assert.ok(winNative.steps.some((s) => typeof s.run === 'string' && s.run.includes('--bucket windows-native')));

  const winApp = parsed.jobs['test-windows-app'];
  assert.equal(winApp.if, "needs.changes.outputs.windows_electron == 'true'");
  assert.deepEqual(winApp.strategy.matrix.shard, [1, 2, 3]);
  const rustSteps = winApp.steps.filter((s) =>
    s.uses?.startsWith('dtolnay/rust-toolchain@') ||
    s.uses?.startsWith('Swatinem/rust-cache@') ||
    (typeof s.run === 'string' && s.run.includes('cargo build')),
  );
  assert.equal(rustSteps.length, 0, 'Electron shards should not install or compile Rust');
});
