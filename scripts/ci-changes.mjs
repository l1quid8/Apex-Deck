#!/usr/bin/env node
// Decides which CI jobs run for a pull request or push based on the exact
// changed files, and fails fast when a pull request has merge conflicts with
// its live base branch so conflicting PRs never waste runner time or slots.
//
// Usage:
//   node scripts/ci-changes.mjs --workflow <daemon|iphone|android> [--github-output PATH]

import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { classifyAppTest } from './partition-app-tests.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

const IPC_CHECK_FILES = new Set([
  'crates/apex-daemon/src/ipc.rs',
  'crates/apex-daemon/src/files.rs',
  'crates/apex-host/src/private_data.rs',
  'crates/apex-host/src/lock.rs',
]);

const RUST_EMBEDDED_SRC = new Set([
  'src/commandBackend.ts',
  'src/electronShell.ts',
  'src/mods/host.ts',
]);

const PROPOSAL_FIXTURES = new Set([
  'docs/apexdriver/fixtures/proposals.json',
  'computer-helper/spike/Tests/SpikeCoreTests/Fixtures/proposals.json',
]);

const CORE_RUST_PREFIXES = [
  'crates/apex-core/',
  'crates/apex-adapters/',
  'crates/apex-host/',
  'crates/apex-provenance/',
  'crates/apex-daemon/',
];

const WINDOWS_NATIVE_WORKFLOWS = new Set([
  '.github/workflows/windows-installer.yml',
  '.github/workflows/nightly-windows.yml',
]);

const UNIT_ONLY_ROOT_FILES = new Set([
  'AGENTS.md',
  'README.md',
  'SPEC.md',
  'LICENSE',
  '.gitignore',
  '.gitattributes',
  'capacitor.config.json',
]);

const UNIT_ONLY_PREFIXES = [
  'docs/',
  'mockups/',
  'apexagent-mockup/',
  'android/',
  'ios/',
  'iphone/',
  'npm/',
  'packaging/',
  '.github/',
];

function runGit(args, cwd = ROOT) {
  return spawnSync('git', args, { cwd, encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 });
}

/**
 * Checks whether merging `headSha` into the live `baseRef` would conflict.
 * Returns `conflicted: true` ONLY on git merge-tree's exact conflict exit code (1),
 * failing open on fetch/git errors so a healthy PR is never falsely blocked.
 */
export function detectMergeConflict({ baseRef, headSha, cwd = ROOT, skipFetch = false } = {}) {
  if (!baseRef || !headSha) return { conflicted: false, conflicts: [] };
  let baseTarget = baseRef;
  if (!skipFetch) {
    baseTarget = `refs/remotes/origin/${baseRef}`;
    const fetched = runGit(['fetch', '--no-tags', '--quiet', 'origin', `refs/heads/${baseRef}:${baseTarget}`], cwd);
    if (fetched.status !== 0) return { conflicted: false, conflicts: [] };
  }
  const hasBase = runGit(['cat-file', '-e', `${baseTarget}^{commit}`], cwd);
  const hasHead = runGit(['cat-file', '-e', `${headSha}^{commit}`], cwd);
  if (hasBase.status !== 0 || hasHead.status !== 0) return { conflicted: false, conflicts: [] };

  const merged = runGit(['merge-tree', '--write-tree', baseTarget, headSha], cwd);
  if (merged.status === 1) {
    const combined = `${merged.stdout ?? ''}\n${merged.stderr ?? ''}`;
    const conflicts = combined
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line.startsWith('CONFLICT'))
      .slice(0, 20);
    return { conflicted: true, conflicts };
  }
  return { conflicted: false, conflicts: [] };
}

export function listChangedFiles({ baseSha, headSha, cwd = ROOT } = {}) {
  if (!baseSha || !headSha) return null;
  const diff = runGit(['diff', '--name-only', `${baseSha}...${headSha}`], cwd);
  if (diff.status !== 0) return null;
  const files = (diff.stdout ?? '')
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  return files.length > 0 ? files : null;
}

