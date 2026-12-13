import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {
  ordinaryPost,
  daemon,
  folder,
  selected,
  hmrFolder,
  prepareWindowsHmr,
  hmrDaemon,
  hmrSelected,
  hmrAllowed,
} from '../desktop/dev-test/profile.mjs';

// Windows refuses directory and file symlinks with EPERM unless the account is
// elevated or Developer Mode is on. A directory junction needs neither, and it
// still reports itself as a symbolic link to lstat and still resolves through
// realpath, so it exercises the same rejection path in hmrSelected.
function linkDirectory(target, link) {
  try {
    fs.symlinkSync(target, link, 'dir');
    return 'dir';
  } catch (error) {
    if (process.platform !== 'win32' || error?.code !== 'EPERM') throw error;
    fs.symlinkSync(target, link, 'junction');
    return 'junction';
  }
}

// Returns false when the platform will not create a file symlink at all.
function linkFile(target, link) {
  try {
    fs.symlinkSync(target, link, 'file');
    return true;
  } catch (error) {
    if (process.platform !== 'win32' || error?.code !== 'EPERM') throw error;
    return false;
  }
}

test('the Dev Test profile cannot be selected for other profiles or a packaged window', () => {
  const dev = { platform: 'darwin', packaged: false, dataDir: folder, binary: daemon };
  for (const change of [{ packaged: true }, { platform: 'linux' }, { dataDir: folder + '-nightly' }, { binary: '/tmp/apex-daemon' }]) {
    assert.equal(selected({...dev, ...change}), false);
  }
});

test('ordinary Dev sends use host admission while execution rooms and roster changes require confirmation', async () => {
  for (const cmd of ['room_post', 'room_post_to']) {
    const frame = { cmd, args: { id: 'room' } };
    assert.equal(await ordinaryPost(frame, async () => ({assistantTaskId:null})), true);
    for (const state of [{assistantTaskId:'task'}, {}, null]) {
      assert.equal(await ordinaryPost(frame, async () => state), false);
    }
    await assert.rejects(ordinaryPost(frame, async () => { throw Error('offline'); }), /offline/);
  }
  assert.equal(await ordinaryPost({cmd:'room_add_participant'}, () => assert.fail()), false);
});

