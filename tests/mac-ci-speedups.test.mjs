import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import yaml from 'js-yaml';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const read = (rel) => fs.readFileSync(path.join(ROOT, rel), 'utf8');

function globToRegExp(glob) {
  return new RegExp(
    '^' +
      glob
        .replace(/[.+^${}()|[\]\\]/g, '\\$&')
        .replace(/\*/g, '.*')
        .replace(/\?/g, '.') +
      '$',
  );
}

function extractCasePatterns(script, marker) {
  const blocks = script.split('case "$file" in').slice(1);
  const patterns = [];
  for (const raw of blocks) {
    const body = raw.split('esac')[0] ?? '';
    if (!body.includes(marker)) continue;
    for (const match of body.matchAll(/^\s*([^)\n]+)\)/gm)) {
      const globs = match[1].split('|').map((g) => g.trim()).filter(Boolean);
      patterns.push(...globs);
    }
  }
  return patterns;
}

test('pick-mac-runner overflows to GitHub-hosted when the self-hosted Mac is busy', () => {
  const text = read('.github/workflows/pick-mac-runner.yml');
  const parsed = yaml.load(text);
  const run = parsed.jobs.pick.steps[0].run;
  assert.match(run, /select\(\.status == "online" and any\(\.labels\[\]; \.name == "apex-mac"\)\)/);
  assert.match(run, /select\(\.busy == false\)/);
  assert.match(run, /overflowing to GitHub's runner/);
});

test('iphone-build cancels superseded PR runs and keeps caches local on self-hosted Macs', () => {
  const text = read('.github/workflows/iphone-build.yml');
  const parsed = yaml.load(text);

  assert.equal(
    parsed.concurrency?.group,
    '${{ github.workflow }}-${{ github.event.pull_request.number || github.ref }}',
  );
  assert.equal(parsed.concurrency?.['cancel-in-progress'], "${{ github.event_name == 'pull_request' }}");

  const steps = parsed.jobs.iphone.steps;
  const cachedNode = steps.find((s) => s.uses?.startsWith('actions/setup-node@') && s.with?.cache === 'npm');
  const localNode = steps.find((s) => s.uses?.startsWith('actions/setup-node@') && !s.with?.cache);
  assert.equal(cachedNode?.if, "runner.environment != 'self-hosted'");
  assert.equal(localNode?.if, "runner.environment == 'self-hosted'");

  const rustCache = steps.find((s) => s.uses?.startsWith('Swatinem/rust-cache@'));
  assert.equal(rustCache?.if, "runner.environment != 'self-hosted'");

  const localSetup = steps.find((s) => s.if === "runner.environment == 'self-hosted'" && typeof s.run === 'string');
  assert.match(localSetup?.run ?? '', /CARGO_TARGET_DIR=/);
  assert.match(localSetup?.run ?? '', /npm_config_cache=/);
});

test('nightly-macos skips cloud npm cache upload on self-hosted Macs', () => {
  const parsed = yaml.load(read('.github/workflows/nightly-macos.yml'));
  const steps = parsed.jobs['build-macos'].steps;
  const cachedNode = steps.find((s) => s.uses?.startsWith('actions/setup-node@') && s.with?.cache === 'npm');
  const localNode = steps.find((s) => s.uses?.startsWith('actions/setup-node@') && !s.with?.cache);
  assert.equal(cachedNode?.if, "runner.environment != 'self-hosted'");
  assert.equal(localNode?.if, "runner.environment == 'self-hosted'");

  const localSetup = steps.find((s) => s.if === "runner.environment == 'self-hosted'" && typeof s.run === 'string');
  assert.match(localSetup?.run ?? '', /npm_config_cache=/);
  // electron-builder.yml packages target/release/* directly from the workspace.
  assert.doesNotMatch(localSetup?.run ?? '', /CARGO_TARGET_DIR=/);
});

test('daemon.yml changes filter skips Rust/Mac on pure UI/Android/script PRs while preserving every cross-dir Rust/Swift/updater dependency', () => {
  const parsed = yaml.load(read('.github/workflows/daemon.yml'));
  const filterRun = parsed.jobs.changes.steps.find((s) => s.id === 'filter')?.run ?? '';

  const rustGlobs = extractCasePatterns(filterRun, 'rust=true');
  const updaterGlobs = extractCasePatterns(filterRun, 'updater=true');
  assert.ok(rustGlobs.length > 0);
  assert.ok(updaterGlobs.length > 0);

  const matchesRust = (file) => rustGlobs.some((g) => globToRegExp(g).test(file));
  const matchesUpdater = (file) => updaterGlobs.some((g) => globToRegExp(g).test(file));

  // Pure UI, Android, docs, and non-updater script/test PRs must not queue macOS Rust/Swift jobs.
  for (const file of [
    'src/ChatPane.tsx',
    'src/phone/PhoneApp.tsx',
    'android/app/build.gradle.kts',
    'tests/read-aloud-settings.test.mjs',
    'scripts/package-win.mjs',
    'docs/superpowers/plans/example.md',
  ]) {
    assert.ok(!matchesRust(file), `${file} should not trigger Rust/macOS tests`);
    assert.ok(!matchesUpdater(file), `${file} should not trigger Linux updater tests`);
  }

  // VPS updater script/test changes trigger updater without queuing macOS jobs.
  for (const file of [
    'scripts/vps_update.py',
    'scripts/vps_update_compat.py',
    'scripts/check-vps-candidate.py',
    'tests/test_vps_update.py',
    'tests/fixtures/vps-update/37c401e-routing.rs.txt',
  ]) {
    assert.ok(!matchesRust(file), `${file} should not trigger macOS Rust/Swift tests`);
    assert.ok(matchesUpdater(file), `${file} must trigger Linux updater tests`);
  }

  // Every Rust/Swift source and cross-directory embedded fixture must trigger full Rust/macOS tests.
  for (const file of [
    'crates/apex-host/src/host.rs',
    'crates/iroh-mobile/src/lib.rs',
    'apex-driver/Sources/ApexDriverApp/RuntimeSocket.swift',
    'computer-helper/spike/Sources/SpikeApp/TurnRegistry.swift',
    'shared/generated-ui-runtime.json',
    'voice-sidecar/voice_sidecar/server.py',
    'desktop/channels.json',
    'docs/apexdriver/fixtures/c3-host-lines.jsonl',
    'src/commandBackend.ts',
    'src/electronShell.ts',
    'src/mods/host.ts',
    'tests/linux-jail/probe.py',
    'tests/fixtures/assistant-handoff-replies.tsv',
    'tests/e2e/desktop-lifecycle-client.mjs',
    'Cargo.toml',
    'Cargo.lock',
    '.github/workflows/daemon.yml',
    '.github/workflows/pick-mac-runner.yml',
  ]) {
    assert.ok(matchesRust(file), `${file} must trigger Rust/macOS tests`);
    assert.ok(matchesUpdater(file), `${file} must also trigger Linux updater tests`);
  }

  // Dynamic test_matrix JSON in changes step parses cleanly: PRs omit Linux arm64
  // to stay under GitHub's concurrency cap but keep every macOS suite (host,
  // preview, daemon, mobile), while pushes to main also keep all 3 arm64 suites.
  const fullMatrices = [...filterRun.matchAll(/if \[ "\$rust" = "true" \]; then\s+test_matrix='([^']+)'/g)].map((m) => JSON.parse(m[1]));
  const updaterMatrices = [...filterRun.matchAll(/elif \[ "\$updater" = "true" \]; then\s+test_matrix='([^']+)'/g)].map((m) => JSON.parse(m[1]));
  assert.equal(fullMatrices.length, 2);
  assert.equal(updaterMatrices.length, 2);

  const [prFullMatrix, mainFullMatrix] = fullMatrices;
  const [prUpdaterMatrix, mainUpdaterMatrix] = updaterMatrices;
  assert.equal(prFullMatrix.length, 7);
  assert.ok(prFullMatrix.every((entry) => entry.os !== 'ubuntu-22.04-arm'), 'PRs defer Linux arm64 tests to main');
  assert.deepEqual(prFullMatrix.filter((entry) => entry.os === 'macos-latest').map((entry) => entry.suite), ['host', 'preview', 'daemon', 'mobile']);
  assert.equal(mainFullMatrix.length, 10);
  assert.equal(mainFullMatrix.filter((entry) => entry.os === 'ubuntu-22.04-arm').length, 3);
  assert.deepEqual(prUpdaterMatrix, [{ os: 'ubuntu-22.04', suite: 'updater' }]);
  assert.deepEqual(mainUpdaterMatrix, [
    { os: 'ubuntu-22.04', suite: 'updater' },
    { os: 'ubuntu-22.04-arm', suite: 'updater' },
  ]);
});

test('daemon.yml persists Cargo and Swift build caches locally on self-hosted Macs and skips cloud rust-cache', () => {
  const parsed = yaml.load(read('.github/workflows/daemon.yml'));
  const steps = parsed.jobs.test.steps;

  const rustCache = steps.find((s) => s.uses?.startsWith('Swatinem/rust-cache@'));
  assert.equal(rustCache?.if, "runner.environment != 'self-hosted'");

  const localSetup = steps.find((s) => s.if === "runner.environment == 'self-hosted'" && typeof s.run === 'string');
  assert.match(localSetup?.run ?? '', /CARGO_TARGET_DIR=/);
  assert.match(localSetup?.run ?? '', /SWIFT_SCRATCH_BASE=/);

  const mobileStep = steps.find((s) => s.if === "matrix.suite == 'mobile'");
  assert.match(mobileStep?.run ?? '', /CARGO_TARGET_DIR="\$\{CARGO_TARGET_DIR:-target\}"/);

  const swiftSteps = steps.filter((s) => typeof s.run === 'string' && s.run.includes('swift test'));
  assert.equal(swiftSteps.length, 2);
  for (const step of swiftSteps) {
    assert.equal(step.if, "runner.os == 'macOS' && matrix.suite == 'preview'");
  }
  const combinedSwift = swiftSteps.map((s) => s.run).join('\n');
  assert.match(combinedSwift, /--scratch-path "\$SWIFT_SCRATCH_BASE\/computer-helper-spike"/);
  assert.match(combinedSwift, /--scratch-path "\$SWIFT_SCRATCH_BASE\/apex-driver"/);
  assert.match(combinedSwift, /--scratch-path "\$SWIFT_SCRATCH_BASE\/computer-helper-spike-preview"/);
});

test('iPhone build script and fixture test honor CARGO_TARGET_DIR', () => {
  const buildScript = read('scripts/build-iroh-mobile.sh');
  assert.match(buildScript, /target_dir="\$\{CARGO_TARGET_DIR:-crates\/iroh-mobile\/target\}"/);
  assert.match(buildScript, /"\$target_dir\/aarch64-apple-ios\/release\/libapex_remote\.a"/);
  assert.match(buildScript, /"\$target_dir\/aarch64-apple-ios-sim\/release\/libapex_remote\.a"/);

  const fixtureTest = read('tests/phone-computer-use.test.mjs');
  assert.match(fixtureTest, /process\.env\.CARGO_TARGET_DIR/);
});
