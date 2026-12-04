import test from 'node:test';
import assert from 'node:assert/strict';
import { execFile, execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { once } from 'node:events';
import readline from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { attachCommand, bootstrapInvocation } from '../desktop/sshBootstrap.mjs';
import { launcherScript, taskArguments } from '../desktop/winLogonTask.mjs';
import { desktopProbe } from '../src/phone/desktopSshBootstrap.ts';

test('Windows accepts the iPhone bootstrap probe while SSH stdin remains open', {
  skip: process.platform !== 'win32',
}, async () => {
  const probe = await fs.readFile(new URL('../shared/ssh-bootstrap/probe.ps1', import.meta.url), 'utf8');
  // Exercise an input larger than cmd.exe's command line cap. The phone's
  // native SSH exec writes its input and waits for the command to finish.
  const windowsProbe = '#' + 'x'.repeat(8192) + '\n' + probe;
  const { command, stdin } = desktopProbe('Windows', 'stable', { windowsProbe });
  assert.ok(command.length < 8192);
  const [exe, ...args] = command.split(' ');
  const stdout = await new Promise((resolve, reject) => {
    const child = execFile(exe, args, { timeout: 20000, encoding: 'utf8' }, (error, output) => {
      if (error) reject(error);
      else resolve(output);
    });
    child.stdin.on('error', reject);
    child.stdin.write(stdin);
  });
  assert.match(stdout, /^os=Windows\r?\narch=.+\r?\nhome=.+\r?\nbin=/);
});

test('Windows Nightly finds the installed daemon and validates its logon task before start', {
  skip: process.platform !== 'win32',
}, async t => {
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'deck-ssh-nightly-'));
  t.after(() => fs.rm(home, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }));
  const programFiles = path.join(home, 'Program Files');
  const bin = path.join(programFiles, 'Apex Deck Nightly', 'resources', 'bin', 'apex-daemon-nightly.exe');
  await fs.mkdir(path.dirname(bin), { recursive: true });
  await fs.copyFile('target/debug/apex-daemon.exe', bin);
  const env = { ...process.env, ProgramW6432: programFiles, ProgramData: home, HOME: home, USERPROFILE: home, APPDATA: home };
  const values = {
    apex_command: 'apex-daemon-nightly',
    apex_default: 'apex-daemon-nightly',
    apex_product: 'Apex Deck Nightly',
    apex_windows_name: 'apex-daemon-nightly.exe',
    apex_windows_launcher: 'apex-daemon-nightly-launch.cmd',
    apex_bin: bin,
    apex_task: 'ApexDeckNightlyDaemon',
  };
  const run = script => {
    const assignments = Object.entries(values).map(([name, value]) => '$' + name + " = '" + value.replaceAll("'", "''") + "'\n").join('');
    const { command, stdin } = bootstrapInvocation(assignments + script, 'Windows');
    const [exe, ...args] = command.split(' ');
    return execFileSync(exe, args, { env, input: stdin, encoding: 'utf8', stdio: 'pipe', timeout: 20000 });
  };
  const script = name => fs.readFile(new URL('../shared/ssh-bootstrap/' + name, import.meta.url), 'utf8');
  assert.ok(run(await script('probe.ps1')).includes('bin=' + bin));

  const start = await script('start.ps1');
  const fakeTask = String.raw`
function Get-ScheduledTask {
    @{
        Principal = @{ UserId = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value; RunLevel = 'Limited'; LogonType = 'Interactive' }
        Actions = @(@{ Execute = '%SystemRoot%\System32\conhost.exe'; Arguments = $test_arguments })
    }
}
function Start-ScheduledTask { throw 'validated task start' }
`;
  const runTask = args => {
    values.test_arguments = args;
    return run(fakeTask + start);
  };
  assert.throws(() => runTask(taskArguments({ bin, env })), /validated task start/);
  assert.throws(() => runTask(taskArguments({ bin, dataDir: path.join(home, 'wrong-store'), env })), /different daemon command or store/);

  const logFile = path.join(home, 'apex-daemon.log');
  const launcher = path.join(home, values.apex_windows_launcher);
  const args = taskArguments({ bin, logFile, env }).replace('apex-daemon-launch.cmd', values.apex_windows_launcher);
  await fs.writeFile(launcher, launcherScript({ bin, logFile }));
  assert.throws(() => runTask(args), /validated task start/);
  await fs.appendFile(launcher, 'echo unexpected\r\n');
  assert.throws(() => runTask(args), /different daemon command or store/);
});

// Exercise the exact PowerShell command that OpenSSH starts. A one-way
// probe cannot detect a PowerShell wrapper that swallows stdin or buffers replies.
test('Windows SSH attach exchanges live requests before stdin closes', {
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
  for (const [id, cmd, args] of [[0, 'hello', { protocol: 1 }], [1, 'voice_server_status', {}], [2, 'chat_list', {}]]) {
    relay.stdin.write(JSON.stringify({ id, cmd, args }) + '\n');
    const timeout = setTimeout(() => relay.kill(), 10000);
    try {
      const frame = JSON.parse((await lines.next()).value);
      assert.equal(frame.id, id);
      if (cmd === 'chat_list') {
        // This isolated daemon has no broker enrollment for its temporary store.
        assert.equal(frame.err, 'Host does not own this protected provenance scope');
      } else if (cmd === 'hello') {
        assert.equal(frame.ok?.protocol, 1, frame.err);
      } else {
        assert.equal(typeof frame.ok?.supported, 'boolean', frame.err);
      }
    } finally { clearTimeout(timeout); }
  }
  relay.stdin.end();
});
