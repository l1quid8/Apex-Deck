import { validHost } from './hosts.mjs';
import { agentMoveRoute } from './hostLinks.mjs';
import { normalizeRelayUrl } from '../shared/relayUrl.mjs';

const pairedAlfredCommands = new Map([
  ['personal_handoff_control', 'assistant_conversation_handoff_v1'],
  ['personal_task_lifecycle', 'assistant_task_lifecycle_v1'],
  ['personal_chat_reply_checked', 'alfred_chat_work_v1'],
  ['personal_decide_checked', 'alfred_task_controls_v1'],
  ['personal_cancel_checked', 'alfred_task_controls_v1'],
  ['personal_send_checked', 'alfred_delivery_v1'],
  ['personal_reply_cancel', 'alfred_reply_stop_v1'],
  ['personal_create', 'assistant_workspace_v4'],
  ['personal_transfer', 'alfred_owner_transfer_v1'],
  ['personal_machine_copy', 'alfred_machine_v2'],
  ['personal_project_request', 'alfred_remote_projects_v1'],
]);
export const usesPairedAlfred = cmd => pairedAlfredCommands.has(cmd);

const revision = value => Number.isSafeInteger(value) && value >= 0;
const identifier = value => typeof value === 'string' && !!value.trim();
function pairedWorkAction({ cmd, args }) {
  if (!identifier(args.assistantId) || !revision(args.expectedRevision)) return false;
  const common = ['expectedHostId', 'assistantId', 'expectedRevision', 'action'];
  if (cmd === 'personal_handoff_control') {
    const fields = [...common, 'requestId', 'taskId', 'expectedTaskRevision'];
    return args.action === 'stop' && identifier(args.requestId) && identifier(args.taskId)
      && revision(args.expectedTaskRevision) && Object.keys(args).every(key => fields.includes(key));
  }
  const task = args.task;
  return ['delete', 'restore'].includes(args.action) && task?.source === 'delegated'
    && identifier(task.taskId) && revision(task.revision) && Object.keys(task).every(key => ['source', 'taskId', 'revision'].includes(key))
    && Object.keys(args).every(key => key === 'task' || common.includes(key));
}

