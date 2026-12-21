import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import yaml from 'js-yaml';
import { partitionAppTests, selectWindowsShard } from '../scripts/partition-app-tests.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const read = (rel) => fs.readFileSync(path.join(ROOT, rel), 'utf8');

test('app test partitioning covers every tests/*.test.mjs file exactly once across Linux and Windows shards', () => {
  const allFiles = fs
    .readdirSync(path.join(ROOT, 'tests'))
    .filter((name) => name.endsWith('.test.mjs'))
    .sort()
    .map((name) => `tests/${name}`);

  const buckets = partitionAppTests(ROOT);
  const linux = buckets['linux-unit'];
  const shards = [1, 2, 3].map((shard) => selectWindowsShard(buckets, shard, 3));

  const seen = new Map();
  const record = (label, files) => {
    for (const file of files) {
      assert.ok(!seen.has(file), `${file} assigned twice: ${seen.get(file)} and ${label}`);
      seen.set(file, label);
    }
  };

  record('linux-unit', linux);
  shards.forEach((entry, idx) => {
    record(`windows-shard-${idx + 1}-native`, entry.nativeTests);
    record(`windows-shard-${idx + 1}-electron`, entry.electronTests);
  });

  assert.deepEqual([...seen.keys()].sort(), allFiles);
  assert.ok(linux.length > 400, `expected >400 headless unit test files on Linux, got ${linux.length}`);

  // All Windows-native and daemon-launching suites run on shard 1 (the only
  // shard that compiles apex-daemon).
  assert.ok(shards[0].nativeTests.includes('tests/desktop-win-logon-task.test.mjs'));
  assert.ok(shards[0].nativeTests.includes('tests/ssh-windows-attach.test.mjs'));
  assert.ok(shards[0].nativeTests.includes('tests/desktop-updater.test.mjs'));
  assert.ok(shards[0].nativeTests.includes('tests/desktop-provenance.test.mjs'));
  assert.ok(shards[0].nativeTests.includes('tests/nightly-windows-release.test.mjs'));
  assert.deepEqual(shards[1].nativeTests, []);
  assert.deepEqual(shards[2].nativeTests, []);

  // The native fixture smoke check runs first on shard 1, and shard 1 gets fewer
  // Electron suites to offset compiling apex-daemon.
  assert.equal(shards[0].electronTests[0], 'tests/electron-fixture-environment.test.mjs');
  assert.ok(shards[0].electronTests.length < shards[1].electronTests.length);
  assert.ok(shards[0].electronTests.length < shards[2].electronTests.length);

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

test('daemon.yml defers Linux arm64 and release builds on PRs, cancels superseded runs, and compiles apex-daemon only on Windows shard 1', () => {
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

  const winApp = parsed.jobs['test-windows-app'];
  assert.deepEqual(winApp.strategy.matrix.shard, [1, 2, 3]);
  const rustSteps = winApp.steps.filter((s) =>
    s.uses?.startsWith('dtolnay/rust-toolchain@') ||
    s.uses?.startsWith('Swatinem/rust-cache@') ||
    (typeof s.run === 'string' && s.run.includes('cargo build --locked -p apex-daemon')),
  );
  assert.equal(rustSteps.length, 3);
  for (const step of rustSteps) {
    assert.equal(step.if, 'matrix.shard == 1', `expected shard-1 guard on ${step.name ?? step.uses}`);
  }
});
