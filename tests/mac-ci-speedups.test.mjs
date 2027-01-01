import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import yaml from 'js-yaml';
import { classifyDaemonChanges } from '../scripts/ci-changes.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const read = (rel) => fs.readFileSync(path.join(ROOT, rel), 'utf8');

test('pick-mac-runner overflows to GitHub-hosted when the self-hosted Mac is busy', () => {
  const text = read('.github/workflows/pick-mac-runner.yml');
  const parsed = yaml.load(text);
  const step = parsed.jobs.pick.steps[0];
  const run = step.run;
  assert.equal(step.env.RUN_ATTEMPT, '${{ github.run_attempt }}');
  assert.match(run, /elif \[ "\$\{RUN_ATTEMPT:-1\}" -gt 1 \]; then\s+pick "\$hosted"/);
  assert.match(run, /select\(\.status == "online" and any\(\.labels\[\]; \.name == "apex-mac"\)\)/);
  assert.match(run, /select\(\.busy == false\)/);
  assert.match(run, /overflowing to GitHub's runner/);
});

test('Mac workflows stay Mac-first on attempt 1 and fall back to GitHub-hosted on retries even for failed-job reruns', () => {
  const iphone = yaml.load(read('.github/workflows/iphone-build.yml'));
  assert.equal(
    iphone.jobs.build['runs-on'],
    "${{ github.run_attempt != '1' && 'macos-latest' || fromJSON(needs.pick-runner.outputs.runner) }}",
  );

  const daemon = yaml.load(read('.github/workflows/daemon.yml'));
  assert.equal(
    daemon.jobs.test['runs-on'],
    "${{ matrix.os == 'macos-latest' && github.run_attempt == '1' && (github.event_name != 'pull_request' || matrix.suite == 'host') && fromJSON(needs.pick-runner.outputs.runner) || matrix.os }}",
  );

  const nightly = yaml.load(read('.github/workflows/nightly-macos.yml'));
  assert.equal(
    nightly.jobs['build-macos']['runs-on'],
    "${{ github.run_attempt != '1' && 'macos-15' || fromJSON(needs.pick-runner.outputs.runner) }}",
  );
});

test('iphone-build cancels superseded PR runs and keeps caches local on self-hosted Macs', () => {
  const text = read('.github/workflows/iphone-build.yml');
  const parsed = yaml.load(text);

  assert.equal(
    parsed.concurrency?.group,
    '${{ github.workflow }}-${{ github.event.pull_request.number || github.ref }}',
  );
  assert.equal(parsed.concurrency?.['cancel-in-progress'], "${{ github.event_name == 'pull_request' }}");

  const steps = parsed.jobs.build.steps;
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

test('only the hosted Mac runs the phone Electron fixture, in parallel with the picked Mac', () => {
  const { jobs } = yaml.load(read('.github/workflows/iphone-build.yml'));
  const { electron, build } = jobs;
  assert.equal(electron.needs, 'changes');
  assert.equal(electron['runs-on'], 'macos-latest');
  assert.deepEqual(build.needs, ['changes', 'pick-runner']);
  assert.equal(
    build['runs-on'],
    "${{ github.run_attempt != '1' && 'macos-latest' || fromJSON(needs.pick-runner.outputs.runner) }}",
  );
  for (const job of [electron, build]) assert.equal(job.if, "needs.changes.outputs.phone == 'true'");

  const commands = (job) => job.steps.map((step) => step.run).join('\n');
  const hosted = commands(electron);
  assert.match(hosted, /npm ci/);
  assert.match(hosted, /cargo build --locked .*--bin apex-daemon-fixture\s+node .*--test tests\/phone-computer-use\.test\.mjs/);
  assert.doesNotMatch(commands(build), /apex-daemon-fixture|phone-computer-use/);
  assert.match(commands(build), /--test tests\/phone-share-inbox\.test\.mjs/);
});

test('required iphone check rejects failed and unexpectedly skipped jobs', { skip: process.platform === 'win32' }, () => {
  const { iphone, ...dependencies } = yaml.load(read('.github/workflows/iphone-build.yml')).jobs;
  assert.equal(iphone.name ?? 'iphone', 'iphone');
  assert.equal(iphone.if, 'always()');
  assert.deepEqual([...iphone.needs].sort(), Object.keys(dependencies).sort());
  const [check] = iphone.steps;
  assert.deepEqual(check.env, {
    CHANGES: '${{ needs.changes.result }}',
    PHONE: '${{ needs.changes.outputs.phone }}',
    PICKER: '${{ needs.pick-runner.result }}',
    ELECTRON: '${{ needs.electron.result }}',
    BUILD: '${{ needs.build.result }}',
  });
  const ready = { CHANGES: 'success', PHONE: 'true', PICKER: 'success', ELECTRON: 'success', BUILD: 'success' };
  const unrelated = { ...ready, PHONE: 'false', PICKER: 'skipped', ELECTRON: 'skipped', BUILD: 'skipped' };
  const status = (env) => spawnSync('bash', ['-e', '-c', check.run], { env }).status;
  assert.equal(status(ready), 0);
  assert.equal(status(unrelated), 0);
  assert.equal(status({ ...unrelated, CHANGES: 'failure' }), 1);
  assert.equal(status({ ...unrelated, PHONE: '' }), 1);
  assert.equal(status({ ...unrelated, PHONE: 'true' }), 1);
  for (const job of ['PICKER', 'ELECTRON', 'BUILD']) {
    for (const result of ['failure', 'cancelled', 'skipped']) {
      assert.equal(status({ ...ready, [job]: result }), 1, `${job} ${result}`);
    }
  }
});

test('iphone-build discards Xcode build data left by an interrupted run', () => {
  const { steps } = yaml.load(read('.github/workflows/iphone-build.yml')).jobs.build;
  const indexOf = (name) => steps.findIndex((s) => s.name?.startsWith(name));
  const discard = indexOf('Discard Xcode build data');
  const complete = indexOf('Mark Xcode build data as complete');
  const builds = steps.flatMap((s, i) => (s.run?.includes('xcodebuild build') ? [i] : []));

  assert.equal(builds.length, 2);
  assert.ok(discard >= 0 && discard < builds[0], 'stale data must go before the first build');
  assert.ok(complete > builds[1], 'data is complete only after both builds');
  for (const i of builds) assert.match(steps[i].run, /-derivedDataPath "\$RUNNER_TOOL_CACHE\/iphone-derived-data"/);

  assert.match(steps[discard].run, /if \[ -e "\$marker" \]; then\s+rm -rf "\$derived_data"\s+fi/);
  assert.match(steps[discard].run, /touch "\$marker"/);
  assert.match(steps[complete].run, /iphone-derived-data\.in-progress/);
  // An `if` such as always() would clear the marker after a failed or cancelled build.
  assert.equal(steps[complete].if, undefined);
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
  assert.match(filterRun, /node scripts\/ci-changes\.mjs --workflow daemon/);

  // Pure UI, Android, docs, and non-updater script/test PRs must not queue macOS Rust/Swift jobs.
  for (const file of [
    'src/ChatPane.tsx',
    'src/phone/PhoneApp.tsx',
    'android/app/build.gradle.kts',
    'tests/read-aloud-settings.test.mjs',
    'scripts/package-win.mjs',
    'docs/superpowers/plans/example.md',
  ]) {
    const res = classifyDaemonChanges([file], { event: 'pull_request', rootDir: ROOT });
    assert.equal(res.rust, false, `${file} should not trigger Rust host tests`);
    assert.equal(res.preview, false, `${file} should not trigger macOS preview tests`);
    assert.equal(res.updater, false, `${file} should not trigger Linux updater tests`);
    assert.deepEqual(res.test_matrix, [], `${file} should not schedule Rust/macOS/updater matrix jobs`);
    assert.equal(res.pick_mac, false, `${file} should skip pick-runner`);
  }

  // VPS updater script/test changes trigger updater without queuing macOS jobs.
  for (const file of [
    'scripts/vps_update.py',
    'scripts/vps_update_compat.py',
    'scripts/check-vps-candidate.py',
    'tests/test_vps_update.py',
    'tests/fixtures/vps-update/37c401e-routing.rs.txt',
  ]) {
    const pr = classifyDaemonChanges([file], { event: 'pull_request', rootDir: ROOT });
    assert.equal(pr.rust, false, `${file} should not trigger macOS Rust/Swift tests`);
    assert.equal(pr.updater, true, `${file} must trigger Linux updater tests`);
    assert.equal(pr.pick_mac, false, `${file} should skip pick-runner`);
    assert.deepEqual(pr.test_matrix, [{ os: 'ubuntu-22.04', suite: 'updater' }]);
  }

  // Every core Rust source and cross-directory embedded fixture must trigger full Rust/macOS tests.
  for (const file of [
    'crates/apex-host/src/host.rs',
    'shared/generated-ui-runtime.json',
    'desktop/channels.json',
    'docs/apexdriver/fixtures/proposals.json',
    'computer-helper/spike/Tests/SpikeCoreTests/Fixtures/proposals.json',
    'src/commandBackend.ts',
    'src/electronShell.ts',
    'src/mods/host.ts',
    'tests/linux-jail/probe.py',
    'tests/fixtures/assistant-handoff-replies.tsv',
    'Cargo.toml',
    'Cargo.lock',
    '.github/workflows/daemon.yml',
  ]) {
    const res = classifyDaemonChanges([file], { event: 'pull_request', rootDir: ROOT });
    assert.equal(res.rust, true, `${file} must trigger Rust/macOS tests`);
    assert.equal(res.updater, true, `${file} must also trigger Linux updater tests`);
    assert.equal(res.pick_mac, true, `${file} must run pick-runner for macOS host`);
    assert.equal(res.test_matrix.length, 7);
    assert.ok(res.test_matrix.every((entry) => entry.os !== 'ubuntu-22.04-arm'), 'PRs defer Linux arm64 tests to main');
    assert.deepEqual(
      res.test_matrix.filter((entry) => entry.os === 'macos-latest').map((entry) => entry.suite),
      ['host', 'preview', 'daemon', 'mobile'],
    );
  }

  // Pushes to main run all 10 matrix entries including all 3 Linux arm64 suites.
  const mainRun = classifyDaemonChanges(null, { event: 'push', rootDir: ROOT });
  assert.equal(mainRun.test_matrix.length, 10);
  assert.equal(mainRun.test_matrix.filter((entry) => entry.os === 'ubuntu-22.04-arm').length, 3);
  assert.equal(mainRun.pick_mac, true);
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
  assert.equal(swiftSteps.length, 3);
  for (const step of swiftSteps) {
    assert.equal(step.if, "runner.os == 'macOS' && matrix.suite == 'preview'");
  }
  const combinedSwift = swiftSteps.map((s) => s.run).join('\n');
  assert.match(combinedSwift, /--scratch-path "\$SWIFT_SCRATCH_BASE\/computer-helper-spike"/);
  assert.match(combinedSwift, /--scratch-path "\$SWIFT_SCRATCH_BASE\/apex-driver"/);
  assert.match(combinedSwift, /--scratch-path "\$SWIFT_SCRATCH_BASE\/computer-helper-spike-preview"/);
  assert.match(combinedSwift, /scratch="\$\{SWIFT_SCRATCH_BASE:-/);
});

test('iPhone build script and fixture test honor CARGO_TARGET_DIR', () => {
  const buildScript = read('scripts/build-iroh-mobile.sh');
  assert.match(buildScript, /target_dir="\$\{CARGO_TARGET_DIR:-crates\/iroh-mobile\/target\}"/);
  assert.match(buildScript, /"\$target_dir\/aarch64-apple-ios\/release\/libapex_remote\.a"/);
  assert.match(buildScript, /"\$target_dir\/aarch64-apple-ios-sim\/release\/libapex_remote\.a"/);

  const fixtureTest = read('tests/phone-computer-use.test.mjs');
  assert.match(fixtureTest, /process\.env\.CARGO_TARGET_DIR/);
});
