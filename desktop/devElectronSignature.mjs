// The stock Electron in node_modules is linker-signed with no sealed resources, so macOS
// can't verify it and Unified Computer Use refuses to work in the Dev Deck
// (`app_identity_unavailable`). An ad-hoc re-sign gives it a signature that verifies.

import { spawnSync } from 'node:child_process';
import path from 'node:path';

/** The .app that contains the Electron executable, or null off macOS. */
export function electronApp(executable, platform = process.platform) {
  if (platform !== 'darwin') return null;
  const app = path.posix.resolve(executable, '..', '..', '..');
  return app.endsWith('.app') ? app : null;
}

/**
 * Re-signs the app ad hoc only when its current signature doesn't verify, so an
 * already-good copy is never rewritten. Returns what happened.
 */
export function ensureVerifiableSignature(app, run = spawnSync) {
  if (!app) return 'skipped';
  const verify = () => run('codesign', ['--verify', app], { stdio: 'ignore' }).status === 0;
  if (verify()) return 'valid';
  const sign = run('codesign', ['--force', '--deep', '--sign', '-', app], { encoding: 'utf8' });
  if (sign.status !== 0 || !verify()) {
    const detail = (sign.stderr || '').trim().split('\n').pop() || `exit ${sign.status}`;
    console.warn(`[dev] Could not re-sign ${app} (${detail}). Agents can't use Unified Computer Use in the Dev Deck.`);
    return 'failed';
  }
  console.log('[dev] Re-signed Electron ad hoc so agents can use Unified Computer Use in the Dev Deck.');
  return 'resigned';
}
