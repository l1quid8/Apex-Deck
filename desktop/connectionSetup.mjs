// Guided desktop SSH setup. Tickets bind each approval to the exact checked
// destination. Nothing is saved until a real daemon hello passes verification.
import { execFile } from 'node:child_process';
import crypto from 'node:crypto';
import { validHost } from './hosts.mjs';
import { bootstrapInvocation, daemonRelease, installScript, installerPath, probeCommand, startScript } from './sshBootstrap.mjs';
import { channel } from './channel.mjs';

export { installScript, startScript };
export const linuxRelease = (arch, signal) => daemonRelease(arch, signal);

export function setupFields(fields = {}) {
  const ssh = typeof fields.ssh === 'string' ? fields.ssh.trim() : '';
  const command = typeof fields.command === 'string' ? fields.command.trim() : fields.command;
  const pathType = typeof command === 'string' && /^[a-z]:[\\/]/i.test(command) ? 'Windows'
    : typeof command === 'string' && command.startsWith('/') ? 'Linux' : undefined;
  const { sshOs: _pathType, ...host } = validHost({
    ...fields, command, ssh, sshOs: pathType, name: fields.name?.trim() || ssh.split('@').at(-1)?.slice(0, 40),
  }, []);
  if (fields.port !== undefined && (!Number.isInteger(fields.port) || fields.port < 1 || fields.port > 65535)) throw new Error('Use an SSH port from 1 to 65535.');
  return { ...host, ...(fields.port === undefined ? {} : { port: fields.port }) };
}

export function runCommand(program, args, { signal, stdin, timeout = 30000 } = {}) {
  return new Promise((resolve, reject) => {
    const child = execFile(program, args, { signal, timeout, maxBuffer: 1024 * 1024, windowsHide: true, env: { ...process.env, LC_ALL: 'C' } }, (error, stdout, stderr) => {
      if (signal?.aborted) return reject(new Error('Setup cancelled.'));
      if (error && (typeof error.code !== 'number' || error.killed)) return reject(new Error(error.killed ? 'SSH timed out. Check the address and try again.' : error.message));
      resolve({ code: error?.code ?? 0, stdout, stderr });
    });
    if (stdin !== undefined) {
      child.stdin?.on('error', () => {});
      child.stdin?.end(stdin, 'utf8');
    }
  });
}

