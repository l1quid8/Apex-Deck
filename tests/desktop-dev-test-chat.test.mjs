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
  hmrDaemon,
  hmrSelected,
  hmrAllowed,
} from '../desktop/dev-test/profile.mjs';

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
  assert.notEqual(hmrFolder, folder);
  assert.equal(hmrDaemon('/repo'), path.join('/repo', 'target', 'debug', 'apex-daemon-dev'));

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
  fs.symlinkSync(otherFolder, linkedFolder);
  assert.equal(hmrSelected({ ...base, dataDir: linkedFolder, expectedFolder: linkedFolder }), false);

  const linkedBinary = path.join(tmp, 'apex-daemon-dev-link');
  fs.symlinkSync(otherBinary, linkedBinary);
  assert.equal(hmrSelected({ ...base, binary: linkedBinary, expectedBinary: linkedBinary }), false);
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
