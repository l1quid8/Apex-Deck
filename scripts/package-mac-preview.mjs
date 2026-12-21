#!/usr/bin/env node
// Local ApexDriver Preview installer.
//
// Builds one signed, matching Preview set and wraps it in the same
// authority-preserving upgrade transaction as the stable installer:
//
//   * apex-daemon and apex-provenance built with the `apexdriver-preview` feature
//     (the dedicated `driver.sock` endpoint and the signed-ApexDriver peer check)
//   * Unified Computer Use built with APEXDRIVER_PREVIEW=1 (the driver/reserve
//     channel and the ApexDriver peer check)
//   * ApexDriver.app (ApexDriverPreview=1) placed in /Applications by the package
//
// Output: release/Apex-Deck-Preview.pkg (with its JSON sidecar).
// Nothing here installs anything: the pkg is opened in Installer by hand.
//
// Usage: node scripts/package-mac-preview.mjs [--skip-build]
//   --skip-build  package the already-built artifacts in release/mac-*/ and
//                 target/release/ without rebuilding them.

import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { channel as activeChannel } from '../desktop/channel.mjs';
import { pickIdentity, signingMessage, cliSigningArgs, builderArgs, previewReleaseBuildCommands } from './package-mac.mjs';
import { buildUpgrade } from './package-mac-upgrade.mjs';
import { notarizePlan, notarizeMessage } from './notarize-mac.mjs';

const DRIVER_IDENTITY_REQUIREMENT = 'anchor apple generic and identifier "dev.apexdeck.driver" and certificate leaf[subject.OU] = "75N5HW62JH" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and info[ApexDriverPreview] = "1"';

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { stdio: 'inherit', ...options });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${basename(command)} ${args.join(' ')} failed (${result.status ?? 'signal'}); refusing to package`);
  return result;
}

function output(command, args, options = {}) {
  const result = spawnSync(command, args, { encoding: 'utf8', ...options });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${basename(command)} ${args.join(' ')} failed: ${(result.stderr ?? '').trim() || result.stdout || result.status}`);
  return `${result.stdout ?? ''}${result.stderr ?? ''}`;
}

export { previewReleaseBuildCommands };

// ApexDriver.app: the same bundle build-preview.sh makes, in release mode so it
// can be installed. Its Info.plist carries ApexDriverPreview=1, which the
// broker and the helper check by requirement.
export function buildDriverApp(identity, destDir) {
  run('swift', ['build', '-c', 'release', '--product', 'ApexDriverApp', '-Xswiftc', '-DAPEXDRIVER_PREVIEW'], { cwd: resolve('apex-driver') });
  const bin = output('swift', ['build', '-c', 'release', '--show-bin-path'], { cwd: resolve('apex-driver') }).trim();
  const out = join(destDir, 'ApexDriver.app');
  if (existsSync(out)) rmSync(out, { recursive: true, force: true });
  mkdirSync(join(out, 'Contents', 'MacOS'), { recursive: true });
  mkdirSync(join(out, 'Contents', 'Resources'), { recursive: true });
  run('cp', [join(bin, 'ApexDriverApp'), join(out, 'Contents', 'MacOS', 'ApexDriverApp')]);
  run('cp', [resolve('branding/apexdriver/macOS/ApexDriver.icns'), join(out, 'Contents', 'Resources', 'ApexDriver.icns')]);
  run('cp', [resolve('branding/apexdriver/menu/ApexDriverTemplate.png'), join(out, 'Contents', 'Resources', 'ApexDriverTemplate.png')]);
  run('cp', [resolve('branding/apexdriver/menu/ApexDriverTemplate@2x.png'), join(out, 'Contents', 'Resources', 'ApexDriverTemplate@2x.png')]);
  writeFileSync(join(out, 'Contents', 'Info.plist'), `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>ApexDriverPreview</key><string>1</string>
  <key>CFBundleIdentifier</key><string>dev.apexdeck.driver</string>
  <key>CFBundleName</key><string>ApexDriver</string>
  <key>CFBundleDisplayName</key><string>ApexDriver</string>
  <key>CFBundleExecutable</key><string>ApexDriverApp</string>
  <key>CFBundleIconFile</key><string>ApexDriver</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSMicrophoneUsageDescription</key><string>ApexDriver listens only while a session is running and you have turned the mic on.</string>
  <key>NSSpeechRecognitionUsageDescription</key><string>ApexDriver turns your speech into text on this Mac.</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
`);
  run('/usr/bin/plutil', ['-lint', join(out, 'Contents', 'Info.plist')]);
  const sign = ['--force', '--options', 'runtime', '--entitlements', resolve('apex-driver/Resources/ApexDriver.entitlements'), '--timestamp=none', '--sign', identity, out];
  run('/usr/bin/codesign', sign);
  run('/usr/bin/codesign', ['--verify', '--strict', '--verbose=2', `-R=${DRIVER_IDENTITY_REQUIREMENT}`, out]);
  return out;
}

