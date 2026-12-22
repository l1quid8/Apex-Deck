import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import yaml from 'js-yaml';
import {
  classifyDaemonChanges,
  classifyIphoneChanges,
  detectMergeConflict,
} from '../scripts/ci-changes.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const read = (rel) => fs.readFileSync(path.join(ROOT, rel), 'utf8');

function git(cwd, args) {
  const res = spawnSync('git', args, { cwd, encoding: 'utf8' });
  assert.equal(res.status, 0, `git ${args.join(' ')} failed: ${res.stderr || res.stdout}`);
  return res.stdout.trim();
}

test('docs, Android, iPhone, and apex-cli PRs skip heavy Windows Electron and Rust/Mac daemon jobs', () => {
  for (const files of [
    ['docs/superpowers/plans/example.md', 'README.md', 'SPEC.md'],
    ['android/app/build.gradle.kts', 'scripts/build-iroh-mobile-android.sh'],
    ['iphone/App/App/AppDelegate.swift', 'scripts/iphone-dev-hmr.mjs'],
    ['crates/apex-cli/src/main.rs'],
    ['tests/read-aloud-settings.test.mjs'],
  ]) {
    const res = classifyDaemonChanges(files, { event: 'pull_request', rootDir: ROOT });
    assert.equal(res.conflicted, false);
    assert.equal(res.app_unit, true, `${files} should still run fast Ubuntu unit/typecheck`);
    assert.equal(res.rust, false, `${files} should skip Rust host`);
    assert.equal(res.daemon, false, `${files} should skip daemon`);
    assert.equal(res.preview, false, `${files} should skip preview`);
    assert.equal(res.mobile, false, `${files} should skip mobile`);
    assert.equal(res.updater, false, `${files} should skip updater`);
    assert.equal(res.windows_ipc, false, `${files} should skip windows_ipc`);
    assert.equal(res.protocol, false, `${files} should skip protocol-types`);
    assert.equal(res.windows_native, false, `${files} should skip windows_native`);
    assert.equal(res.windows_electron, false, `${files} should skip windows_electron`);
    assert.equal(res.pick_mac, false, `${files} should skip pick-runner`);
    assert.deepEqual(res.test_matrix, []);
  }
});

test('artifacts and screenshots PRs skip even test-app-unit', () => {
  const res = classifyDaemonChanges(['artifacts/demo.png', 'screenshots/view.png'], {
    event: 'pull_request',
    rootDir: ROOT,
  });
  assert.equal(res.app_unit, false);
  assert.equal(res.windows_electron, false);
  assert.equal(res.windows_native, false);
  assert.deepEqual(res.test_matrix, []);
});

test('Swift / ApexDriver PRs run only macOS preview + Ubuntu unit tests unless proposals.json changes', () => {
  for (const file of [
    'apex-driver/Sources/ApexDriverApp/RuntimeSocket.swift',
    'computer-helper/spike/Sources/SpikeApp/TurnRegistry.swift',
    'docs/apexdriver/fixtures/c3-host-lines.jsonl',
  ]) {
    const res = classifyDaemonChanges([file], { event: 'pull_request', rootDir: ROOT });
    assert.equal(res.preview, true, `${file} must run macOS preview`);
    assert.equal(res.app_unit, true);
    assert.equal(res.rust, false, `${file} should not trigger Rust host suites`);
    assert.equal(res.daemon, false);
    assert.equal(res.mobile, false);
    assert.equal(res.windows_electron, false);
    assert.equal(res.windows_native, false);
    assert.equal(res.pick_mac, false, 'PR preview uses hosted macos-latest without pick-runner');
    assert.deepEqual(res.test_matrix, [{ os: 'macos-latest', suite: 'preview' }]);
  }

  for (const file of [
    'docs/apexdriver/fixtures/proposals.json',
    'computer-helper/spike/Tests/SpikeCoreTests/Fixtures/proposals.json',
  ]) {
    const res = classifyDaemonChanges([file], { event: 'pull_request', rootDir: ROOT });
    assert.equal(res.rust, true, `${file} is embedded in apex-core and must trigger Rust host tests`);
    assert.equal(res.preview, true);
  }
});

