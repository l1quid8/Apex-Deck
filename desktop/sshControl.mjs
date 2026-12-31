import { createPrivateKey, createPublicKey } from 'node:crypto';
import { OFFICIAL_RELAYS } from '../shared/relayUrl.mjs';
import { verifiedCalls } from './verifiedCalls.mjs';

// Keep ordinary traffic and subscriptions on SSH. Only route commands that
// the desktop already supports on a paired machine. Never replay a write.
const actions = new Set([
  'room_thread_git_action', 'room_fork', 'room_mount', 'room_forget_allowed',
  'sub_thread_create', 'refresh_tool_servers',
  'project_triage_review', 'project_triage_feedback', 'project_triage_dispatch_review',
  'project_triage_merge', 'project_triage_ready',
]);
// Linux also accepts these on its terminal surface. Keep existing SSH
// functionality before enrollment and use Control once connected.
const terminal = new Set([
  'room_add_participant', 'room_update_participant', 'room_remove_participant',
  'room_set_plan', 'room_set_options', 'room_runner_start', 'room_runner_action',
  'room_decide', 'room_answer',
]);
// Sidebar reads and cross-machine search must never pop an enrollment dialog.
const reads = new Set(['search_open', 'project_triage_queue', 'project_triage_diff', 'project_triage_reviewers', 'linked_thread_query']);
const enrolling = new Set();
const needsControl = () => Object.assign(new Error('Use a thread Git action to enable Control on this Mac first.'), { needsControl: true });

// The remote-client bridge uses this Ed25519 seed as its Iroh identity.
export function desktopEndpoint(key) {
  const privateKey = createPrivateKey({
    key: Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), Buffer.from(key)]),
    format: 'der', type: 'pkcs8',
  });
  return Buffer.from(createPublicKey(privateKey).export({ format: 'jwk' }).x, 'base64url').toString('hex');
}

async function enroll({ ssh, endpoint, device, pair, signal, guard }) {
  const { invitation, link } = await ssh.call('pair_start', {}, undefined, guard);
  let pipe, timer, approved = false;
  try {
    if (!invitation || typeof link !== 'string' || !link || link.length > 16384) throw new Error('Invalid pairing invitation.');
    const code = Promise.withResolvers();
    const done = Promise.withResolvers();
    const failed = Promise.withResolvers();
    const stop = () => failed.reject(new Error('Control setup stopped before the connection was verified.'));
    timer = setTimeout(stop, 60000);
    signal.addEventListener('abort', stop, { once: true });
    try {
      guard();
      pipe = pair(link, event => {
        if (event.type === 'pairCode') code.resolve(event.code);
        if (event.type === 'pairDone') done.resolve(event);
        if (event.type === 'closed') stop();
      });
      const [claim, shown] = await Promise.race([
        Promise.all([ssh.call('pair_wait', { invitation }), code.promise]), failed.promise,
      ]);
      if (typeof shown !== 'string' || !/^\d{3} \d{3}$/.test(shown) || claim.code !== shown ||
          !claim.claim_id || claim.phone_id !== device || claim.previously_revoked_at != null) {
        throw new Error('The pairing identity or code changed, or this Mac was revoked. Control was not granted.');
      }
      const [, made] = await Promise.race([
        Promise.all([ssh.call('pair_approve', { invitation, claim_id: claim.claim_id }, undefined, guard), done.promise]),
        failed.promise,
      ]);
      approved = true;
      if (made.hostId !== ssh.hostId || made.hostEndpointId !== endpoint || made.tier !== 'full') {
        throw new Error('The paired machine or Control grant did not match.');
      }
      return made;
    } finally { signal.removeEventListener('abort', stop); }
  } finally {
    clearTimeout(timer);
    pipe?.close();
    if (!approved && invitation) await ssh.call('pair_cancel', { invitation }).catch(() => {});
  }
}

