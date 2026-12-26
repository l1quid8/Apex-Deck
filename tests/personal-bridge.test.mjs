import test from 'node:test';
import assert from 'node:assert/strict';
import { linkThisMacOn, linkThisMachineForThreadsOn, machineThreadsUpdateLine, PERSONAL_MACHINE_THREADS_CAPABILITY, runMachineBridge, thisMachineOs } from '../src/personalAssistant.ts';

/** A backend that logs each call and answers from `handlers`; a handler that throws makes the call fail. */
const fakeBackend = (name, log, handlers, capabilities) => ({
  supports: capabilities ? (cap) => capabilities.includes(cap) : undefined,
  call: async (cmd, args) => {
    log.push([name, cmd, args]);
    const handler = handlers[cmd];
    if (!handler) throw new Error(`unexpected ${cmd}`);
    return handler(args);
  },
});

const op = { taskId: 't1', opId: 'o1', operation: { tool: 'host.command', host: 'mac-1', cwd: '/Users/me/apex-assistant', argv: ['echo', 'hi'] } };

test('a claimed command runs on this Mac, and its result is posted once', async () => {
  const log = [];
  let claims = 0;
  const vps = fakeBackend('vps', log, {
    personal_machine_claim: () => (claims++ === 0 ? [op] : []),
    personal_machine_result: () => ({}),
  });
  const local = fakeBackend('local', log, { personal_execute_local: () => ({ exitCode: 0, output: 'hi\n' }) });
  const base = { local, vps, assistantId: 'a1', assistantHostId: 'vps', localHostId: 'mac-1' };
  assert.equal(await runMachineBridge(base), 1);
  assert.equal(await runMachineBridge(base), 0, 'a second pass has nothing new to claim');
  const executed = log.filter(([, cmd]) => cmd === 'personal_execute_local');
  assert.equal(executed.length, 1);
  assert.deepEqual(executed[0][2], { assistantId: 'a1', assistantHostId: 'vps', operation: op.operation });
  const posted = log.filter(([, cmd]) => cmd === 'personal_machine_result');
  assert.equal(posted.length, 1);
  assert.deepEqual(posted[0][2], { assistantId: 'a1', hostId: 'mac-1', taskId: 't1', opId: 'o1', exitCode: 0, output: 'hi\n' });
});

test('a command that fails here is posted back as an error, not as a result', async () => {
  const log = [];
  const vps = fakeBackend('vps', log, {
    personal_machine_claim: () => [op],
    personal_machine_result: () => ({}),
  });
  const local = fakeBackend('local', log, { personal_execute_local: () => { throw new Error('Folder is missing'); } });
  await runMachineBridge({ local, vps, assistantId: 'a1', assistantHostId: 'vps', localHostId: 'mac-1' });
  const posted = log.filter(([, cmd]) => cmd === 'personal_machine_result');
  assert.equal(posted.length, 1);
  assert.deepEqual(posted[0][2], { assistantId: 'a1', hostId: 'mac-1', taskId: 't1', opId: 'o1', error: 'Folder is missing' });
});

test('linking this Mac allows the folder here first, then tells the assistant host', async () => {
  const log = [];
  const local = fakeBackend('local', log, {
    personal_machine_allow: (args) => ({ hostId: 'mac-1', assistantId: args.assistantId, assistantHostId: args.assistantHostId, folder: '/Users/me/apex-assistant' }),
  });
  const vps = fakeBackend('vps', log, { personal_machine_link: () => ({ assistant: { id: 'a1' } }) });
  const linked = await linkThisMacOn({ local, vps, assistantId: 'a1', assistantHostId: 'vps', folder: '~/apex-assistant' });
  assert.deepEqual(log.map(([who, cmd]) => `${who}:${cmd}`), ['local:personal_machine_allow', 'vps:personal_machine_link']);
  assert.deepEqual(log[1][2], { assistantId: 'a1', hostId: 'mac-1', name: 'Mac', folder: '/Users/me/apex-assistant' });
  assert.equal(linked.hostId, 'mac-1');
});

test('if the Mac refuses the folder, the assistant host is not told', async () => {
  const log = [];
  const local = fakeBackend('local', log, { personal_machine_allow: () => { throw new Error('Folder is outside your home'); } });
  const vps = fakeBackend('vps', log, { personal_machine_link: () => ({ assistant: { id: 'a1' } }) });
  await assert.rejects(linkThisMacOn({ local, vps, assistantId: 'a1', assistantHostId: 'vps', folder: '/etc' }), /outside your home/);
  assert.deepEqual(log.map(([who, cmd]) => `${who}:${cmd}`), ['local:personal_machine_allow']);
});

