import os from 'node:os';
import path from 'node:path';
import fs from 'node:fs';

export const root = '/Library/Application Support/Apex Deck Dev Test Provenance';
export const daemon = path.join(root, 'dev-host');
export const folder = path.join(os.homedir(), 'Library/Application Support/Apex Deck Test Data/Dev');

// Separate unprivileged Dev HMR store and debug-only backend binary.
// Never shares the protected Dev folder, Stable, Nightly, or the provenance broker.
const support = process.platform === 'win32'
  ? (process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local'))
  : path.join(os.homedir(), 'Library/Application Support');
export const hmrFolder = path.join(support, 'Apex Deck Test Data', 'Dev-HMR');
export const hmrDaemon = (repo, platform = process.platform) =>
  path.join(repo, 'target', 'debug', platform === 'win32' ? 'apex-daemon-dev.exe' : 'apex-daemon-dev');

// Validate each existing ancestor before creating profile directories. Recursive
// mkdir would follow a pre-existing junction into a different profile.
export function prepareWindowsHmr(dir = hmrFolder) {
  const parent = path.dirname(dir);
  for (const part of [path.dirname(parent), parent, dir, dir + '-desktop']) {
    if (part !== path.dirname(parent)) {
      try { fs.mkdirSync(part); } catch (error) { if (error.code !== 'EEXIST') throw error; }
    }
    const entry = fs.lstatSync(part);
    if (!entry.isDirectory() || entry.isSymbolicLink() || fs.realpathSync(part) !== part) {
      throw new Error('Dev-HMR requires real directories without junctions');
    }
  }
}

export const hmrBlockedCommands = new Set([
  'provenance_execute',
  'print_grant_create',
  'print_grant_revoke',
  'backend_stop',
]);

export function selected({platform, packaged, dataDir, binary}) {
  if (platform !== 'darwin' || packaged || dataDir !== folder || binary !== daemon) return false;
  try {
    return !fs.lstatSync(folder).isSymbolicLink() && fs.realpathSync(folder) === folder;
  } catch {
    return false;
  }
}

export function hmrSelected({
  platform,
  packaged,
  dataDir,
  binary,
  repo,
  expectedFolder = hmrFolder,
  expectedBinary = repo ? hmrDaemon(repo, platform) : undefined,
  files = fs,
}) {
  if (!['darwin', 'win32'].includes(platform) || packaged || typeof dataDir !== 'string' || typeof binary !== 'string' || typeof expectedBinary !== 'string') {
    return false;
  }
  try {
    if (platform === 'win32' && (dataDir !== expectedFolder || binary !== expectedBinary ||
        files.realpathSync(expectedBinary) !== expectedBinary)) return false;
    if (files.lstatSync(expectedFolder).isSymbolicLink()) return false;
    if (files.lstatSync(expectedBinary).isSymbolicLink()) return false;
    const canonicalExpectedFolder = files.realpathSync(expectedFolder);
    const canonicalExpectedBinary = files.realpathSync(expectedBinary);
    return canonicalExpectedFolder === expectedFolder
      && files.realpathSync(dataDir) === canonicalExpectedFolder
      && files.realpathSync(binary) === canonicalExpectedBinary;
  } catch {
    return false;
  }
}

export function hmrAllowed(frame) {
  return Boolean(frame && typeof frame.cmd === 'string' && !hmrBlockedCommands.has(frame.cmd));
}

// The host rechecks the execution-room policy on the original connection.
export async function ordinaryPost(frame, readState) {
  if (!['room_post', 'room_post_to'].includes(frame.cmd) || typeof frame.args?.id !== 'string') return false;
  const state = await readState(frame.args.id);
  return state?.assistantTaskId === null;
}