export function checkWelcome(expectedId, welcome) {
  if (!welcome || welcome.protocol !== 1) throw new Error('The host protocol is incompatible.');
  if (typeof welcome.host_id !== 'string' || !welcome.host_id.trim()) throw new Error('The host has no valid daemon identity.');
  if (expectedId && expectedId !== welcome.host_id) throw new Error('This address reaches a different daemon identity. Add it as a new server instead.');
  return welcome.host_id;
}
export function bindHostIdentity(state, hostId, welcome) {
  const host = state.hosts.find(h => h.id === hostId);
  if (!host) throw new Error('There is no such host.');
  const daemonHostId = checkWelcome(host.daemonHostId, welcome);
  if (state.hosts.some(h => h.id !== hostId && h.daemonHostId === daemonHostId)) throw new Error('This machine is already saved under another host.');
  const nextRelay = host.transport === 'paired' && typeof welcome.relay === 'string' ? normalizeRelayUrl(welcome.relay) : null;
  const relayChanged = nextRelay !== null && nextRelay !== host.relay;
  return {
    ...state,
    hosts: state.hosts.map(h => h.id === hostId
      ? { ...h, daemonHostId, ...(relayChanged ? { relay: nextRelay } : {}) }
      : h),
  };
}
/** Main observes the actual hello; commands cannot precede identity persistence. */
export async function verifiedLink({ open, handlers, accept, remote }) {
  const endpoint = remote?.transport === 'paired' && typeof remote.hostEndpointId === 'string' && remote.hostEndpointId.trim() ? remote.hostEndpointId : null;
  const pairedId = endpoint && remote.daemonHostId;
  let pairedCapabilities = new Set(), fullAccess = false, chatAccess = false;
  let localHost, localMoves = false, localReturnReceipts = false;
  let hello = null; let ready = false; let link; let ended = false;
  link = await open({
    onClose: reason => { ended = true; handlers.onClose(reason); },
    onLine: line => {
      if (ended) return;
      if (ready) { handlers.onLine(line); return; }
      let frame;
      try { frame = JSON.parse(line); } catch { handlers.onClose('The host sent invalid protocol data.'); link?.close(); ended = true; return; }
      if (hello === null || frame.id !== hello) return;
      if (frame.err) { handlers.onLine(line); return; }
      try {
        accept(frame.ok);
        ready = true;
        if (!remote) {
          localHost = frame.ok.host_id;
          localMoves = frame.ok.capabilities?.includes('alfred_agent_location_v1') === true;
          localReturnReceipts = frame.ok.capabilities?.includes('alfred_return_receipt_v1') === true;
        }
        if (pairedId && pairedId === frame.ok.host_id && Array.isArray(frame.ok.capabilities)) {
          pairedCapabilities = new Set(frame.ok.capabilities);
          fullAccess = remote.tier === 'full' && frame.ok.access?.tier === 'full';
          chatAccess = remote.tier !== 'read_only' && frame.ok.access?.tier !== 'read_only';
        }
        handlers.onLine(line);
      }
      catch (error) {
        handlers.onLine(JSON.stringify({ id: hello, err: error.message }));
        ended = true; link?.close();
      }
    },
  });
  return {
    send(line, gitClick) {
      if (ended) return;
      let frame; try { frame = JSON.parse(line); } catch { return; }
      if (!ready) { if (frame.cmd !== 'hello' || hello !== null) return; hello = frame.id; }
      link.send(line, gitClick);
    },
    localMovePolicy() {
      if (ended || !ready || !localHost) throw new Error('Reconnect this computer to review the move.');
      return { hostId: localHost, locations: localMoves, returnReceipts: localReturnReceipts };
    },
    acceptsMove(route, current, side = "destination") {
      return !ended && ready && fullAccess && !!pairedId && current?.transport === 'paired' && current.tier === 'full'
        && pairedId === current.daemonHostId && endpoint === current.hostEndpointId
        && pairedId === route[side + "HostId"] && endpoint === route[side + "EndpointId"]
        && ['alfred_paired_setup_v1', 'alfred_return_preview_v1', 'alfred_agent_location_v1'].every(cap => pairedCapabilities.has(cap));
    },
    sendPairedAlfred(frame, current) {
      const locations = frame?.cmd === 'personal_transfer' && pairedCapabilities.has('alfred_agent_location_v1');
      const capability = locations ? 'alfred_agent_location_v1' : pairedAlfredCommands.get(frame?.cmd);
      if (ended || !ready || !pairedId || !capability || !pairedCapabilities.has(capability)
        || (frame.cmd === 'personal_project_request' && frame.args?.request?.kind === 'chat' && !pairedCapabilities.has('alfred_chat_work_v1'))
        || frame.args?.expectedHostId !== pairedId || current?.transport !== 'paired'
        || (frame.cmd === 'personal_reply_cancel' && (typeof frame.args.expectedRequestId !== 'string' || !frame.args.expectedRequestId))
        || current.daemonHostId !== pairedId || current.hostEndpointId !== endpoint
        || (frame.cmd === 'personal_send_checked' ? !chatAccess || current.tier === 'read_only' : !fullAccess || current.tier !== 'full')) return false;
      if ((frame.cmd === 'personal_handoff_control' || frame.cmd === 'personal_task_lifecycle')
          && (!pairedCapabilities.has('alfred_worker_threads_v1') || !pairedWorkAction(frame))) return false;
      if (frame.cmd === 'personal_create' || frame.cmd === 'personal_transfer') {
        if (!pairedCapabilities.has('alfred_paired_setup_v1')) return false;
        if (frame.cmd === 'personal_create' && frame.args.workspaceVersion !== 4) return false;
        if (frame.cmd === 'personal_transfer' && !pairedCapabilities.has('alfred_return_preview_v1')) return false;
        const request = frame.args.request;
        if (frame.cmd === 'personal_transfer' && request?.step !== (locations ? 'locations' : 'inspect')) {
          const route = locations ? agentMoveRoute(request) : request?.approval?.route;
          const source = locations && ['destination', 'paired'].includes(route?.controller)
            && route.sourceHostId === pairedId && route.sourceEndpointId === endpoint;
          const destination = route?.controller !== 'destination'
            && route?.destinationHostId === pairedId && route.destinationEndpointId === endpoint;
          if (source === destination || (request?.step === 'cancelOffer' && !source)) return false;
          if (request?.step === 'returnReceipt' && (!source || !pairedCapabilities.has('alfred_return_receipt_v1'))) return false;
        }
      }
      link.send(JSON.stringify({ id: frame.id, cmd: frame.cmd, args: frame.args }));
      return true;
    },
    close() { ended = true; link.close(); },
  };
}

