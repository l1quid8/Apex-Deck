// Saved hosts: other machines running apex-daemon, reached with the system
// `ssh` and the keys, agent and ~/.ssh/config already set up for it. Deck
// never asks for or keeps a password.

import fs from 'node:fs';
import { validPairedHost } from './hostPairing.mjs';
import { attachCommand } from './sshBootstrap.mjs';

/** This computer's id; it's always there and never saved. */
export const LOCAL = 'local';
export const LOCAL_NAME = process.platform === 'win32' ? 'This PC' : 'This Mac';

const COMMAND = /^[\w@%+=:,./~-]+$/;
const UNIX_PATH = /^\/[\p{L}\p{N} _@%+=:,./~'-]+$/u;
const WINDOWS_PATH = /^[a-z]:[\\/][^:"<>|?*\p{Cc}]+$/iu;

/**
 * The host as it will be saved, or an Error with words to show. `taken`
 * holds the names of the other hosts.
 */
export function validHost({ name, ssh, command, port, sshOs }, taken) {
  const destination = String(ssh ?? '').trim();
  // ssh would read a leading "-" as an option, and anything with spaces or
  // control characters is not one destination.
  if (!destination || destination.startsWith('-') || /[\s\p{Cc}]/u.test(String(ssh ?? '')) || /[;&|`$()<>'"\\]/.test(destination)) {
    throw new Error('Use an SSH destination such as me@vps.example.com, or a Host name from ~/.ssh/config.');
  }
  const daemon = command === undefined || command === null ? 'apex-daemon' : String(command).trim();
  if (sshOs !== undefined && !['Linux', 'Darwin', 'Windows'].includes(sshOs)) throw new Error('The SSH host has an unsupported operating system.');
  const platformPath = sshOs === 'Windows' ? WINDOWS_PATH.test(daemon) : sshOs && UNIX_PATH.test(daemon);
  if (!COMMAND.test(daemon) && !platformPath) throw new Error('The daemon command must be a program name or an absolute path.');
  const label = String(name ?? '').trim();
  if (!label) throw new Error('Give the host a name.');
  if (label.length > 40) throw new Error('Keep the name to 40 characters.');
  const lower = label.toLowerCase();
  // Keep the saved-name rule stable across platforms. A saved server named
  // This PC must retain its name and identity when opened on Windows.
  if (lower === 'this mac' || taken.some((other) => other.toLowerCase() === lower)) throw new Error(`There's already a host called ${label}.`);
  if (port !== undefined && (!Number.isInteger(port) || port < 1 || port > 65535)) throw new Error('Use an SSH port from 1 to 65535.');
  return { name: label, ssh: destination, command: daemon, ...(port === undefined ? {} : { port }), ...(sshOs === undefined ? {} : { sshOs }) };
}

/** `ssh` arguments that run the daemon on `host` and attach to it. */
export function sshArgs(host, command = attachCommand(host)) {
  return [
    '-T', '-o', 'BatchMode=yes', '-o', 'ServerAliveInterval=15', '-o', 'ServerAliveCountMax=3', '-o', 'ConnectTimeout=15',
    ...(host.port === undefined ? [] : ['-p', String(host.port)]),
    ...(host.knownHostsFile ? ['-o', 'StrictHostKeyChecking=yes', '-o', `GlobalKnownHostsFile="${host.knownHostsFile.replace(/\\/g, '/').replace(/"/g, '\\"')}" /etc/ssh/ssh_known_hosts /etc/ssh/ssh_known_hosts2`] : []),
    '--', host.ssh, command,
  ];
}

/**
 * The hosts to open windows on at launch: those that had one when Deck last
 * closed (`windows`), else the one last used, else This Mac.
 */
export function windowsAtLaunch(_state) { return [LOCAL]; }

export function assertHostUnused(id, session, references) {
  if (id === LOCAL) throw new Error(`${LOCAL_NAME} cannot be removed.`);
  if (!session || !Array.isArray(session.workspaces) || references == null) throw new Error("Could not verify the saved workspace list; the server was kept.");
  if (session.workspaces.some(w => w.hostId === id) || references.includes(id)) throw new Error("This server has saved workspaces or threads. Remove those references before removing it.");
}

const EMPTY = () => ({ version: 1, hosts: [], last: LOCAL });

/** hosts.json: `{version: 1, hosts, last}`. Unknown fields are kept; hosts that fail `validHost` are dropped with a warning. */
export function loadHosts(file) {
  let raw;
  try {
    raw = fs.readFileSync(file, 'utf8');
  } catch (e) {
    if (e.code === 'ENOENT') return { state: EMPTY(), warnings: [] };
    return { state: EMPTY(), warnings: [`${file} could not be read: ${e.message}`] };
  }
  let saved;
  try {
    saved = JSON.parse(raw);
    if (!saved || typeof saved !== 'object' || Array.isArray(saved)) throw new Error('not an object');
  } catch (e) {
    const aside = `${file}.unreadable-${Date.now()}`;
    fs.renameSync(file, aside);
    return { state: EMPTY(), warnings: [`${file} could not be read (${e.message}); it was moved to ${aside}.`] };
  }
  const warnings = [];
  const hosts = [];
  for (const host of Array.isArray(saved.hosts) ? saved.hosts : []) {
    try {
      if (typeof host?.id !== 'string' || !host.id || host.id === LOCAL || hosts.some(h => h.id === host.id)) throw new Error('it has no unique id');
      hosts.push({ ...host, ...(host.transport === 'paired' ? validPairedHost(host, hosts.map(h => h.name)) : validHost(host, hosts.map((h) => h.name))) });
    } catch (e) {
      warnings.push(`Left out the saved host ${JSON.stringify(host?.name ?? host?.id ?? '')}: ${e.message}`);
    }
  }
  const last = hosts.some((h) => h.id === saved.last) ? saved.last : LOCAL;
  return { state: { ...saved, version: 1, hosts, last }, warnings };
}

export function saveHosts(file, state) {
  const temp = `${file}.tmp-${process.pid}`;
  fs.writeFileSync(temp, JSON.stringify(state, null, 2) + '\n', { mode: 0o600 });
  fs.renameSync(temp, file);
}