export function buildTestMatrix({ event = 'pull_request', rust = false, daemon = false, preview = false, mobile = false, updater = false }) {
  const matrix = [];
  const linuxOses = event === 'pull_request' ? ['ubuntu-22.04'] : ['ubuntu-22.04', 'ubuntu-22.04-arm'];
  for (const os of linuxOses) {
    if (updater) matrix.push({ os, suite: 'updater' });
    if (rust) matrix.push({ os, suite: 'host' });
    if (daemon) matrix.push({ os, suite: 'daemon' });
  }
  if (rust) matrix.push({ os: 'macos-latest', suite: 'host' });
  if (preview) matrix.push({ os: 'macos-latest', suite: 'preview' });
  if (daemon) matrix.push({ os: 'macos-latest', suite: 'daemon' });
  if (mobile) matrix.push({ os: 'macos-latest', suite: 'mobile' });
  return matrix;
}

function setCoreRust(flags) {
  flags.rust = true;
  flags.daemon = true;
  flags.preview = true;
  flags.mobile = true;
  flags.updater = true;
  flags.protocol = true;
  flags.windows_native = true;
  flags.app_unit = true;
}

function classifyTestFile(file, flags, rootDir) {
  flags.app_unit = true;
  if (file.startsWith('tests/linux-jail/') || file === 'tests/fixtures/assistant-handoff-replies.tsv') {
    setCoreRust(flags);
    return;
  }
  if (/^tests\/test_vps_update.*\.py$/.test(file) || file.startsWith('tests/fixtures/vps-update/')) {
    flags.updater = true;
    return;
  }
  if (file.startsWith('tests/helpers/')) {
    flags.windows_native = true;
    flags.windows_electron = true;
    return;
  }
  if (file.startsWith('tests/fixtures/')) {
    flags.windows_electron = true;
    return;
  }
  if (/^tests\/[^/]+\.test\.mjs$/.test(file)) {
    const absPath = path.join(rootDir, file);
    if (!fs.existsSync(absPath)) {
      // Deleted test file: run Windows buckets too so partition/contract checks catch gaps.
      flags.windows_native = true;
      flags.windows_electron = true;
      return;
    }
    const bucket = classifyAppTest(path.basename(file), fs.readFileSync(absPath, 'utf8'));
    if (bucket === 'windows-daemon' || bucket === 'windows-native') {
      flags.windows_native = true;
    } else if (bucket === 'windows-electron') {
      flags.windows_electron = true;
    }
    return;
  }
  if (file.startsWith('tests/e2e/')) {
    flags.windows_electron = true;
  }
}

function classifyScriptFile(file, flags) {
  flags.app_unit = true;
  if (file === 'scripts/ci-changes.mjs') {
    setCoreRust(flags);
    flags.windows_ipc = true;
    flags.windows_electron = true;
    return;
  }
  if (file === 'scripts/partition-app-tests.mjs') {
    flags.windows_native = true;
    flags.windows_electron = true;
    return;
  }
  if (file === 'scripts/gen-protocol-types.mjs') {
    flags.protocol = true;
    return;
  }
  if (
    /^scripts\/vps_update.*\.py$/.test(file) ||
    file === 'scripts/check-vps-candidate.py' ||
    file.startsWith('scripts/vps-update-')
  ) {
    flags.updater = true;
    return;
  }
  if (
    file.startsWith('scripts/package-win') ||
    file.startsWith('scripts/windows-') ||
    file.startsWith('scripts/sign-win-') ||
    file === 'scripts/nightly-windows-release.mjs' ||
    file === 'scripts/nightly-linux-release.mjs' ||
    file === 'scripts/package-pinned.mjs' ||
    file === 'scripts/upgrade.py'
  ) {
    flags.windows_native = true;
  }
}