const failure = (code, message) => Object.assign(new Error(message), { code });

/**
 * Say hello to a daemon at candidate settings and nothing else: no command
 * runs there. Resolves with the welcome; the link is always closed.
 * `open(handlers)` opens the link, as sshLink does.
 */
export async function probeWelcome(open, { timeoutMs = 20000, signal } = {}) {
  let link = null;
  let timer;
  let closed = false;
  const cancelled = new Error('Setup cancelled.');
  let abort;
  try {
    return await new Promise((resolve, reject) => {
      abort = () => reject(cancelled);
      if (signal?.aborted) {
        abort();
        return;
      }
      signal?.addEventListener('abort', abort, { once: true });
      timer = setTimeout(() => reject(new Error('The connection timed out.')), timeoutMs);
      const callbacks = {
        onLine: (line) => {
          let frame;
          try { frame = JSON.parse(line); } catch { return; }
          if (frame.id !== 0) return;
          if (typeof frame.err === 'string') reject(new Error(frame.err));
          else resolve(frame.ok);
        },
        onClose: (reason) => reject(new Error(reason || 'The connection closed.')),
      };
      Promise.resolve().then(() => {
        if (signal?.aborted) throw cancelled;
        return open(callbacks);
      }).then((opened) => {
        if (closed || signal?.aborted) {
          opened.close();
          return;
        }
        link = opened;
        link.send(JSON.stringify({ id: 0, cmd: 'hello', args: { protocol: 1 } }));
      }).catch(reject);
    });
  } finally {
    closed = true;
    signal?.removeEventListener('abort', abort);
    clearTimeout(timer);
    link?.close();
  }
}

/**
 * Save an edit to a saved host, against the latest saved state, after any
 * probe. A new address or command needs a probe that reached the same
 * machine (or, for a host never connected, one no other host already is).
 * Errors carry `code`: changed, invalid, unreachable, known or different.
 */
export function applyHostUpdate(state, hostId, fields, { before, probed }) {
  const host = state.hosts.find((h) => h.id === hostId);
  if (!host || host.name !== before.name || host.ssh !== before.ssh || host.command !== before.command || host.port !== before.port || host.sshOs !== before.sshOs) {
    throw failure('changed', 'This server changed or was removed while Deck was checking it. Try again.');
  }
  let valid;
  try { valid = validHost({ ...fields, sshOs: host.sshOs }, state.hosts.filter((h) => h.id !== hostId).map((h) => h.name)); }
  catch (e) { throw failure('invalid', e.message); }
  let daemonHostId = host.daemonHostId;
  if (valid.ssh !== host.ssh || valid.command !== host.command || valid.port !== host.port) {
    if (!probed) throw failure('unreachable', 'Nothing is saved until Deck can check that it is the same machine.');
    const probedId = checkWelcome(undefined, { protocol: 1, ...probed });
    const other = state.hosts.find((h) => h.id !== hostId && h.daemonHostId === probedId);
    if (other) throw failure('known', `${valid.ssh} is ${other.name}, which Deck already has. ${host.name} keeps its own address.`);
    if (host.daemonHostId && host.daemonHostId !== probedId) {
      throw failure('different', `${valid.ssh} is a different machine: its apex-daemon reports another host ID. This address isn't saved.`);
    }
    daemonHostId = probedId;
  }
  const next = { ...host, ...valid };
  if (valid.port === undefined) delete next.port;
  if (daemonHostId) next.daemonHostId = daemonHostId;
  return { ...state, hosts: state.hosts.map((h) => (h.id === hostId ? next : h)) };
}