async function control({ host, openSsh, openPaired, pair, device, confirm, focused, signal, guard }, interactive, gitClick) {
  const hostId = host.daemonHostId;
  if (!hostId) throw new Error('Reconnect to verify the SSH machine first.');
  const ssh = await verifiedCalls({ open: openSsh, hostId, signal, timeoutMs: 60000 });
  let target;
  try {
    const info = await ssh.call('remote_info', {});
    if (!info.enabled || !/^[a-f0-9]{64}$/.test(info.endpoint_id)) throw new Error('Enable phone connections on this machine to use Control.');
    if (!OFFICIAL_RELAYS.includes(info.relay)) throw new Error('Pair this machine manually to confirm its custom relay.');
    const registry = await ssh.call('devices_list', {});
    const endpoint = info.endpoint_id;
    if (registry.devices.some(d => d.endpointId === device)) {
      target = { hostEndpointId: endpoint, addrs: info.advertise, relay: info.relay };
    } else {
      if (!interactive) throw needsControl();
      if (registry.revoked.some(d => d.endpointId === device)) throw new Error('This Mac was revoked. Pair it manually to restore access.');
      if (enrolling.has(hostId)) throw new Error('Control setup is already in progress.');
      enrolling.add(hostId);
      try {
        const trust = await ssh.call('trust_status', {});
        if (trust.platform !== 'linux' || !trust.trusted || !trust.epoch) throw new Error('Automatic setup requires a trusted Linux machine.');
        guard();
        if (!gitClick && !await confirm(host)) throw new Error('Control setup cancelled. No action was sent.');
        const enrollmentGuard = () => {
          guard();
          if (gitClick && !focused()) throw new Error('Return to the original Deck window and click the Git action again.');
        };
        enrollmentGuard();
        target = await enroll({ ssh, endpoint, device, pair, signal, guard: enrollmentGuard });
      } finally { enrolling.delete(hostId); }
    }
  } finally { ssh.close(); }
  guard();
  return verifiedCalls({ hostId, paired: true, signal, timeoutMs: 120000,
    open: handlers => openPaired(target, handlers, signal) });
}

// One verified device session per live SSH generation. The outer verifiedLink
// admits only hello until it has bound the saved host to the daemon.
export function sshControlLink({ openSsh, handlers, current, ...deps }) {
  const controller = new AbortController();
  const { signal } = controller;
  let session, opening, interactiveSetup = false, pinned, unpaired = false;
  const ssh = openSsh({ ...handlers, onClose(reason) { controller.abort(); handlers.onClose(reason); } });
  function guard() {
    const now = current();
    if (signal.aborted || !now || !pinned || ['id','daemonHostId','ssh','port','command','sshOs','transport','name'].some(k => now[k] !== pinned[k])) {
      throw new Error('The SSH connection changed. Reconnect and check the action again.');
    }
  }
  async function send({ cmd, args, id }, gitClick) {
    let dispatched = false;
    try {
      pinned ??= current();
      guard();
      if (!session?.connected) {
        if (cmd === 'search' || cmd === 'search_cancel') throw new Error('Reopen search on this machine.');
        const interactive = actions.has(cmd);
        while (interactive && opening) {
          if (interactiveSetup) throw new Error('Control setup is in progress. Wait for it to finish before starting another action.');
          // A background read may have discovered that enrollment is needed.
          await opening.catch(() => {});
          guard();
        }
        if (!session?.connected) {
          if (!opening) {
            if (!interactive && unpaired) throw needsControl();
            interactiveSetup = interactive;
            opening = control({ ...deps, device: deps.device(), host: pinned, openSsh, signal, guard }, interactive, gitClick)
              .then(wire => { session = wire; unpaired = false; })
              .catch(error => { if (error.needsControl) unpaired = true; throw error; })
              .finally(() => { opening = null; });
          }
          await opening;
        }
      }
      const ok = await session.call(cmd, args, undefined, () => { guard(); dispatched = true; });
      if (!signal.aborted) handlers.onLine(JSON.stringify({ id, ok }));
    } catch (error) {
      if (signal.aborted) return;
      let err = error.message;
      if (error.needsControl && cmd === 'search_open') err = 'Search needs this machine paired. Enable Control from a thread Git action.';
      if (dispatched && (actions.has(cmd) || terminal.has(cmd)) && !error.refused) err = 'The connection closed before Deck received the result. Check the action on the host before retrying.';
      handlers.onLine(JSON.stringify({ id, err }));
    }
  }
  return {
    send(line, gitClick) {
      const frame = JSON.parse(line);
      if (actions.has(frame.cmd) || reads.has(frame.cmd) || frame.cmd === 'search' || frame.cmd === 'search_cancel'
          || (session?.connected && terminal.has(frame.cmd))) void send(frame, gitClick === true && frame.cmd === 'room_thread_git_action');
      else ssh.send(line);
    },
    close() { controller.abort(); ssh.close(); },
  };
}