test('iroh-mobile, apex-pairing, and voice-sidecar PRs run only their affected daemon/mobile suites', () => {
  for (const file of ['crates/iroh-mobile/src/lib.rs', 'crates/apex-pairing/src/lib.rs']) {
    const res = classifyDaemonChanges([file], { event: 'pull_request', rootDir: ROOT });
    assert.equal(res.daemon, true);
    assert.equal(res.mobile, true);
    assert.equal(res.rust, false);
    assert.equal(res.preview, false);
    assert.equal(res.windows_ipc, false);
    assert.equal(res.windows_electron, false);
    assert.equal(res.windows_native, false);
    assert.equal(res.pick_mac, false);
    assert.deepEqual(res.test_matrix, [
      { os: 'ubuntu-22.04', suite: 'daemon' },
      { os: 'macos-latest', suite: 'daemon' },
      { os: 'macos-latest', suite: 'mobile' },
    ]);
  }

  const voice = classifyDaemonChanges(['voice-sidecar/voice_sidecar/server.py'], {
    event: 'pull_request',
    rootDir: ROOT,
  });
  assert.equal(voice.daemon, true);
  assert.equal(voice.windows_native, true);
  assert.equal(voice.rust, false);
  assert.equal(voice.preview, false);
  assert.equal(voice.mobile, false);
  assert.equal(voice.windows_electron, false);
  assert.deepEqual(voice.test_matrix, [
    { os: 'ubuntu-22.04', suite: 'daemon' },
    { os: 'macos-latest', suite: 'daemon' },
  ]);
});

test('pure Desktop UI PRs run Ubuntu unit tests + balanced Electron shards with zero Rust jobs', () => {
  const res = classifyDaemonChanges(['src/ChatPane.tsx', 'branding/icon.svg'], {
    event: 'pull_request',
    rootDir: ROOT,
  });
  assert.equal(res.app_unit, true);
  assert.equal(res.windows_electron, true);
  assert.equal(res.windows_native, false);
  assert.equal(res.protocol, false);
  assert.equal(res.rust, false);
  assert.equal(res.daemon, false);
  assert.equal(res.pick_mac, false);
  assert.deepEqual(res.test_matrix, []);
});

test('cross-directory UI/iPhone/IPC/protocol edge cases keep full coverage', () => {
  const scene = classifyDaemonChanges(['iphone/App/App/SceneDelegate.swift'], {
    event: 'pull_request',
    rootDir: ROOT,
  });
  assert.equal(scene.windows_electron, true, 'SceneDelegate.swift is checked by electron-embed-security');

  const proto = classifyDaemonChanges(['src/generated/protocol.ts'], {
    event: 'pull_request',
    rootDir: ROOT,
  });
  assert.equal(proto.protocol, true);
  assert.equal(proto.windows_electron, true);
  assert.equal(proto.windows_native, true);
  assert.equal(proto.rust, false);

  const sshBootstrap = classifyDaemonChanges(['src/phone/desktopSshBootstrap.ts'], {
    event: 'pull_request',
    rootDir: ROOT,
  });
  assert.equal(sshBootstrap.windows_native, true);
  assert.equal(sshBootstrap.windows_electron, true);

  const coreRust = classifyDaemonChanges(['crates/apex-host/src/host.rs'], {
    event: 'pull_request',
    rootDir: ROOT,
  });
  assert.equal(coreRust.rust, true);
  assert.equal(coreRust.protocol, true);
  assert.equal(coreRust.windows_native, true);
  assert.equal(coreRust.windows_electron, false, 'pure core Rust PR skips 3 Windows Electron shards');
  assert.equal(coreRust.windows_ipc, false, 'non-IPC Rust change skips apex-ipc-check');

  for (const ipcFile of [
    'crates/apex-ipc-check/src/lib.rs',
    'crates/apex-daemon/src/ipc.rs',
    'crates/apex-daemon/src/files.rs',
    'crates/apex-host/src/private_data.rs',
    'crates/apex-host/src/lock.rs',
  ]) {
    const res = classifyDaemonChanges([ipcFile], { event: 'pull_request', rootDir: ROOT });
    assert.equal(res.windows_ipc, true, `${ipcFile} must run test-windows-ipc`);
  }

  // Test files route according to partition-app-tests.mjs classification.
  assert.equal(
    classifyDaemonChanges(['tests/appearance-apply-flow.test.mjs'], { event: 'pull_request', rootDir: ROOT }).windows_electron,
    true,
  );
  assert.equal(
    classifyDaemonChanges(['tests/package-win.test.mjs'], { event: 'pull_request', rootDir: ROOT }).windows_native,
    true,
  );
  assert.equal(
    classifyDaemonChanges(['tests/package-win.test.mjs'], { event: 'pull_request', rootDir: ROOT }).windows_electron,
    false,
  );
  const deletedTest = classifyDaemonChanges(['tests/deleted-nonexistent.test.mjs'], {
    event: 'pull_request',
    rootDir: ROOT,
  });
  assert.equal(deletedTest.windows_native, true);
  assert.equal(deletedTest.windows_electron, true);

  // Unknown root files fail safe and trigger Electron + unit checks.
  const unknown = classifyDaemonChanges(['new-root-config.json'], { event: 'pull_request', rootDir: ROOT });
  assert.equal(unknown.app_unit, true);
  assert.equal(unknown.windows_electron, true);

  // Editing scripts/ci-changes.mjs exercises everything.
  const selfEdit = classifyDaemonChanges(['scripts/ci-changes.mjs'], { event: 'pull_request', rootDir: ROOT });
  assert.equal(selfEdit.rust, true);
  assert.equal(selfEdit.windows_ipc, true);
  assert.equal(selfEdit.windows_native, true);
  assert.equal(selfEdit.windows_electron, true);
});