export function createConnectionSetup({ run = runCommand, remember, verify, save, release = daemonRelease, sshOptions = [] }) {
  const tickets = new Map();
  const active = state => {
    if (!tickets.has(state.ticket) || state.controller.signal.aborted) throw new Error('Setup cancelled.');
  };
  const get = ticket => {
    const state = tickets.get(ticket);
    if (!state) throw new Error('This setup expired. Check the connection again.');
    active(state);
    return state;
  };
  const cancel = ticket => {
    const state = tickets.get(ticket);
    if (!state) return;
    clearTimeout(state.timer);
    tickets.delete(ticket);
    state.controller.abort();
  };
  const args = (state, command) => ['-T', '-o', 'BatchMode=yes', '-o', 'StrictHostKeyChecking=yes', '-o', 'ConnectTimeout=15', '-o', 'ServerAliveInterval=15', '-o', 'ServerAliveCountMax=3', ...sshOptions, ...(state.host.port ? ['-p', String(state.host.port)] : []), '--', state.host.ssh, command];
  const exec = (state, command, timeout, stdin) => run('ssh', args(state, command), { signal: state.controller.signal, timeout, stdin });
  const scriptExec = (state, script, os, timeout) => {
    const { command, stdin } = bootstrapInvocation(script, os);
    return exec(state, command, timeout, stdin);
  };
  const inspect = async state => {
    const system = await exec(state, 'uname -s');
    active(state);
    if (system.code === 255) throw new Error(system.stderr?.trim() || 'SSH sign-in failed. Check the username and authorized SSH key.');
    const posix = system.code === 0 && ['Linux', 'Darwin'].includes(system.stdout.trim());
    const result = await scriptExec(state, probeCommand(state.host.command, !posix), posix ? system.stdout.trim() : 'Windows');
    active(state);
    if (result.code !== 0) throw new Error(result.stderr?.trim() || 'Deck could not check the remote operating system.');
    const info = Object.fromEntries(result.stdout.trim().split(/\r?\n/).flatMap(line => {
      const match = /^(os|arch|home|bin)=(.*)$/.exec(line);
      return match ? [[match[1], match[2]]] : [];
    }));
    if (info.os !== (posix ? system.stdout.trim() : 'Windows')) throw new Error('SSH setup supports Linux, macOS and Windows.');
    state.host.sshOs = info.os;
    if (info.bin) state.host.command = validHost({ ...state.host, command: info.bin }, []).command;
    else if (state.host.command !== 'apex-daemon') throw new Error('The custom daemon command was not found. Check its path in Advanced.');
    else if (channel.nightly && info.os !== 'Linux') throw new Error('Install Deck Nightly on the other machine, then check this connection again.');
    if (!info.bin) state.installPath = validHost({ ...state.host, command: installerPath(info) }, []).command;
    state.info = info;
    state.phase = info.bin ? 'ready' : 'install';
    return { kind: state.phase, ticket: state.ticket, name: state.host.name, os: info.os };
  };
  return {
    async check(fields) {
      if (tickets.size >= 8) throw new Error('Close another connection setup before starting a new one.');
      const state = { ticket: crypto.randomUUID(), host: setupFields(fields), controller: new AbortController(), phase: 'checking' };
      state.timer = setTimeout(() => cancel(state.ticket), 15 * 60 * 1000);
      state.timer.unref?.();
      tickets.set(state.ticket, state);
      try {
        try { return await inspect(state); }
        catch (error) {
          if (!/No .* host key is known .*strict checking/i.test(error.message)) throw error;
        }
        // Only an unknown key reaches here. Changed keys never offer Trust.
        const config = await run('ssh', ['-G', ...(state.host.port ? ['-p', String(state.host.port)] : []), '--', state.host.ssh], { signal: state.controller.signal });
        if (config.code) throw new Error(config.stderr || 'Could not read SSH configuration.');
        const value = key => config.stdout.match(new RegExp(`^${key} (.+)$`, 'm'))?.[1];
        const hostname = value('hostname'), port = value('port');
        if (!hostname || hostname.startsWith('-') || /[\s\r\n]/.test(hostname) || !/^\d+$/.test(port) || +port < 1 || +port > 65535) throw new Error('SSH configuration has no usable host and port.');
        if (value('proxyjump') && value('proxyjump') !== 'none' || value('proxycommand') && value('proxycommand') !== 'none') throw new Error('This SSH proxy needs a trusted host key first. Add its fingerprint to your SSH known_hosts, then retry.');
        const scan = await run('ssh-keyscan', ['-T', '10', '-t', 'ed25519', '-p', port, hostname], { signal: state.controller.signal });
        active(state);
        const key = scan.stdout.split('\n').map(line => line.trim().split(/\s+/)).find(parts => parts[1] === 'ssh-ed25519' && /^[A-Za-z0-9+/]+={0,2}$/.test(parts[2]));
        if (!key) throw new Error('Could not read the SSH fingerprint. Check the address or add its trusted key to SSH configuration.');
        const alias = value('hostkeyalias') || hostname;
        if (/[\s,\r\n]/.test(alias)) throw new Error('SSH HostKeyAlias is not supported by guided trust.');
        state.key = `${value('hostkeyalias') || port === '22' ? alias : `[${alias}]:${port}`} ${key[1]} ${key[2]}\n`;
        state.phase = 'trust';
        return { kind: 'trust', ticket: state.ticket, fingerprint: `SHA256:${crypto.createHash('sha256').update(Buffer.from(key[2], 'base64')).digest('base64').replace(/=+$/, '')}`, algorithm: 'ED25519' };
      } catch (error) { cancel(state.ticket); throw error; }
    },
    async trust(ticket) {
      const state = get(ticket);
      if (state.phase !== 'trust') throw new Error('Check this connection again before trusting it.');
      state.phase = 'checking';
      try { await remember(state.key); active(state); return await inspect(state); }
      catch (error) { cancel(ticket); throw error; }
    },
    async finish(ticket) {
      const state = get(ticket);
      if (!['ready', 'install'].includes(state.phase)) throw new Error('Check and trust the connection before continuing.');
      const install = state.phase === 'install';
      state.phase = 'finishing';
      try {
        if (install) {
          const asset = await release(state.info.arch, state.controller.signal, state.info.os);
          active(state);
          state.host.command = state.installPath;
          const script = installScript(asset, state.host.command, state.info.os);
          const result = await scriptExec(state, script, state.info.os, 660000);
          active(state);
          if (result.code !== 0) throw new Error(result.stderr?.trim() || 'Deck could not be installed. No host was added.');
        }
        const script = startScript(state.host.command, state.info.os);
        const started = await scriptExec(state, script, state.info.os);
        active(state);
        if (started.code !== 0) throw new Error(started.stderr?.trim() || 'The Deck host service did not start. No host was added.');
        const identity = await verify(state.host, state.controller.signal);
        active(state);
        return await save({ ...state.host, daemonHostId: identity.daemonHostId });
      } finally { cancel(ticket); }
    },
    cancel,
    dispose() { for (const ticket of tickets.keys()) cancel(ticket); },
  };
}
