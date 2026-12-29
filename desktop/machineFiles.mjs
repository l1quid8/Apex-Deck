import { constants } from 'node:fs';
import { lstat, open, opendir, realpath } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';

const MAX_BYTES = 4096;
const MAX_ENTRIES = 512;
const identity = stat => [stat.dev, stat.ino, stat.birthtimeNs].join(':');
const fileName = name => typeof name === 'string' && Buffer.byteLength(name) <= 240 &&
  /^[\p{L}\p{N}_()-][\p{L}\p{N}\p{M} _().-]*\.(?:txt|md|csv|tsv)$/iu.test(name) &&
  !/^(?:con|prn|aux|nul|com[0-9¹²³]|lpt[0-9¹²³])(?:\.| )/i.test(name);

export async function grantFolder(selected) {
  if (!path.isAbsolute(selected) || /^[/\\]{2}/.test(selected)) throw new Error('Choose a local folder.');
  const stat = await lstat(selected, { bigint: true });
  const root = await realpath(selected);
  if (!stat.isDirectory() || stat.isSymbolicLink() || !stat.ino || root === path.parse(root).root ||
    root === os.homedir() || /^[/\\]{2}/.test(root)) throw new Error('Choose a specific folder on this computer.');
  return { root, identity: identity(stat) };
}

async function checkFolder(folder, recheck) {
  recheck();
  const current = await grantFolder(folder.root);
  if (current.root !== folder.root || current.identity !== folder.identity) throw new Error('Choose the folder again.');
  recheck();
}

async function regular(folder, name) {
  if (!fileName(name)) return null;
  const target = path.join(folder.root, name);
  const stat = await lstat(target, { bigint: true });
  if (!stat.isFile() || stat.nlink !== 1n || !stat.ino) return null;
  const actual = await realpath(target);
  if (path.dirname(actual) !== folder.root || path.basename(actual).toLowerCase() !== name.toLowerCase()) return null;
  return { target: actual, id: identity(stat) };
}

async function extract(folder, name, recheck) {
  const file = await regular(folder, name);
  if (!file) throw new Error('Choose a text file directly inside the allowed folder.');
  await checkFolder(folder, recheck);
  const handle = await open(file.target, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0));
  try {
    const stat = await handle.stat({ bigint: true });
    if (!stat.isFile() || stat.nlink !== 1n || identity(stat) !== file.id) throw new Error('The file changed.');
    await checkFolder(folder, recheck);
    const cut = stat.size > BigInt(MAX_BYTES);
    const bytes = Buffer.alloc(cut ? MAX_BYTES : Number(stat.size));
    const { bytesRead } = await handle.read(bytes, 0, bytes.length, 0);
    const after = await handle.stat({ bigint: true });
    if (bytesRead !== bytes.length || after.size !== stat.size || after.mtimeNs !== stat.mtimeNs) throw new Error('The file changed.');
    await checkFolder(folder, recheck);
    const suffix = cut ? '\n[Excerpt ends here]' : '';
    const text = new TextDecoder('utf-8', { fatal: true }).decode(
      bytes.subarray(0, Math.min(bytesRead, MAX_BYTES - Buffer.byteLength(suffix))), { stream: cut });
    if (text.includes('\0')) throw new Error('Only UTF-8 text files can be shared.');
    return text + suffix;
  } finally {
    await handle.close();
  }
}

async function search(folder, query, recheck) {
  if (typeof query !== 'string' || !query.trim() || Buffer.byteLength(query) > 120 || /[/\\:\p{C}]/u.test(query)) {
    throw new Error('Search by part of a file name.');
  }
  const names = [];
  let scanned = 0;
  const entries = await opendir(folder.root);
  for await (const entry of entries) {
    recheck();
    if (++scanned > MAX_ENTRIES) throw new Error('Choose a smaller folder or give the exact file name.');
    if (!entry.isFile() || !entry.name.toLowerCase().includes(query.toLowerCase())) continue;
    if (await regular(folder, entry.name)) names.push(entry.name);
    if (names.length === 12) break;
  }
  await checkFolder(folder, recheck);
  if (!names.length) throw new Error('No matching text file was found.');
  if (names.length === 1) return extract(folder, names[0], recheck);
  return 'Several files match. Ask which file to read.\n' + names.sort().join('\n');
}

export async function executeStep({ folder }, { step, taskId, actionId, attemptId }, recheck) {
  if (!taskId || !actionId || !attemptId) throw new Error('An approved task is required.');
  await checkFolder(folder, recheck);
  let text;
  if (step.kind === 'read') text = await extract(folder, step.name, recheck);
  else if (step.kind === 'search') text = await search(folder, step.query, recheck);
  else throw new Error('This computer only supports search and read.');
  recheck();
  return { kind: 'text', text };
}