test('iphone-build path filter skips non-phone PRs and catches phone build/config dependencies', () => {
  assert.equal(classifyIphoneChanges(['src/ChatPane.tsx', 'docs/foo.md']).phone, false);
  // Deliberately not self-gating so workflow fixes can land when Mac runners are scarce.
  assert.equal(classifyIphoneChanges(['.github/workflows/iphone-build.yml']).phone, false);
  for (const file of [
    'iphone/App/App/AppDelegate.swift',
    'src/phone/PhoneApp.tsx',
    'crates/iroh-mobile/src/lib.rs',
    'tests/phone-computer-use.test.mjs',
    'tests/helpers/electron-test.mjs',
    'desktop/generated-ui/frame-content.mjs',
    'phone.html',
    'capacitor.config.json',
    'scripts/ci-changes.mjs',
  ]) {
    assert.equal(classifyIphoneChanges([file]).phone, true, `${file} must trigger iPhone build`);
  }
  assert.deepEqual(classifyIphoneChanges(['iphone/App/App/AppDelegate.swift'], { conflicted: true }), {
    conflicted: true,
    phone: false,
  });
});

test('detectMergeConflict identifies clean vs conflicted branches using git merge-tree and conflicted PRs skip all heavy jobs', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'apex-ci-conflict-'));
  try {
    git(dir, ['init', '-b', 'main']);
    git(dir, ['config', 'user.email', 'ci-test@example.com']);
    git(dir, ['config', 'user.name', 'CI Test']);

    fs.writeFileSync(path.join(dir, 'shared.txt'), 'line 1\n');
    git(dir, ['add', 'shared.txt']);
    git(dir, ['commit', '-m', 'base']);

    // Clean feature branch (touches different file)
    git(dir, ['checkout', '-b', 'clean-pr']);
    fs.writeFileSync(path.join(dir, 'other.txt'), 'clean\n');
    git(dir, ['add', 'other.txt']);
    git(dir, ['commit', '-m', 'clean change']);
    const cleanHead = git(dir, ['rev-parse', 'HEAD']);

    // Conflicting feature branch (modifies shared.txt)
    git(dir, ['checkout', 'main']);
    git(dir, ['checkout', '-b', 'conflict-pr']);
    fs.writeFileSync(path.join(dir, 'shared.txt'), 'pr version\n');
    git(dir, ['add', 'shared.txt']);
    git(dir, ['commit', '-m', 'pr change']);
    const conflictHead = git(dir, ['rev-parse', 'HEAD']);

    // Advance main with a conflicting edit on shared.txt
    git(dir, ['checkout', 'main']);
    fs.writeFileSync(path.join(dir, 'shared.txt'), 'main version\n');
    git(dir, ['add', 'shared.txt']);
    git(dir, ['commit', '-m', 'main advance']);

    const cleanResult = detectMergeConflict({ baseRef: 'main', headSha: cleanHead, cwd: dir, skipFetch: true });
    assert.equal(cleanResult.conflicted, false);

    const conflictResult = detectMergeConflict({ baseRef: 'main', headSha: conflictHead, cwd: dir, skipFetch: true });
    assert.equal(conflictResult.conflicted, true);
    assert.ok(conflictResult.conflicts.some((line) => line.includes('shared.txt')));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }

  const daemonConflicted = classifyDaemonChanges(['crates/apex-host/src/host.rs', 'src/ChatPane.tsx'], {
    event: 'pull_request',
    rootDir: ROOT,
    conflicted: true,
  });
  assert.equal(daemonConflicted.conflicted, true);
  assert.equal(daemonConflicted.rust, false);
  assert.equal(daemonConflicted.app_unit, false);
  assert.equal(daemonConflicted.windows_native, false);
  assert.equal(daemonConflicted.windows_electron, false);
  assert.equal(daemonConflicted.pick_mac, false);
  assert.deepEqual(daemonConflicted.test_matrix, []);
});

