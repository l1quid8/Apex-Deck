import { checkWelcome, verifiedLink } from './hostIdentity.mjs';

export async function machineLink({ open, ownerId, timeoutMs = 12000, signal }) {
  let serial = 0;
  let wire;
  let ended = false;
  const pending = new Map();
  const close = () => {
    if (ended) return;
    ended = true;
    signal?.removeEventListener('abort', close);
    for (const { reject } of pending.values()) reject(new Error('The paired computer disconnected.'));
    pending.clear();
    wire?.close();
  };
  const call = (cmd, args) => new Promise((resolve, reject) => {
    if (ended) return reject(new Error('The paired computer disconnected.'));
    const id = ++serial;
    const timer = setTimeout(close, timeoutMs);
    const finish = handler => value => { clearTimeout(timer); pending.delete(id); handler(value); };
    const result = { resolve: finish(resolve), reject: finish(reject) };
    pending.set(id, result);
    try { wire.send(JSON.stringify({ id, cmd, args })); }
    catch { close(); }
  });
  signal?.addEventListener('abort', close, { once: true });
  if (signal?.aborted) close();
  try {
    wire = await verifiedLink({
      open,
      accept(welcome) {
        checkWelcome(ownerId, welcome);
        if (welcome.access?.tier !== 'full' || !Array.isArray(welcome.capabilities) || !welcome.capabilities.includes('alfred_machine_v2')) {
          throw new Error('Update the paired host and check this computer’s full access.');
        }
      },
      handlers: {
        onClose: close,
        onLine(line) {
          let frame;
          try { frame = JSON.parse(line); } catch { close(); return; }
          const waiting = pending.get(frame?.id);
          if (!waiting) return;
          if (frame.err) waiting.reject(new Error(frame.err));
          else waiting.resolve(frame.ok);
        },
      },
    });
    if (ended) wire.close();
    await call('hello', { protocol: 1 });
    return {
      close,
      get connected() { return !ended; },
      request: ({ assistantId, hostId, grantId }, request) => call('personal_machine_service', { assistantId, hostId, grantId, request }),
    };
  } catch (error) {
    close();
    throw error;
  }
}