export function classifyDaemonChanges(files, { event = 'pull_request', rootDir = ROOT, conflicted = false } = {}) {
  if (conflicted) {
    return {
      conflicted: true,
      rust: false,
      daemon: false,
      preview: false,
      mobile: false,
      updater: false,
      windows_ipc: false,
      protocol: false,
      app_unit: false,
      windows_native: false,
      windows_electron: false,
      pick_mac: false,
      test_matrix: [],
    };
  }

  if (event !== 'pull_request' || !Array.isArray(files) || files.length === 0) {
    const full = {
      conflicted: false,
      rust: true,
      daemon: true,
      preview: true,
      mobile: true,
      updater: true,
      windows_ipc: true,
      protocol: true,
      app_unit: true,
      windows_native: true,
      windows_electron: true,
      pick_mac: true,
    };
    return { ...full, test_matrix: buildTestMatrix({ event, ...full }) };
  }

  const flags = {
    conflicted: false,
    rust: false,
    daemon: false,
    preview: false,
    mobile: false,
    updater: false,
    windows_ipc: false,
    protocol: false,
    app_unit: false,
    windows_native: false,
    windows_electron: false,
  };

  for (const rawFile of files) {
    const file = rawFile.replaceAll('\\', '/');
    if (file.startsWith('artifacts/') || file.startsWith('screenshots/')) {
      continue;
    }

    if (file === '.github/workflows/daemon.yml') {
      setCoreRust(flags);
      flags.windows_ipc = true;
      flags.windows_electron = true;
      continue;
    }

    if (file === '.github/workflows/pick-mac-runner.yml') {
      flags.rust = true;
      flags.daemon = true;
      flags.preview = true;
      flags.mobile = true;
      flags.app_unit = true;
      continue;
    }

    if (file === 'Cargo.toml' || file === 'Cargo.lock') {
      setCoreRust(flags);
      flags.windows_ipc = true;
      continue;
    }

    if (CORE_RUST_PREFIXES.some((prefix) => file.startsWith(prefix))) {
      setCoreRust(flags);
      if (IPC_CHECK_FILES.has(file)) flags.windows_ipc = true;
      continue;
    }

    if (file.startsWith('crates/apex-ipc-check/')) {
      flags.windows_ipc = true;
      flags.app_unit = true;
      continue;
    }

    if (file.startsWith('crates/apex-pairing/') || file.startsWith('crates/iroh-mobile/')) {
      flags.daemon = true;
      flags.mobile = true;
      flags.app_unit = true;
      continue;
    }

    if (file.startsWith('crates/apex-host-production-check/')) {
      flags.daemon = true;
      flags.app_unit = true;
      continue;
    }

    if (
      file.startsWith('crates/apex-cli/') ||
      file.startsWith('crates/apex-computer-helper-windows/') ||
      file.startsWith('crates/iroh-spike/')
    ) {
      flags.app_unit = true;
      continue;
    }

    if (file.startsWith('crates/')) {
      // Unknown new crate: fail safe and run core Rust suites.
      setCoreRust(flags);
      continue;
    }

    if (file.startsWith('voice-sidecar/')) {
      flags.daemon = true;
      flags.windows_native = true;
      flags.app_unit = true;
      continue;
    }

    if (
      file.startsWith('apex-driver/') ||
      file.startsWith('computer-helper/') ||
      file.startsWith('docs/apexdriver/fixtures/')
    ) {
      flags.preview = true;
      flags.app_unit = true;
      if (PROPOSAL_FIXTURES.has(file)) {
        setCoreRust(flags);
      }
      continue;
    }

    if (file.startsWith('shared/') || file === 'desktop/channels.json') {
      setCoreRust(flags);
      flags.windows_electron = true;
      continue;
    }

    if (file.startsWith('desktop/')) {
      flags.windows_native = true;
      flags.windows_electron = true;
      flags.app_unit = true;
      continue;
    }

    if (file.startsWith('src/')) {
      flags.app_unit = true;
      flags.windows_electron = true;
      if (RUST_EMBEDDED_SRC.has(file)) {
        setCoreRust(flags);
      } else if (file === 'src/generated/protocol.ts') {
        flags.protocol = true;
        flags.windows_native = true;
      } else if (file === 'src/phone/desktopSshBootstrap.ts') {
        flags.windows_native = true;
      }
      continue;
    }

    if (file.startsWith('tests/')) {
      classifyTestFile(file, flags, rootDir);
      continue;
    }

    if (file.startsWith('scripts/')) {
      classifyScriptFile(file, flags);
      continue;
    }

    if (file === 'package.json' || file === 'package-lock.json' || file === 'tsconfig.json') {
      flags.protocol = true;
      flags.windows_native = true;
      flags.windows_electron = true;
      flags.app_unit = true;
      continue;
    }

    if (file === 'electron-builder.yml' || file.startsWith('build/')) {
      flags.windows_native = true;
      flags.app_unit = true;
      continue;
    }

    if (
      file.startsWith('branding/') ||
      file.startsWith('public/') ||
      file === 'index.html' ||
      file === 'phone.html' ||
      file.startsWith('vite.config.') ||
      /^tsconfig.*\.json$/.test(file)
    ) {
      flags.windows_electron = true;
      flags.app_unit = true;
      continue;
    }

    if (file === 'iphone/App/App/SceneDelegate.swift') {
      flags.windows_electron = true;
      flags.app_unit = true;
      continue;
    }

    if (WINDOWS_NATIVE_WORKFLOWS.has(file)) {
      flags.windows_native = true;
      flags.app_unit = true;
      continue;
    }

    if (UNIT_ONLY_ROOT_FILES.has(file) || UNIT_ONLY_PREFIXES.some((prefix) => file.startsWith(prefix))) {
      flags.app_unit = true;
      continue;
    }

    // Fail safe for any unrecognized file.
    flags.app_unit = true;
    flags.windows_electron = true;
  }

  // On pull requests, only `test (macos-latest, host)` routes through pick-runner
  // (preview, daemon, and mobile run in parallel on hosted macos-latest).
  const pick_mac = event === 'pull_request'
    ? flags.rust
    : (flags.rust || flags.daemon || flags.preview || flags.mobile);

  return {
    ...flags,
    pick_mac,
    test_matrix: buildTestMatrix({ event, ...flags }),
  };
}