test('workflows wire conflict fail-fast, skip idle pick-runner, and path-filter secondary main pushes', () => {
  const daemon = yaml.load(read('.github/workflows/daemon.yml'));
  assert.equal(daemon.jobs['versions-agree'].needs, 'changes');
  assert.equal(daemon.jobs['versions-agree'].if, "needs.changes.outputs.conflicted != 'true'");
  assert.equal(daemon.jobs['pick-runner'].needs, 'changes');
  assert.equal(daemon.jobs['pick-runner'].if, "needs.changes.outputs.pick_mac == 'true'");
  assert.equal(daemon.jobs['protocol-types'].if, "needs.changes.outputs.protocol == 'true'");
  assert.equal(daemon.jobs['test-windows-ipc'].if, "needs.changes.outputs.windows_ipc == 'true'");
  assert.equal(daemon.jobs['test-windows-daemon'].if, "needs.changes.outputs.daemon == 'true'");
  assert.equal(daemon.jobs['test-app-unit'].if, "needs.changes.outputs.app_unit == 'true'");
  assert.equal(daemon.jobs['test-windows-native'].if, "needs.changes.outputs.windows_native == 'true'");
  assert.equal(daemon.jobs['test-windows-app'].if, "needs.changes.outputs.windows_electron == 'true'");
  assert.match(daemon.jobs.test.if, /needs\.pick-runner\.result == 'skipped'/);
  assert.ok(
    daemon.jobs['all-checks-passed'].steps.some(
      (s) => s.if === "needs.changes.outputs.conflicted == 'true'" && s.run?.includes('exit 1'),
    ),
    'all-checks-passed must fail fast when conflicted == true',
  );

  const iphone = yaml.load(read('.github/workflows/iphone-build.yml'));
  assert.equal(iphone.jobs['pick-runner'].needs, 'changes');
  assert.equal(iphone.jobs['pick-runner'].if, "needs.changes.outputs.phone == 'true'");
  assert.match(iphone.jobs.changes.steps.find((s) => s.id === 'filter')?.run ?? '', /scripts\/ci-changes\.mjs --workflow iphone/);

  const retry = yaml.load(read('.github/workflows/ci-retry.yml'));
  assert.equal(retry.permissions['pull-requests'], 'read');
  const retryRun = retry.jobs.retry.steps[0].run;
  assert.match(retryRun, /mergeable_state/);
  assert.match(retryRun, /has merge conflicts/);

  for (const rel of [
    '.github/workflows/linux-appimage.yml',
    '.github/workflows/linux-installed.yml',
    '.github/workflows/windows-dll-safety.yml',
  ]) {
    const wf = yaml.load(read(rel));
    assert.ok(Array.isArray(wf.on.push.paths) && wf.on.push.paths.length > 0, `${rel} must path-filter push to main`);
    assert.equal(
      wf.concurrency?.['cancel-in-progress'],
      "${{ github.event_name == 'pull_request' }}",
      `${rel} should cancel in-progress PR runs only`,
    );
  }

  const dllSafety = yaml.load(read('.github/workflows/windows-dll-safety.yml'));
  assert.equal(dllSafety.jobs['native-ui-fixtures'], undefined, 'duplicate Electron test job removed');
  assert.ok(dllSafety.jobs['native-dll-boundary']);

  const cliWin = yaml.load(read('.github/workflows/cli-windows.yml'));
  assert.ok(cliWin.on.pull_request.paths.includes('shared/**'));
  assert.ok(cliWin.on.pull_request.paths.includes('tests/e2e/desktop-lifecycle-client.mjs'));
});
