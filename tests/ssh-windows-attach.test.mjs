import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { once } from 'node:events';
import readline from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { attachCommand } from '../desktop/sshBootstrap.mjs';

// Exercise the exact PowerShell command that OpenSSH starts. A one-way
// probe cannot detect a PowerShell wrapper that swallows stdin or buffers replies.
test('Windows SSH attach exchanges two frames before stdin closes', {
  skip: process.platform !== 'win32', timeout: 60000,
}, async t => {
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'deck-ssh-pipe-'));
  const env = { ...process.env, HOME: home, USERPROFILE: home, APPDATA: home };
  const bin = path.resolve('target/debug/apex-daemon.exe');
  const data = execFileSync(bin, ['data-dir'], { env, encoding: 'utf8' }).trim();
  const server = spawn(bin, ['serve', '--local-only'], { env, stdio: 'ignore' });
  const children = [server];
  t.after(async () => {
    await Promise.all(children.map(async child => {
      if (child.exitCode !== null || child.signalCode !== null) return;
      const closed = once(child, 'close');
      child.kill();
      await closed;
    }));
    await fs.rm(home, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  });
  const until = Date.now() + 20000;
  while (!(await fs.stat(path.join(data, 'daemon.json')).catch(() => null))) {
    assert.equal(server.exitCode, null, 'daemon exited before startup');
    assert.ok(Date.now() < until, 'daemon startup timed out');
    await delay(50);
  }
  const [exe, ...args] = attachCommand({ command: bin, sshOs: 'Windows' }).split(' ');
  const relay = spawn(exe, args, { env, stdio: ['pipe', 'pipe', 'inherit'] });
  children.unshift(relay);
  const lines = readline.createInterface({ input: relay.stdout })[Symbol.asyncIterator]();
  for (const [id, cmd, args] of [[0, 'hello', { protocol: 1 }], [1, 'chat_list', {}]]) {
    relay.stdin.write(JSON.stringify({ id, cmd, args }) + '\n');
    const timeout = setTimeout(() => relay.kill(), 10000);
    try {
      const frame = JSON.parse((await lines.next()).value);
      assert.equal(frame.id, id);
      assert.ok(frame.ok, frame.err);
    } finally { clearTimeout(timeout); }
  }
  relay.stdin.end();
});