export function classifyIphoneChanges(files, { event = 'pull_request', conflicted = false } = {}) {
  if (conflicted) return { conflicted: true, phone: false };
  if (event !== 'pull_request' || !Array.isArray(files) || files.length === 0) {
    return { conflicted: false, phone: true };
  }

  const phone = files.some((rawFile) => {
    const file = rawFile.replaceAll('\\', '/');
    return (
      file.startsWith('iphone/') ||
      file.startsWith('src/phone/') ||
      file.startsWith('crates/iroh-mobile/') ||
      file.startsWith('tests/phone-') ||
      file.startsWith('tests/fixtures/phone-') ||
      file === 'tests/helpers/electron-test.mjs' ||
      file === 'scripts/build-phone.mjs' ||
      file === 'scripts/build-iroh-mobile.sh' ||
      file.startsWith('scripts/iphone-') ||
      file === 'scripts/ci-changes.mjs' ||
      file === 'desktop/generated-ui/frame-content.mjs' ||
      file === 'phone.html' ||
      file === 'capacitor.config.json' ||
      file.startsWith('vite.config.') ||
      file === 'package.json' ||
      file === 'package-lock.json' ||
      file === '.github/workflows/pick-mac-runner.yml'
    );
  });

  return { conflicted: false, phone };
}

