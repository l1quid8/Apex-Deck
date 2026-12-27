import { checkWelcome, verifiedLink } from './hostIdentity.mjs';

export async function verifiedCalls({ open, hostId, capability, paired = false, signal, timeoutMs = 15000 }) {
  let wire, identity, features, ended = false, serial = 0;
  const pending = new Map();
  const disconnected = () => new Error('The host disconnected. Check its connection and try again.');
  function close() {
    if (ended) return;
    ended = true;
    signal?.removeEventListener('abort', close);
    for (const request of pending.values()) request.reject(disconnected());
    pending.clear();
    wire?.close();
  }
  function call(cmd, args, prepare, guard) {
    if (ended) return Promise.reject(disconnected());
    const frame = { id: ++serial, cmd, args };
    return new Promise((resolve, reject) => {
      const timer = setTimeout(close, timeoutMs);
      const settle = fn => value => { clearTimeout(timer); pending.delete(frame.id); fn(value); };
      const result = { resolve: settle(resolve), reject: settle(reject) };
      pending.set(frame.id, result);
      Promise.resolve().then(() => prepare ? prepare(frame) : frame).then(outgoing => {
        if (ended || !pending.has(frame.id)) return;
        guard?.();
        wire.send(JSON.stringify(outgoing));
      }).catch(result.reject);
    });
  }
  if (signal?.aborted) throw disconnected();
  signal?.addEventListener('abort', close, { once: true });
  try {
    wire = await verifiedLink({
      open,
      accept(welcome) {
        identity = checkWelcome(hostId, welcome);
        features = new Set(Array.isArray(welcome.capabilities) ? welcome.capabilities : []);
        if (paired && (!hostId || welcome.access?.tier !== 'full')) throw new Error('Use a paired host with full access.');
        if (capability && (!Array.isArray(welcome.capabilities) || !welcome.capabilities.includes(capability))) {
          throw new Error('Update this host to use this feature.');
        }
      },
      handlers: {
        onClose: close,
        onLine(line) {
          let frame;
          try { frame = JSON.parse(line); } catch { close(); return; }
          const request = pending.get(frame?.id);
          if (!request) return;
          if (typeof frame.err === 'string') request.reject(Object.assign(new Error(frame.err), { refused: true }));
          else if (Object.hasOwn(frame, 'ok')) request.resolve(frame.ok);
          else close();
        },
      },
    });
    if (ended) wire.close();
    await call('hello', { protocol: 1 });
    if (!identity || ended) throw disconnected();
    return { call, close, hostId: identity, supports: name => features.has(name), get connected() { return !ended; } };
  } catch (error) {
    close();
    throw error;
  }
}
