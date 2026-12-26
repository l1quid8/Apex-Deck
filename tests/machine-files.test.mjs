import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, mkdir, writeFile, readFile, rm, rename, symlink, link } from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { grantFolder, executeStep } from '../desktop/machineFiles.mjs';

async function fixture(t) {
  const root = await mkdtemp(path.join(os.tmpdir(), 'deck-machine-test-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  const folder = path.join(root, 'approved');
  await mkdir(folder);
  const approved = await grantFolder(folder);
  const run = (step, recheck = () => {}) => executeStep(
    { folder: approved }, { taskId: 'task', actionId: 'action', attemptId: 'attempt', step }, recheck);
  return { root, folder, run };
}

test('the paired computer only returns a bounded text extract from its selected folder', async t => {
  const { folder, run } = await fixture(t);
  const input = 'Invoice 501 · $120\n' + '€'.repeat(4000);
  await writeFile(path.join(folder, 'invoice.txt'), input);
  const result = await run({ kind: 'read', name: 'invoice.txt' });
  assert.equal(result.kind, 'text');
  assert.match(result.text, /^Invoice 501/);
  assert.ok(Buffer.byteLength(result.text) <= 4096);
  assert.doesNotMatch(result.text, /�/);
  assert.equal(await readFile(path.join(folder, 'invoice.txt'), 'utf8'), input);
  assert.deepEqual(await run({ kind: 'search', query: 'Invoice' }), result);
  await writeFile(path.join(folder, 'invoice-other.csv'), 'sensitive second file');
  const names = await run({ kind: 'search', query: 'invoice' });
  assert.match(names.text, /invoice-other\.csv/);
  assert.doesNotMatch(names.text, /sensitive|501/);
});

test('a grant never follows links, changed folders, private files, streams or command instructions', async t => {
  const { root, folder, run } = await fixture(t);
  const target = path.join(root, 'outside.txt');
  await writeFile(target, 'outside');
  if (process.platform !== 'win32') await symlink(target, path.join(folder, 'symbol.txt'));
  await link(target, path.join(folder, 'linked.txt'));
  await writeFile(path.join(folder, '.private.txt'), 'secret');
  await writeFile(path.join(folder, 'binary.txt'), Buffer.from([0, 1, 2]));
  await writeFile(path.join(folder, 'log.txt'), 'ordinary');
  for (const name of ['../outside.txt', '..\\outside.txt', target, '/etc/passwd', 'C:\\work.txt', '.private.txt',
    'linked.txt', 'symbol.txt', 'log.txt:alt.txt', 'binary.txt', 'NUL.txt', 'sub/file.txt']) {
    await assert.rejects(run({ kind: 'read', name }));
  }
  await assert.rejects(run({ kind: 'command', argv: ['cat', target] }));
  await assert.rejects(run({ kind: 'read', name: 'log.txt' }, () => { throw new Error('locked'); }), /locked/);
  await rename(folder, path.join(root, 'old'));
  await mkdir(folder);
  await writeFile(path.join(folder, 'log.txt'), 'replacement');
  await assert.rejects(run({ kind: 'read', name: 'log.txt' }));
});
