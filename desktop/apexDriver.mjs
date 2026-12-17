import { execFile } from 'node:child_process';
import { realpath } from 'node:fs/promises';
import { promisify } from 'node:util';
import { LOCAL } from './hosts.mjs';

const bundle = '/Applications/ApexDriver.app';
const executable = bundle + '/Contents/MacOS/ApexDriverApp';
const requirement = [
  'anchor apple generic', 'identifier "dev.apexdeck.driver"',
  'certificate leaf[subject.OU] = "75N5HW62JH"',
  'certificate leaf[field.1.2.840.113635.100.6.1.13] exists',
  'info[CFBundleExecutable] = "ApexDriverApp"', 'info[ApexDriverPreview] = "1"',
  ...['get-task-allow', 'cs.disable-library-validation', 'cs.allow-dyld-environment-variables',
    'cs.allow-unsigned-executable-memory'].map(name => `!entitlement["com.apple.security.${name}"]`),
].join(' and ');
const run = promisify(execFile);
const options = { timeout: 5000, maxBuffer: 64 * 1024 };

// The signed Preview marker opts this installation in. Never search by name
// or bundle ID, and never use a path, URL or arguments supplied by a renderer.
export async function installedPreview(resolve = realpath, execute = run) {
  try {
    if (await resolve(executable) !== executable) return false;
    await execute('/usr/bin/codesign', ['--verify', '--strict', '--all-architectures', '-R=' + requirement, bundle], options);
    const { stderr } = await execute('/usr/bin/codesign', ['--display', '--verbose=3', bundle], options);
    const flags = /^CodeDirectory .*? flags=0x([0-9a-f]+)\(/im.exec(stderr);
    return !!flags && (Number.parseInt(flags[1], 16) & 0x10004) === 0x10000 &&
      await resolve(executable) === executable;
  } catch {
    return false;
  }
}

export function installApexDriver({ ipcMain, deckWindow, windows, enabled, verify = installedPreview, execute = run }) {
  function allowed(event) {
    const entry = deckWindow(event);
    return entry?.host === LOCAL && windows.get(entry.win.id) === entry &&
      entry.win.webContents === event.sender && event.senderFrame === event.sender.mainFrame &&
      event.senderFrame?.url === 'app://deck/';
  }

  ipcMain.handle('apex-driver:available', (event, ...args) =>
    enabled && !args.length && allowed(event) && verify());

  let opening = false;
  ipcMain.handle('apex-driver:reveal', async (event, ...args) => {
    if (!enabled || args.length || !allowed(event) || opening) return false;
    opening = true;
    try {
      if (!await verify() || !allowed(event)) return false;
      await execute('/usr/bin/open', ['-g', bundle], options);
      return true;
    } catch {
      return false;
    } finally {
      opening = false;
    }
  });
}