test('the unprivileged Dev-HMR profile only selects its exact non-symlink store and debug binary', (t) => {
  const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'apex-dev-hmr-')));
  t.after(() => fs.rmSync(tmp, { recursive: true, force: true }));
  const expectedFolder = path.join(tmp, 'Dev-HMR');
  const otherFolder = path.join(tmp, 'Dev');
  const expectedBinary = path.join(tmp, 'apex-daemon-dev');
  const otherBinary = path.join(tmp, 'apex-daemon');
  fs.mkdirSync(expectedFolder);
  fs.mkdirSync(otherFolder);
  fs.writeFileSync(expectedBinary, '');
  fs.writeFileSync(otherBinary, '');

  const base = {
    platform: 'darwin',
    packaged: false,
    dataDir: expectedFolder,
    binary: expectedBinary,
    expectedFolder,
    expectedBinary,
  };
  assert.equal(hmrSelected(base), true);
  assert.equal(hmrSelected({ ...base, platform: 'win32' }), true);
  assert.equal(hmrDaemon('/repo', 'win32'), path.join('/repo', 'target', 'debug', 'apex-daemon-dev.exe'));
  if (process.platform === 'win32') {
    assert.equal(hmrFolder, path.join(process.env.LOCALAPPDATA, 'Apex Deck Test Data', 'Dev-HMR'));
  }
  assert.notEqual(hmrFolder, folder);
  assert.equal(hmrDaemon('/repo', 'darwin'), path.join('/repo', 'target', 'debug', 'apex-daemon-dev'));

  for (const change of [
    { packaged: true },
    { platform: 'linux' },
    { dataDir: otherFolder },
    { binary: otherBinary },
    { expectedFolder: path.join(tmp, 'missing-folder') },
    { expectedBinary: path.join(tmp, 'missing-binary') },
  ]) {
    assert.equal(hmrSelected({ ...base, ...change }), false);
  }

  const linkedFolder = path.join(tmp, 'Dev-HMR-link');
  const folderKind = linkDirectory(otherFolder, linkedFolder);
  assert.equal(fs.lstatSync(linkedFolder).isSymbolicLink(), true, `a ${folderKind} link must still read as a link`);
  assert.equal(hmrSelected({ ...base, dataDir: linkedFolder, expectedFolder: linkedFolder }), false);

  assert.equal(hmrSelected({ ...base, platform: 'win32', dataDir: linkedFolder }), false);
  assert.throws(() => prepareWindowsHmr(path.join(linkedFolder, 'Dev-HMR')), /junctions/);
  assert.equal(fs.existsSync(path.join(otherFolder, 'Dev-HMR')), false);
  const isolated = path.join(tmp, 'Apex Deck Test Data', 'Dev-HMR');
  prepareWindowsHmr(isolated);
  assert.equal(fs.lstatSync(isolated).isDirectory(), true);
  assert.equal(fs.lstatSync(isolated + '-desktop').isDirectory(), true);
  const redirected = path.join(tmp, 'Redirected', 'Dev-HMR');
  fs.mkdirSync(path.dirname(redirected));
  linkDirectory(otherFolder, redirected + '-desktop');
  assert.throws(() => prepareWindowsHmr(redirected), /junctions/);

  const linkedBinary = path.join(tmp, 'apex-daemon-dev-link');
  if (linkFile(otherBinary, linkedBinary)) {
    assert.equal(hmrSelected({ ...base, binary: linkedBinary, expectedBinary: linkedBinary }), false);
  } else {
    // Windows will not create a file symlink without elevation, so drive both
    // binary rejections through the injectable filesystem rather than skipping.
    const elsewhereBinary = path.join(tmp, 'elsewhere', 'apex-daemon-dev');
    for (const { binary, wantBinary, linked } of [
      // the expected binary path is itself a link
      { binary: linkedBinary, wantBinary: linkedBinary, linked: linkedBinary },
      // the binary resolves somewhere other than the expected path
      { binary: elsewhereBinary, wantBinary: expectedBinary, linked: undefined },
    ]) {
      const files = {
        lstatSync: (target) => ({ isSymbolicLink: () => target === linked }),
        realpathSync: (target) => (target === binary ? path.join(tmp, 'elsewhere') : target),
      };
      assert.equal(hmrSelected({ ...base, binary, expectedBinary: wantBinary, files }), false);
    }
  }
});

test('Windows desktop dev builds a helper that accepts the Dev-HMR daemon', () => {
  const dev = fs.readFileSync(new URL('../desktop/dev.mjs', import.meta.url), 'utf8');
  assert.match(dev, /process.platform === 'win32'\) \{\s*execFileSync\('cargo', \['build', '-p', 'apex-computer-helper-windows', '--features', 'dev-computer-use'\]/);
});

test('Dev-HMR admits full local feature suite while blocking broker receipts and backend_stop', () => {
  for (const cmd of [
    'room_create',
    'room_add_participant',
    'room_update_participant',
    'room_remove_participant',
    'room_set_options',
    'room_decide',
    'room_answer',
    'room_post',
    'room_post_to',
    'agent_profile_save',
    'personal_create',
    'personal_send',
    'personal_permission_set',
    'assistant_message',
    'assistant_task_action',
    'project_memory_save',
    'devices_add',
    'pair_approve',
    'computer_set_enabled',
    'search_open',
    'legacy_import_apply',
  ]) {
    assert.equal(hmrAllowed({ cmd }), true, `${cmd} should be allowed in Dev-HMR`);
  }

  for (const cmd of ['backend_stop', 'provenance_execute', 'print_grant_create', 'print_grant_revoke']) {
    assert.equal(hmrAllowed({ cmd }), false, `${cmd} must stay blocked in Dev-HMR`);
  }
});