function build(identity, { skipBuild }) {
  if (!skipBuild) {
    for (const [command, args] of previewReleaseBuildCommands()) run(command, args);
  }
  // CLI keeps its separate hardened identifier before the outer bundle is signed.
  run('/usr/bin/codesign', cliSigningArgs(identity, activeChannel));

  if (!skipBuild) {
    // The Preview helper: stable identity with the APEXDRIVER_PREVIEW compile flag.
    mkdirSync(resolve('build'), { recursive: true });
    const staging = mkdtempSync(resolve('build/.computer-use-'));
    try {
      const staged = join(staging, 'Unified Computer Use.app');
      run('bash', ['computer-helper/spike/scripts/build-spike.sh', staged], {
        env: { ...process.env, APEX_CHANNEL: activeChannel.name, APEX_DECK_SIGN_IDENTITY: identity, APEXDRIVER_PREVIEW: '1' },
      });
      const dest = resolve('build/unified-computer-use/Unified Computer Use.app');
      mkdirSync(resolve('build/unified-computer-use'), { recursive: true });
      rmSync(dest, { recursive: true, force: true });
      renameSync(staged, dest);
    } finally { rmSync(staging, { recursive: true, force: true }); }

    run(resolve('node_modules/.bin/vite'), ['build']);
    const plan = notarizePlan(identity, process.env);
    console.log(notarizeMessage(plan));
    // --dir: leave the unpacked Apex Deck.app in release/mac-arm64/ (or mac-universal/);
    // the upgrade package is built from it next, not from a DMG.
    run(resolve('node_modules/.bin/electron-builder'), builderArgs(identity, { notarize: false }, ['--dir']));
  }

  const apps = readdirSync(resolve('release'), { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && /^mac(?:-arm64|-universal|-x64)?$/.test(entry.name))
    .flatMap((entry) => readdirSync(join(resolve('release'), entry.name)).map((name) => join(resolve('release'), entry.name, name)))
    .filter((path) => path.endsWith(`${activeChannel.PRODUCT}.app`));
  if (apps.length !== 1) throw new Error(`Expected one unpacked ${activeChannel.PRODUCT}.app in release/, found ${apps.length}`);
  const app = apps[0];

  const driver = buildDriverApp(identity, mkdtempSync(join(tmpdir(), 'apexdriver-preview-')));
  return { app, driver };
}

function main() {
  const skipBuild = process.argv.includes('--skip-build');
  const discovery = process.env.APEX_DECK_SIGN_IDENTITY ? null : spawnSync('security', ['find-identity', '-v', '-p', 'codesigning'], { encoding: 'utf8' });
  const identity = pickIdentity(discovery?.status === 0 ? discovery.stdout : '', process.env);
  if (identity === '-') throw new Error('ApexDriver Preview requires a Developer ID Application identity; refusing an ad-hoc signature');
  console.log(signingMessage(identity));
  const { app, driver } = build(identity, { skipBuild });
  const outputPath = resolve('release/Apex-Deck-Preview.pkg');
  if (existsSync(outputPath)) rmSync(outputPath, { force: true });
  if (existsSync(`${outputPath}.json`)) rmSync(`${outputPath}.json`, { force: true });
  const result = buildUpgrade(app, outputPath, activeChannel, { driverApp: driver });
  console.log(JSON.stringify(result, null, 2));
  rmSync(driver, { recursive: true, force: true });
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { main(); } catch (error) { console.error(error.message); process.exitCode = 1; }
}