export function classifyAndroidChanges(files, { event = 'pull_request', conflicted = false } = {}) {
  if (conflicted) return { conflicted: true, android: false };
  if (event !== 'pull_request' || !Array.isArray(files) || files.length === 0) {
    return { conflicted: false, android: true };
  }

  const android = files.some((rawFile) => {
    const file = rawFile.replaceAll('\\', '/');
    return (
      file.startsWith('android/') ||
      file.startsWith('src/phone/') ||
      file.startsWith('crates/iroh-mobile/') ||
      file.startsWith('crates/apex-pairing/') ||
      file.startsWith('shared/') ||
      file.startsWith('tests/android-') ||
      file.startsWith('tests/phone-') ||
      file.startsWith('tests/fixtures/phone-') ||
      file === 'tests/ci-changes-android.test.mjs' ||
      file === 'tests/helpers/electron-test.mjs' ||
      file.startsWith('scripts/android-') ||
      file === 'scripts/build-phone.mjs' ||
      file === 'scripts/build-iroh-mobile-android.sh' ||
      file === 'scripts/ci-changes.mjs' ||
      file === 'desktop/generated-ui/frame-content.mjs' ||
      file === 'phone.html' ||
      file === 'capacitor.config.json' ||
      file.startsWith('vite.config.') ||
      /^tsconfig.*\.json$/.test(file) ||
      file === 'package.json' ||
      file === 'package-lock.json' ||
      file === 'docs/android-plugins.json' ||
      file === '.github/workflows/android-build.yml'
    );
  });

  return { conflicted: false, android };
}

function parseFlag(argv, name, fallback = '') {
  const idx = argv.indexOf(name);
  return idx >= 0 ? (argv[idx + 1] ?? fallback) : fallback;
}

function writeOutputs(outputPath, record) {
  const lines = Object.entries(record).map(([key, value]) => {
    const serialized = typeof value === 'string' ? value : JSON.stringify(value);
    return `${key}=${serialized}`;
  });
  console.log(lines.join(' '));
  if (outputPath) {
    fs.appendFileSync(outputPath, `${lines.join('\n')}\n`);
  }
}

function main(argv) {
  const workflow = parseFlag(argv, '--workflow');
  if (workflow !== 'daemon' && workflow !== 'iphone' && workflow !== 'android') {
    throw new Error('Usage: node scripts/ci-changes.mjs --workflow <daemon|iphone|android> [--github-output PATH]');
  }
  const outputPath = parseFlag(argv, '--github-output') || process.env.GITHUB_OUTPUT || '';
  const event = process.env.EVENT || 'push';
  const baseSha = process.env.BASE || '';
  const baseRef = process.env.BASE_REF || '';
  const headSha = process.env.HEAD || '';

  let conflict = { conflicted: false, conflicts: [] };
  if (event === 'pull_request') {
    conflict = detectMergeConflict({ baseRef, headSha, cwd: ROOT });
    if (conflict.conflicted) {
      console.error(`::error::Pull request has merge conflicts with ${baseRef}. Rebase onto ${baseRef} to run CI checks.`);
      for (const line of conflict.conflicts) console.error(line);
    }
  }

  const files = event === 'pull_request' && !conflict.conflicted
    ? listChangedFiles({ baseSha, headSha, cwd: ROOT })
    : null;
  if (Array.isArray(files)) {
    for (const file of files) console.log(file);
  }

  if (workflow === 'daemon') {
    const result = classifyDaemonChanges(files, { event, rootDir: ROOT, conflicted: conflict.conflicted });
    writeOutputs(outputPath, result);
    return;
  }

  const result = workflow === 'android'
    ? classifyAndroidChanges(files, { event, conflicted: conflict.conflicted })
    : classifyIphoneChanges(files, { event, conflicted: conflict.conflicted });
  writeOutputs(outputPath, result);
  if (conflict.conflicted) {
    // Fail `changes` directly on conflicted PRs so downstream build jobs never launch.
    process.exitCode = 1;
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(`ci-changes: ${error.message}`);
    process.exitCode = 1;
  }
}
