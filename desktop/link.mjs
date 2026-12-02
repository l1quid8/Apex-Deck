// One connection to a daemon, carrying protocol lines: the local socket on
// this Mac, or an `ssh HOST apex-daemon --stdio --attach` child for another.

import { spawn } from 'node:child_process';
import net from 'node:net';
import path from 'node:path';
import { LOCAL_NAME, sshArgs } from './hosts.mjs';
import { lineReader } from './lines.mjs';
import { runCommand } from './connectionSetup.mjs';
import { bootstrapInvocation, startScript } from './sshBootstrap.mjs';

/** How much of a child's stderr becomes the close reason. */
const LAST_WORDS = 2048;

/**
 * Connect to the daemon's socket. `onLine` gets each line and `onClose` the
 * reason, once, however the connection ends (including `close()`).
 */
export function socketLink(socketPath, { onLine, onClose }) {
  return new Promise((resolve, reject) => {
    const socket = net.createConnection(socketPath);
    let why = 'The connection to the host closed.';
    let closed = false;
    const end = () => {
      if (closed) return;
      closed = true;
      onClose(why);
    };
    const read = lineReader(onLine, (problem) => {
      why = problem;
      socket.destroy();
    });
    socket.once('error', reject);
    socket.once('connect', () => {
      socket.off('error', reject);
      socket.on('error', (e) => { why = e.message; });
      socket.on('data', read);
      socket.on('close', end);
      resolve({
        send: (line) => { if (!closed) socket.write(line + '\n'); },
        close: () => socket.destroy(),
      });
    });
  });
}

/**
 * A child speaking the protocol on its stdin and stdout. When it ends, the
 * reason is the end of what it wrote to stderr: ssh's "Permission denied
 * (publickey)." or "Host key verification failed.", or the daemon's own words.
 */
export function childLink(program, args, { onLine, onClose }) {
  const child = spawn(program, args, { stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
  let stderr = '';
  let problem = '';
  let closed = false;
  const read = lineReader(onLine, (why) => {
    problem = why;
    child.kill();
  });
  child.stdout.on('data', read);
  child.stderr.setEncoding('utf8');
  child.stderr.on('data', (text) => { stderr = (stderr + text).slice(-LAST_WORDS * 2); });
  child.stdin.on('error', () => {});
  child.once('error', (e) => { problem ||= e.code === 'ENOENT' ? `There is no ${program} on ${LOCAL_NAME.replace(/^This /, 'this ')}.` : e.message; });
  child.once('close', (code, signal) => {
    if (closed) return;
    closed = true;
    const said = stderr.trim().slice(-LAST_WORDS).trim();
    onClose(problem || said || `${path.basename(program)} stopped (${code === null ? signal : `exit code ${code}`}).`);
  });
  return {
    send: (line) => { if (!closed && child.stdin.writable) child.stdin.write(line + '\n'); },
    close: () => child.kill(),
  };
}

/** `host`'s daemon over SSH. */
export function sshLink(host, handlers) {
  return childLink('ssh', sshArgs(host), handlers);
}

export async function restartSavedDaemon(host, signal, run = runCommand) {
  if (!host.daemonHostId) throw new Error('The saved Deck host has no verified identity.');
  const exec = (command, stdin) => run('ssh', sshArgs(host, command), { signal, stdin });
  let os = host.sshOs;
  if (!os) {
    const detected = await exec('uname -s');
    os = detected.stdout?.trim();
    if (detected.code !== 0 || !['Darwin', 'Linux'].includes(os)) {
      throw new Error(detected.stderr?.trim() || 'The saved SSH host did not report its operating system.');
    }
  }
  const { command, stdin } = bootstrapInvocation(startScript(host.command, os, host.daemonHostId), os);
  const result = await exec(command, stdin);
  if (result.code !== 0) throw new Error(result.stderr?.trim() || 'The saved Deck host could not start.');
}

/** Reconnect once when the pinned store's daemon reports that it is stopped.
 * The outer verified link admits only the pending hello until identity passes. */
export function savedSshLink(host, handlers, { open = sshLink, restart = restartSavedDaemon } = {}) {
  if (!host.daemonHostId) return open(host, handlers);
  const controller = new AbortController();
  let child;
  let closed = false, retried = false, replied = false;
  let hello;
  const finish = reason => {
    if (closed) return;
    closed = true;
    controller.abort();
    handlers.onClose(reason);
  };
  const callbacks = {
    onLine(line) {
      if (closed) return;
      replied = true;
      hello = undefined;
      handlers.onLine(line);
    },
    async onClose(reason) {
      if (closed) return;
      if (retried || replied || !/^(?:apex-daemon: )?no apex-daemon is running for /m.test(reason)) {
        finish(reason);
        return;
      }
      retried = true;
      child = undefined;
      try {
        await restart(host, controller.signal);
        if (closed) return;
        child = open(host, callbacks);
        if (hello !== undefined) child.send(hello);
      } catch (error) { finish(error.message); }
    },
  };
  child = open(host, callbacks);
  return {
    send(line) {
      if (closed) return;
      if (!replied) hello = line;
      child?.send(line);
    },
    close() {
      finish('The connection to the host closed.');
      child?.close();
    },
  };
}