test('linking for threads runs key -> remote link -> local allow and passes carrierId and endpoint', async () => {
  const log = [];
  const caps = [PERSONAL_MACHINE_THREADS_CAPABILITY];
  const local = fakeBackend('local', log, {
    personal_link_key: (args) => ({ linkId: 'link-1', publicId: 'a'.repeat(64), folder: args.folder.replace('~', '/Users/me') }),
    personal_machine_allow: (args) => ({ hostId: 'pc-1', assistantId: args.assistantId, assistantHostId: args.assistantHostId, folder: args.folder }),
  }, caps);
  const vps = fakeBackend('vps', log, {
    personal_machine_link: () => ({ assistant: { id: 'a1', hostId: 'vps', revision: 2 } }),
  }, caps);
  const res = await linkThisMachineForThreadsOn({
    local,
    vps,
    assistantId: 'a1',
    assistantHostId: 'vps',
    localHostId: 'pc-1',
    folder: '~/apex-assistant',
    alfredEndpointId: 'b'.repeat(64),
    alfredAddrs: ['127.0.0.1:41641'],
    localName: 'PC',
    remoteName: 'VPS',
    os: 'windows',
  });
  assert.deepEqual(log.map(([who, cmd]) => `${who}:${cmd}`), [
    'local:personal_link_key',
    'vps:personal_machine_link',
    'local:personal_machine_allow',
  ]);
  assert.deepEqual(log[1][2], {
    assistantId: 'a1',
    hostId: 'pc-1',
    name: 'PC',
    folder: '/Users/me/apex-assistant',
    linkId: 'link-1',
    carrierId: 'a'.repeat(64),
    os: 'windows',
  });
  assert.deepEqual(log[2][2], {
    assistantId: 'a1',
    assistantHostId: 'vps',
    folder: '/Users/me/apex-assistant',
    linkId: 'link-1',
    alfredEndpointId: 'b'.repeat(64),
    alfredAddrs: ['127.0.0.1:41641'],
  });
  assert.equal(res.linkId, 'link-1');
  assert.equal(res.carrierId, 'a'.repeat(64));
});

test('linking for threads undoes the remote link when local allow fails', async () => {
  const log = [];
  const caps = [PERSONAL_MACHINE_THREADS_CAPABILITY];
  const local = fakeBackend('local', log, {
    personal_link_key: () => ({ linkId: 'link-2', publicId: 'c'.repeat(64) }),
    personal_machine_allow: () => { throw new Error('User cancelled local approval'); },
  }, caps);
  const vps = fakeBackend('vps', log, {
    personal_machine_link: () => ({ assistant: { id: 'a1', hostId: 'vps', revision: 2 } }),
    personal_machine_unlink: () => ({ assistant: { id: 'a1', hostId: 'vps', revision: 3 } }),
  }, caps);
  await assert.rejects(
    linkThisMachineForThreadsOn({
      local,
      vps,
      assistantId: 'a1',
      assistantHostId: 'vps',
      localHostId: 'pc-1',
      folder: '/Users/me/apex-deck',
      alfredEndpointId: 'b'.repeat(64),
      localName: 'PC',
      remoteName: 'VPS',
    }),
    /User cancelled local approval/,
  );
  assert.deepEqual(log.map(([who, cmd]) => `${who}:${cmd}`), [
    'local:personal_link_key',
    'vps:personal_machine_link',
    'local:personal_machine_allow',
    'vps:personal_machine_unlink',
  ]);
  assert.equal(log.at(-1)[2].linkId, 'link-2', 'only the link that failed is undone, never a newer one');
});

test('test 12: missing personal_machine_threads_v1 on either side changes nothing and shows Update Deck line', async () => {
  const log = [];
  const modern = fakeBackend('modern', log, {}, [PERSONAL_MACHINE_THREADS_CAPABILITY]);
  const older = fakeBackend('older', log, {}, ['personal_assistant']);
  assert.equal(machineThreadsUpdateLine(modern, 'MacBook', older, 'VPS'), 'Update Deck on VPS');
  assert.equal(machineThreadsUpdateLine(older, 'MacBook', modern, 'VPS'), 'Update Deck on MacBook');
  assert.equal(machineThreadsUpdateLine(modern, 'MacBook', modern, 'VPS'), undefined);

  await assert.rejects(
    linkThisMachineForThreadsOn({
      local: modern,
      vps: older,
      assistantId: 'a1',
      assistantHostId: 'vps',
      localHostId: 'mac-1',
      folder: '/Users/me/repo',
      alfredEndpointId: 'b'.repeat(64),
      localName: 'MacBook',
      remoteName: 'VPS',
    }),
    /Update Deck on VPS/,
  );
  await assert.rejects(
    linkThisMachineForThreadsOn({
      local: older,
      vps: modern,
      assistantId: 'a1',
      assistantHostId: 'vps',
      localHostId: 'mac-1',
      folder: '/Users/me/repo',
      alfredEndpointId: 'b'.repeat(64),
      localName: 'MacBook',
      remoteName: 'VPS',
    }),
    /Update Deck on MacBook/,
  );
  assert.equal(log.length, 0, 'no RPCs may be sent when either side lacks personal_machine_threads_v1');
});

test('runMachineBridge stays single-command only and never calls personal_machine_sync', async () => {
  const log = [];
  const vps = fakeBackend('vps', log, {
    personal_machine_claim: () => [op],
    personal_machine_result: () => ({}),
  });
  const local = fakeBackend('local', log, {
    personal_execute_local: () => ({ exitCode: 0, output: 'ok' }),
  });
  await runMachineBridge({ local, vps, assistantId: 'a1', assistantHostId: 'vps', localHostId: 'mac-1' });
  assert.equal(log.some(([, cmd]) => cmd === 'personal_machine_sync'), false);
});

test('a Linux computer is not recorded as a Mac', () => {
  assert.equal(thisMachineOs('Linux x86_64 Mozilla/5.0 (X11; Linux x86_64)'), 'linux');
  assert.equal(thisMachineOs('MacIntel Mozilla/5.0 (Macintosh)'), 'macos');
});
